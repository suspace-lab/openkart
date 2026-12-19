use super::{ControllerBase, KeyCategory, Parser, PathTailBytes};
use crate::mesh_fields::{
    nonfinite, vector_projection_height, FieldOccurrence, FieldValue, ObjectOccurrence, ObjectValue,
};
use crate::{AssetField, ResourceFloat, Result};
use serde::Serialize;
use serde_json::Value;
use std::sync::{Arc, OnceLock};

#[derive(Serialize)]
pub(crate) struct TrackRecord(TrackObject);

#[derive(Clone, Copy)]
pub struct TrackControllerClock {
    pub phase_word: u32,
    pub frequency: ResourceFloat,
    pub cycle_mode: u32,
    pub start_time_word: u32,
    pub stop_time_word: u32,
}

impl From<&ControllerBase> for TrackControllerClock {
    fn from(base: &ControllerBase) -> Self {
        let phase_word = match base.phase {
            super::ControllerPhase::Track { phase_word } => phase_word,
            super::ControllerPhase::Model { phase } => phase,
        };
        Self {
            phase_word,
            frequency: base.frequency,
            cycle_mode: base.cycle_mode,
            start_time_word: base.start_time_word,
            stop_time_word: base.stop_time_word,
        }
    }
}

#[derive(Clone, Copy)]
pub enum TrackController {
    Prs {
        clock: TrackControllerClock,
        position: Option<u16>,
        rotation: Option<u16>,
        scale: Option<u16>,
        first_last_cache: [u32; 6],
    },
    Scalar {
        clock: TrackControllerClock,
        keys: u16,
        visibility: bool,
        contributes_decoration_duration: bool,
    },
    Morph {
        clock: TrackControllerClock,
        data: u16,
    },
}

pub(crate) enum AnimationTiming {
    Prs { frequency: ResourceFloat, stop: u32 },
    Scalar { frequency: ResourceFloat, keys: u16 },
}

pub enum AnimationReference {
    Object(u16),
    Field(u16),
}

pub(crate) enum TrackAdmissionReference {
    Local(usize),
    Field(u16),
    ObjectValue { id: u16, field_depth: usize },
    ObjectOccurrence { id: u16, field_depth: usize },
}

#[derive(Clone, Copy)]
pub struct TrackTexture {
    pub name_field: Option<u16>,
    pub(crate) property: Option<FieldOccurrence>,
    pub texture_op: u32,
    pub address_u: u32,
    pub address_v: u32,
    pub min_filter: u32,
    pub mag_filter: u32,
    pub mip_filter: u32,
    pub max_anisotropy: u32,
    pub scalar: ResourceFloat,
    pub uv_controllers: [Option<u16>; 5],
    pub alpha_controller: Option<u16>,
}

pub(crate) struct TrackPrsFields {
    pub(crate) position: Option<FieldValue>,
    pub(crate) rotation: Option<FieldValue>,
    pub(crate) scale: Option<FieldValue>,
}

#[derive(Clone, Copy)]
pub enum TrackRenderProperty {
    Alpha {
        blend_enable: u8,
        src_blend: u32,
        dst_blend: u32,
        alpha_test_enable: u8,
        compare: u32,
        alpha_ref: u8,
    },
    Backface(u32),
    Fog {
        selector: u32,
        mode: u32,
    },
    Material(TrackMaterial),
    Texture(TrackTexture),
    Toon {
        flags: [u8; 2],
        words: [u32; 9],
    },
    Wire(u8),
    Zbuffer {
        z_func: u32,
        z_write: u8,
    },
}

impl TrackRenderProperty {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Alpha { .. } => "alpha",
            Self::Backface(_) => "backface",
            Self::Fog { .. } => "fog-property",
            Self::Material(_) => "material",
            Self::Texture(_) => "texture",
            Self::Toon { .. } => "toon",
            Self::Wire(_) => "wire",
            Self::Zbuffer { .. } => "zbuffer",
        }
    }
}

impl TrackRecord {
    pub(crate) fn stop_time_word(&self) -> Option<u32> {
        let base = match &self.0 {
            TrackObject::Prs { base, .. }
            | TrackObject::MorphController { base, .. }
            | TrackObject::PathController { base, .. } => base,
            TrackObject::Visibility(controller)
            | TrackObject::FloatController(controller)
            | TrackObject::IntController(controller)
            | TrackObject::ColorController(controller) => &controller.base,
            _ => return None,
        };
        Some(base.stop_time_word)
    }

    pub(crate) fn controller(&self) -> Option<TrackController> {
        Some(match &self.0 {
            TrackObject::Prs {
                base,
                position,
                rotation,
                scale,
                first_last_cache,
            } => TrackController::Prs {
                clock: base.into(),
                position: position.map(|field| field.id),
                rotation: rotation.map(|field| field.id),
                scale: scale.map(|field| field.id),
                first_last_cache: *first_last_cache,
            },
            TrackObject::Visibility(controller)
            | TrackObject::FloatController(controller)
            | TrackObject::IntController(controller)
            | TrackObject::ColorController(controller) => TrackController::Scalar {
                clock: (&controller.base).into(),
                keys: controller.keys.id,
                visibility: matches!(self.0, TrackObject::Visibility(_)),
                contributes_decoration_duration: !matches!(self.0, TrackObject::IntController(_)),
            },
            TrackObject::MorphController { base, data } => TrackController::Morph {
                clock: base.into(),
                data: data.id,
            },
            _ => return None,
        })
    }
    pub(crate) fn animation_timing(&self) -> Option<AnimationTiming> {
        match &self.0 {
            TrackObject::Prs { base, .. } => Some(AnimationTiming::Prs {
                frequency: base.frequency,
                stop: base.stop_time_word,
            }),
            TrackObject::FloatController(controller) => Some(AnimationTiming::Scalar {
                frequency: controller.base.frequency,
                keys: controller.keys.id,
            }),
            _ => None,
        }
    }

    pub(crate) fn animation_references(&self, pending: &mut Vec<AnimationReference>) {
        use AnimationReference::{Field, Object};
        match &self.0 {
            TrackObject::Texture {
                name,
                uv_controllers,
                alpha_controller,
                property,
                ..
            } => {
                pending.extend(
                    [name, property]
                        .into_iter()
                        .filter_map(|field| field.map(|v| Field(v.id))),
                );
                pending.extend(
                    uv_controllers
                        .iter()
                        .chain([alpha_controller])
                        .flatten()
                        .map(|v| Object(v.id)),
                );
            }
            TrackObject::Material(material) => {
                pending.extend(material.controllers.iter().flatten().map(|v| Object(v.id)));
            }
            TrackObject::Prs {
                position,
                rotation,
                scale,
                ..
            } => {
                pending.extend(
                    [position, rotation, scale]
                        .into_iter()
                        .filter_map(|field| field.map(|v| Field(v.id))),
                );
            }
            TrackObject::Visibility(controller)
            | TrackObject::FloatController(controller)
            | TrackObject::IntController(controller)
            | TrackObject::ColorController(controller) => pending.push(Field(controller.keys.id)),
            TrackObject::MorphController { data, .. } => pending.push(Field(data.id)),
            TrackObject::PathController {
                vec3_keys,
                float_keys,
                ..
            } => {
                pending.extend(
                    [vec3_keys, float_keys]
                        .into_iter()
                        .filter_map(|field| field.map(|v| Field(v.id))),
                );
            }
            TrackObject::Alpha { .. }
            | TrackObject::Backface { .. }
            | TrackObject::Zbuffer { .. }
            | TrackObject::Wire { .. }
            | TrackObject::Toon { .. }
            | TrackObject::FogProperty { .. }
            | TrackObject::TontrollerGroup { .. } => {}
        }
    }

    pub(crate) fn admission_references(
        &self,
        mut visit: impl FnMut(TrackAdmissionReference) -> Result<()>,
    ) -> Result<()> {
        use TrackAdmissionReference::{Field, Local, ObjectOccurrence, ObjectValue};

        fn visit_controllers(
            values: &[Option<crate::mesh_fields::ObjectValue>],
            occurrences: &[Option<crate::mesh_fields::ObjectOccurrence>],
            visit: &mut impl FnMut(TrackAdmissionReference) -> Result<()>,
        ) -> Result<()> {
            // The occurrence array sorts before the direct-value array.
            visit(TrackAdmissionReference::Local(2))?;
            for occurrence in occurrences.iter().flatten() {
                visit(ObjectOccurrence {
                    id: occurrence.id,
                    field_depth: 2,
                })?;
            }
            for value in values.iter().flatten() {
                visit(ObjectValue {
                    id: value.id,
                    field_depth: 2,
                })?;
            }
            Ok(())
        }

        // Preserve the compatibility object's field order. A repeated wrapper
        // for the same field target has identical validation depth.
        visit(Local(1))?;
        match &self.0 {
            TrackObject::Texture {
                alpha_controller,
                alpha_controller_occurrence,
                name,
                property,
                scalar,
                uv_controllers,
                uv_controller_occurrences,
                ..
            } => {
                if let Some(alpha) = alpha_controller {
                    visit(ObjectValue {
                        id: alpha.id,
                        field_depth: 1,
                    })?;
                }
                if let Some(alpha) = alpha_controller_occurrence {
                    visit(ObjectOccurrence {
                        id: alpha.id,
                        field_depth: 1,
                    })?;
                }
                for field in [name, property].into_iter().flatten() {
                    visit(Field(field.id))?;
                }
                visit(Local(1 + usize::from(nonfinite(scalar))))?;
                visit_controllers(uv_controllers, uv_controller_occurrences, &mut visit)?;
            }
            TrackObject::Material(material) => {
                visit_controllers(
                    &material.controllers,
                    &material.controller_occurrences,
                    &mut visit,
                )?;
            }
            TrackObject::Prs {
                position,
                rotation,
                scale,
                ..
            } => {
                visit(Local(3))?; // The controller base precedes the key fields.
                for field in [position, rotation, scale].into_iter().flatten() {
                    visit(Field(field.id))?;
                }
            }
            TrackObject::Visibility(controller)
            | TrackObject::FloatController(controller)
            | TrackObject::IntController(controller)
            | TrackObject::ColorController(controller) => {
                visit(Local(3))?;
                visit(Field(controller.keys.id))?;
            }
            TrackObject::MorphController { data, .. } => {
                visit(Local(3))?;
                visit(Field(data.id))?;
            }
            TrackObject::PathController {
                float_keys,
                vec3_keys,
                ..
            } => {
                visit(Local(3))?;
                for field in [float_keys, vec3_keys].into_iter().flatten() {
                    visit(Field(field.id))?;
                }
            }
            TrackObject::FogProperty {
                start,
                end,
                density,
                ..
            } => visit(Local(
                1 + usize::from([start, end, density].into_iter().any(nonfinite)),
            ))?,
            TrackObject::Toon { .. } => visit(Local(2))?,
            TrackObject::Alpha { .. }
            | TrackObject::Backface { .. }
            | TrackObject::Zbuffer { .. }
            | TrackObject::Wire { .. }
            | TrackObject::TontrollerGroup { .. } => {}
        }
        Ok(())
    }

    pub(crate) fn prs_fields(&self) -> Option<TrackPrsFields> {
        let TrackObject::Prs {
            position,
            rotation,
            scale,
            ..
        } = &self.0
        else {
            return None;
        };
        Some(TrackPrsFields {
            position: *position,
            rotation: *rotation,
            scale: *scale,
        })
    }

    pub(crate) fn summary_fields(&self) -> [Option<u16>; 2] {
        match &self.0 {
            TrackObject::Texture { name, property, .. } => {
                [name.map(|field| field.id), property.map(|field| field.id)]
            }
            _ => [None; 2],
        }
    }

    pub(crate) fn projection(&self) -> Value {
        serde_json::to_value(&self.0).expect("serializable track record")
    }

    pub(crate) fn render_property(&self) -> Option<TrackRenderProperty> {
        Some(match &self.0 {
            TrackObject::Alpha {
                blend_enable,
                src_blend,
                dst_blend,
                alpha_test_enable,
                compare,
                alpha_ref,
            } => TrackRenderProperty::Alpha {
                blend_enable: *blend_enable,
                src_blend: *src_blend,
                dst_blend: *dst_blend,
                alpha_test_enable: *alpha_test_enable,
                compare: *compare,
                alpha_ref: *alpha_ref,
            },
            TrackObject::Backface { cull } => TrackRenderProperty::Backface(*cull),
            TrackObject::FogProperty { selector, mode, .. } => TrackRenderProperty::Fog {
                selector: *selector,
                mode: *mode,
            },
            TrackObject::Material(material) => TrackRenderProperty::Material(*material),
            TrackObject::Texture {
                texture_op,
                name,
                address_u,
                address_v,
                min_filter,
                mag_filter,
                mip_filter,
                max_anisotropy,
                scalar,
                uv_controllers,
                alpha_controller,
                property_occurrence,
                ..
            } => TrackRenderProperty::Texture(TrackTexture {
                name_field: name.map(|field| field.id),
                property: *property_occurrence,
                texture_op: *texture_op,
                address_u: *address_u,
                address_v: *address_v,
                min_filter: *min_filter,
                mag_filter: *mag_filter,
                mip_filter: *mip_filter,
                max_anisotropy: *max_anisotropy,
                scalar: *scalar,
                uv_controllers: uv_controllers.map(|controller| controller.map(|link| link.id)),
                alpha_controller: alpha_controller.map(|link| link.id),
            }),
            TrackObject::Toon { flags, words } => TrackRenderProperty::Toon {
                flags: *flags,
                words: *words,
            },
            TrackObject::Wire { enabled } => TrackRenderProperty::Wire(*enabled),
            TrackObject::Zbuffer { z_func, z_write } => TrackRenderProperty::Zbuffer {
                z_func: *z_func,
                z_write: *z_write,
            },
            _ => return None,
        })
    }

    pub(crate) fn with_material_emissive(&self, emissive: u32) -> Option<Self> {
        let TrackObject::Material(material) = &self.0 else {
            return None;
        };
        Some(Self(TrackObject::Material(TrackMaterial {
            emissive,
            ..*material
        })))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MorphRecord {
    vertex_count: u16,
    positions: Option<Vec<[ResourceFloat; 3]>>,
    normals: Option<Vec<[ResourceFloat; 3]>>,
    scalars: Option<Vec<ResourceFloat>>,
    uvs: Option<Vec<[ResourceFloat; 2]>>,
    keys: FieldValue,
}

#[derive(Serialize)]
#[serde(transparent)]
pub struct MorphData {
    records: Vec<MorphRecord>,
    #[serde(skip)]
    pub(crate) json: OnceLock<Value>,
}

#[derive(Clone, Copy)]
pub struct MorphTarget<'a> {
    pub positions: Option<&'a [[ResourceFloat; 3]]>,
    pub uvs: Option<&'a [[ResourceFloat; 2]]>,
    pub has_normals: bool,
    pub has_scalars: bool,
    pub keys: u16,
}

impl MorphData {
    pub(crate) fn summary_height(&self) -> usize {
        self.records
            .iter()
            .map(|record| {
                1 + vector_projection_height(record.positions.as_deref().unwrap_or_default()).max(
                    vector_projection_height(record.uvs.as_deref().unwrap_or_default()),
                )
            })
            .max()
            .unwrap_or(0)
    }
    pub fn targets(&self) -> impl ExactSizeIterator<Item = MorphTarget<'_>> {
        self.records.iter().map(|record| MorphTarget {
            positions: record.positions.as_deref(),
            uvs: record.uvs.as_deref(),
            has_normals: record.normals.is_some(),
            has_scalars: record.scalars.is_some(),
            keys: record.keys.id,
        })
    }
    pub(crate) fn admission_rows(&self) -> impl Iterator<Item = (u16, usize)> + '_ {
        self.records.iter().map(|record| {
            let scalars = record.scalars.as_deref().unwrap_or_default();
            let scalar_height = if scalars.is_empty() {
                1
            } else {
                2 + usize::from(scalars.iter().any(nonfinite))
            };
            let local = [
                vector_projection_height(record.positions.as_deref().unwrap_or_default()),
                vector_projection_height(record.normals.as_deref().unwrap_or_default()),
                vector_projection_height(record.uvs.as_deref().unwrap_or_default()),
                scalar_height,
            ]
            .into_iter()
            .max()
            .expect("morph projection has local fields");
            (record.keys.id, local)
        })
    }

    pub(crate) fn animation_key_fields(&self) -> impl Iterator<Item = u16> + '_ {
        self.records.iter().map(|record| record.keys.id)
    }

    fn read(parser: &mut Parser<'_>) -> Result<AssetField> {
        let count = parser.r.count(1_000_000)?;
        let records = (0..count)
            .map(|_| {
                let vertex_count = parser.r.u16()?;
                let count = usize::from(vertex_count);
                let positions =
                    parser.optional(|p| (0..count).map(|_| p.r.vec3_words()).collect())?;
                let normals =
                    parser.optional(|p| (0..count).map(|_| p.r.vec3_words()).collect())?;
                let scalars = parser.optional(|p| (0..count).map(|_| p.r.f32()).collect())?;
                let uvs = parser
                    .optional(|p| (0..count).map(|_| Ok([p.r.f32()?, p.r.f32()?])).collect())?;
                let keys = parser.field_value(|p| p.keys(KeyCategory::Float))?;
                Ok(MorphRecord {
                    vertex_count,
                    positions,
                    normals,
                    scalars,
                    uvs,
                    keys,
                })
            })
            .collect::<Result<_>>()?;
        Ok(AssetField::Morph(Arc::new(Self {
            records,
            json: OnceLock::new(),
        })))
    }
}

#[derive(Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
enum TrackObject {
    Texture {
        texture_op: u32,
        name: Option<FieldValue>,
        name_occurrence: Option<FieldOccurrence>,
        address_u: u32,
        address_v: u32,
        min_filter: u32,
        mag_filter: u32,
        mip_filter: u32,
        max_anisotropy: u32,
        uv_controllers: [Option<ObjectValue>; 5],
        uv_controller_occurrences: [Option<ObjectOccurrence>; 5],
        scalar: ResourceFloat,
        alpha_controller: Option<ObjectValue>,
        alpha_controller_occurrence: Option<ObjectOccurrence>,
        property: Option<FieldValue>,
        property_occurrence: Option<FieldOccurrence>,
    },
    Alpha {
        blend_enable: u8,
        src_blend: u32,
        dst_blend: u32,
        alpha_test_enable: u8,
        compare: u32,
        alpha_ref: u8,
    },
    Backface {
        cull: u32,
    },
    Zbuffer {
        z_func: u32,
        z_write: u8,
    },
    Wire {
        enabled: u8,
    },
    Toon {
        flags: [u8; 2],
        words: [u32; 9],
    },
    FogProperty {
        selector: u32,
        mode: u32,
        color: u32,
        start: ResourceFloat,
        end: ResourceFloat,
        density: ResourceFloat,
    },
    Material(TrackMaterial),
    Prs {
        base: ControllerBase,
        position: Option<FieldValue>,
        rotation: Option<FieldValue>,
        scale: Option<FieldValue>,
        first_last_cache: [u32; 6],
    },
    Visibility(ScalarController),
    FloatController(ScalarController),
    IntController(ScalarController),
    ColorController(ScalarController),
    MorphController {
        base: ControllerBase,
        data: FieldValue,
    },
    PathController {
        base: ControllerBase,
        vec3_keys: Option<FieldValue>,
        float_keys: Option<FieldValue>,
        tail_dword0: u32,
        tail_dword1: u32,
        tail_word0: u16,
        tail_dword2: u32,
        tail_word1: u16,
        tail_bytes: PathTailBytes,
    },
    TontrollerGroup {
        value: String,
    },
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackMaterial {
    pub mode: u32,
    pub ambient: u32,
    pub diffuse: u32,
    pub specular: u32,
    power: ResourceFloat,
    reserved: u8,
    pub emissive: u32,
    controllers: [Option<ObjectValue>; 4],
    controller_occurrences: [Option<ObjectOccurrence>; 4],
}

impl TrackMaterial {
    pub fn controller_ids(self) -> [Option<u16>; 4] {
        self.controllers
            .map(|controller| controller.map(|link| link.id))
    }
}

#[derive(Serialize)]
struct ScalarController {
    base: ControllerBase,
    keys: FieldValue,
}

impl Parser<'_> {
    pub(super) fn track_object(&mut self, stamp: u32) -> Result<TrackRecord> {
        let object = match stamp {
            0x1a790496 => {
                let texture_op = self.r.u32()?;
                let name =
                    self.optional(|p| p.typed_field(|p| p.r.string().map(AssetField::text)))?;
                let address_u = self.r.u32()?;
                let address_v = self.r.u32()?;
                let min_filter = self.r.u32()?;
                let mag_filter = self.r.u32()?;
                let mip_filter = self.r.u32()?;
                let max_anisotropy = self.r.u32()?;
                let controllers = self.optional_occurrences()?;
                let scalar = self.r.f32()?;
                let alpha = self.optional_occurrence()?;
                let property = self.optional(|p| p.typed_field(Self::xml_field))?;
                TrackObject::Texture {
                    texture_op,
                    name: name.map(FieldOccurrence::value),
                    name_occurrence: name,
                    address_u,
                    address_v,
                    min_filter,
                    mag_filter,
                    mip_filter,
                    max_anisotropy,
                    uv_controllers: controllers
                        .map(|controller| controller.map(ObjectOccurrence::value)),
                    uv_controller_occurrences: controllers,
                    scalar,
                    alpha_controller: alpha.map(ObjectOccurrence::value),
                    alpha_controller_occurrence: alpha,
                    property: property.map(FieldOccurrence::value),
                    property_occurrence: property,
                }
            }
            0x2359054b => TrackObject::Alpha {
                blend_enable: self.r.u8()?,
                src_blend: self.r.u32()?,
                dst_blend: self.r.u32()?,
                alpha_test_enable: self.r.u8()?,
                compare: self.r.u32()?,
                alpha_ref: self.r.u8()?,
            },
            0x32390645 => TrackObject::Backface {
                cull: self.r.u32()?,
            },
            0x1de904dc => TrackObject::Zbuffer {
                z_func: self.r.u32()?,
                z_write: self.r.u8()?,
            },
            0x1f4b04fc => TrackObject::Wire {
                enabled: self.r.u8()?,
            },
            0x1f9c0505 => TrackObject::Toon {
                flags: [self.r.u8()?, self.r.u8()?],
                words: self.r.u32_words()?,
            },
            0x19aa0481 => TrackObject::FogProperty {
                selector: self.r.u32()?,
                mode: self.r.u32()?,
                color: self.r.u32()?,
                start: self.r.f32()?,
                end: self.r.f32()?,
                density: self.r.f32()?,
            },
            0x1a560492 => {
                let mode = self.r.u32()?;
                let ambient = self.r.u32()?;
                let diffuse = self.r.u32()?;
                let specular = self.r.u32()?;
                let power = self.r.f32()?;
                let reserved = self.r.u8()?;
                let emissive = self.r.u32()?;
                let controllers = self.optional_occurrences()?;
                TrackObject::Material(TrackMaterial {
                    mode,
                    ambient,
                    diffuse,
                    specular,
                    power,
                    reserved,
                    emissive,
                    controllers: controllers
                        .map(|controller| controller.map(ObjectOccurrence::value)),
                    controller_occurrences: controllers,
                })
            }
            0x224b052a => TrackObject::Prs {
                base: self.base()?,
                position: self.optional_field_value(|p| p.keys(KeyCategory::Vec3))?,
                rotation: self.optional_field_value(|p| p.keys(KeyCategory::Rotation))?,
                scale: self.optional_field_value(|p| p.keys(KeyCategory::Vec3))?,
                first_last_cache: self.r.u32_words()?,
            },
            0x250d0567 | 0x2fff062b | 0x24ab0560 | 0x30670634 => {
                let (category, kind): (KeyCategory, fn(ScalarController) -> TrackObject) =
                    match stamp {
                        0x250d0567 => (KeyCategory::Visibility, TrackObject::Visibility),
                        0x2fff062b => (KeyCategory::Float, TrackObject::FloatController),
                        0x24ab0560 => (KeyCategory::Integer, TrackObject::IntController),
                        _ => (KeyCategory::Color, TrackObject::ColorController),
                    };
                kind(ScalarController {
                    base: self.base()?,
                    keys: self.field_value(|p| p.keys(category))?,
                })
            }
            0x30e9063b => TrackObject::MorphController {
                base: self.base()?,
                data: self.field_value(MorphData::read)?,
            },
            0x2a1505c3 => TrackObject::PathController {
                base: self.base()?,
                vec3_keys: self.optional_field_value(|p| p.keys(KeyCategory::Vec3))?,
                float_keys: self.optional_field_value(|p| p.keys(KeyCategory::Float))?,
                tail_dword0: self.r.u32()?,
                tail_dword1: self.r.u32()?,
                tail_word0: self.r.u16()?,
                tail_dword2: self.r.u32()?,
                tail_word1: self.r.u16()?,
                tail_bytes: PathTailBytes::read(&mut self.r)?,
            },
            0x31ad0642 => TrackObject::TontrollerGroup {
                value: self.r.string()?,
            },
            _ => return Err(format!("unsupported track ClassStamp 0x{stamp:x}")),
        };
        Ok(TrackRecord(object))
    }
}
