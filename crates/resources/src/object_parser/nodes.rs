use super::Parser;
use crate::mesh_fields::{FieldOccurrence, ObjectOccurrence, ObjectValue, ObjectValues};
use crate::{Reader, ResourceFloat, Result};
use serde::{ser::SerializeStruct, Serialize};
use serde_json::Value;

pub(crate) type Vector = [ResourceFloat; 3];

#[derive(Serialize)]
pub(crate) struct Bounds {
    pub(crate) min: Vector,
    pub(crate) max: Vector,
}

impl Bounds {
    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            min: reader.vec3_words()?,
            max: reader.vec3_words()?,
        })
    }
}

pub(crate) struct Node {
    class: &'static str,
    pub(crate) name: String,
    pub(crate) children: Vec<ObjectOccurrence>,
    pub(crate) basis: [Vector; 3],
    pub(crate) position: Vector,
    pub(crate) scale: Vector,
    pub(crate) bounds0: Bounds,
    pub(crate) bounds_override: u8,
    pub(crate) traversal_mode: u32,
    pub(crate) bounds1: Bounds,
    pub(crate) scalar: ResourceFloat,
    pub(crate) enabled: u8,
    pub(crate) slots: [Option<ObjectOccurrence>; 11],
    pub(crate) property: Option<FieldOccurrence>,
}

impl Node {
    fn read(parser: &mut Parser<'_>, class: &'static str) -> Result<Self> {
        let name = parser.r.string()?;
        let count = parser
            .r
            .count(if parser.model { 200_000 } else { 1_000_000 })?;
        let mut children = Vec::new();
        for _ in 0..count {
            let child = parser.occurrence()?;
            if !parser.model && !parser.objects.is_track_node(child.id) {
                return Err("scene child is not Relement".into());
            }
            children.push(child);
        }
        let r = &mut parser.r;
        let basis = [r.vec3_words()?, r.vec3_words()?, r.vec3_words()?];
        let position = r.vec3_words()?;
        let scale = r.vec3_words()?;
        let bounds0 = Bounds::read(r)?;
        let bounds_override = r.u8()?;
        let traversal_mode = r.u32()?;
        let bounds1 = Bounds::read(r)?;
        let scalar = r.f32()?;
        let enabled = r.u8()?;
        let mut slots = [None; 11];
        for slot in &mut slots {
            *slot = parser.optional_occurrence()?;
        }
        let property = parser.optional(|p| p.typed_field(Parser::xml_field))?;
        Ok(Self {
            class,
            name,
            children,
            basis,
            position,
            scale,
            bounds0,
            bounds_override,
            traversal_mode,
            bounds1,
            scalar,
            enabled,
            slots,
            property,
        })
    }

    pub(crate) fn class(&self) -> &'static str {
        self.class
    }

    pub(crate) fn linked_objects(&self) -> impl Iterator<Item = ObjectOccurrence> + '_ {
        self.children
            .iter()
            .copied()
            .chain(self.slots.iter().flatten().copied())
    }
}

pub(crate) struct ModelNode {
    pub(crate) core: Node,
    pub(crate) extra: ModelShape,
}

pub(crate) enum ModelShape {
    Plain,
    Kart {
        sort_depth: ResourceFloat,
        bounds: Bounds,
        shadow: [ResourceFloat; 4],
    },
    Character(ResourceFloat),
    Pet(ResourceFloat),
    Rigid(ResourceFloat, FieldOccurrence),
    Triangles(ResourceFloat, FieldOccurrence),
    Skinned {
        sort_depth: ResourceFloat,
        geometry: FieldOccurrence,
        secondary: Option<ObjectOccurrence>,
    },
}

impl ModelNode {
    pub(crate) fn is_mesh(&self) -> bool {
        matches!(
            self.extra,
            ModelShape::Rigid(..) | ModelShape::Triangles(..) | ModelShape::Skinned { .. }
        )
    }

    pub(super) fn read(parser: &mut Parser<'_>, class: &'static str) -> Result<Self> {
        let core = Node::read(parser, class)?;
        let extra = match class {
            "ReKart" => ModelShape::Kart {
                sort_depth: parser.r.f32()?,
                bounds: Bounds::read(&mut parser.r)?,
                shadow: [
                    parser.r.f32()?,
                    parser.r.f32()?,
                    parser.r.f32()?,
                    parser.r.f32()?,
                ],
            },
            "ReCharacter" => ModelShape::Character(parser.r.f32()?),
            "RePet2" => ModelShape::Pet(parser.r.f32()?),
            "ReToonRigid" => ModelShape::Rigid(parser.r.f32()?, parser.typed_field(Parser::rigid)?),
            "ReTriList" => {
                ModelShape::Triangles(parser.r.f32()?, parser.typed_field(Parser::vertex_data)?)
            }
            "ReToonSkinned" => ModelShape::Skinned {
                sort_depth: parser.r.f32()?,
                geometry: parser.typed_field(Parser::skin)?,
                secondary: parser.optional_occurrence()?,
            },
            _ => ModelShape::Plain,
        };
        Ok(Self { core, extra })
    }

    pub(crate) fn projection(&self) -> Value {
        serde_json::to_value(self).expect("serializable model node")
    }
}

impl Serialize for ModelNode {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Transform<'a> {
            basis: &'a [Vector; 3],
            translation: &'a Vector,
            scale: &'a Vector,
        }
        let n = &self.core;
        let count = match &self.extra {
            ModelShape::Plain => 0,
            ModelShape::Character(_) | ModelShape::Pet(_) => 1,
            ModelShape::Rigid(..) | ModelShape::Triangles(..) => 2,
            ModelShape::Kart { .. } | ModelShape::Skinned { .. } => 3,
        };
        let mut out = serializer.serialize_struct("ModelNode", 12 + count)?;
        out.serialize_field("className", n.class)?;
        out.serialize_field("name", &n.name)?;
        out.serialize_field("children", &n.children)?;
        out.serialize_field(
            "transform",
            &Transform {
                basis: &n.basis,
                translation: &n.position,
                scale: &n.scale,
            },
        )?;
        out.serialize_field("bounds0", &n.bounds0)?;
        out.serialize_field("serializedBoundsOverride", &n.bounds_override)?;
        out.serialize_field("cullingTraversalMode", &n.traversal_mode)?;
        out.serialize_field("bounds1", &n.bounds1)?;
        out.serialize_field("rawScalar", &n.scalar)?;
        out.serialize_field("nodeEnabled", &n.enabled)?;
        out.serialize_field("slots", &n.slots)?;
        out.serialize_field("additionalProperty", &n.property)?;
        match &self.extra {
            ModelShape::Plain => {}
            ModelShape::Kart {
                sort_depth,
                bounds,
                shadow,
            } => {
                out.serialize_field("sortDepthBias", sort_depth)?;
                out.serialize_field("rootBounds", bounds)?;
                out.serialize_field("simpleShadow", shadow)?;
            }
            ModelShape::Character(scalar) => out.serialize_field("characterScalar", scalar)?,
            ModelShape::Pet(sort_depth) => out.serialize_field("sortDepthBias", sort_depth)?,
            ModelShape::Rigid(sort_depth, geometry) => {
                out.serialize_field("sortDepthBias", sort_depth)?;
                out.serialize_field("geometry", geometry)?;
            }
            ModelShape::Triangles(sort_depth, vertices) => {
                out.serialize_field("sortDepthBias", sort_depth)?;
                out.serialize_field("vertexData", vertices)?;
            }
            ModelShape::Skinned {
                sort_depth,
                geometry,
                secondary,
            } => {
                out.serialize_field("sortDepthBias", sort_depth)?;
                out.serialize_field("geometry", geometry)?;
                out.serialize_field("secondaryReference", secondary)?;
            }
        }
        out.end()
    }
}

pub(crate) struct TrackNode {
    pub(crate) core: Node,
    extra: TrackShape,
}

enum TrackShape {
    Plain,
    Rigid(ResourceFloat, FieldOccurrence),
    Triangles(ResourceFloat, FieldOccurrence),
    Billboard(u32),
    Camera(Camera),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Camera {
    pub(crate) projection_mode: u8,
    pub(crate) field_of_view_degrees: ResourceFloat,
    pub(crate) field_of_view_controller: Option<ObjectValue>,
    pub(crate) near_clip: ResourceFloat,
    pub(crate) near_clip_controller: Option<ObjectValue>,
    pub(crate) far_clip: ResourceFloat,
    pub(crate) far_clip_controller: Option<ObjectValue>,
}

impl TrackNode {
    pub(crate) fn sort_depth(&self) -> Option<ResourceFloat> {
        match self.extra {
            TrackShape::Rigid(depth, _) | TrackShape::Triangles(depth, _) => Some(depth),
            _ => None,
        }
    }

    pub(crate) fn orientation_mode(&self) -> Option<u32> {
        match self.extra {
            TrackShape::Billboard(mode) => Some(mode),
            _ => None,
        }
    }

    pub(super) fn read(parser: &mut Parser<'_>, class: &'static str) -> Result<Self> {
        let core = Node::read(parser, class)?;
        let extra = match class {
            "ReTriList" | "ReTriStrip" => {
                TrackShape::Triangles(parser.r.f32()?, parser.typed_field(Parser::vertex_data)?)
            }
            "ReToonRigid" => TrackShape::Rigid(parser.r.f32()?, parser.typed_field(Parser::rigid)?),
            "ReBillboard" => TrackShape::Billboard(parser.r.u32()?),
            "ReCamera" => TrackShape::Camera(Camera {
                projection_mode: parser.r.u8()?,
                field_of_view_degrees: parser.r.f32()?,
                field_of_view_controller: parser.optional_value()?,
                near_clip: parser.r.f32()?,
                near_clip_controller: parser.optional_value()?,
                far_clip: parser.r.f32()?,
                far_clip_controller: parser.optional_value()?,
            }),
            _ => TrackShape::Plain,
        };
        Ok(Self { core, extra })
    }

    pub(crate) fn class_name(&self) -> &'static str {
        self.core.class
    }

    pub(crate) fn vertex_field(&self) -> Option<u16> {
        match self.extra {
            TrackShape::Triangles(_, occurrence) => Some(occurrence.id()),
            _ => None,
        }
    }

    pub(crate) fn geometry_field(&self) -> Option<u16> {
        match self.extra {
            TrackShape::Triangles(_, occurrence) | TrackShape::Rigid(_, occurrence) => {
                Some(occurrence.id())
            }
            _ => None,
        }
    }

    pub(crate) fn camera(&self) -> Option<&Camera> {
        match &self.extra {
            TrackShape::Camera(camera) => Some(camera),
            _ => None,
        }
    }

    pub(crate) fn projection(&self) -> Value {
        serde_json::to_value(self).expect("serializable track node")
    }
}

impl Serialize for TrackNode {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        let n = &self.core;
        let count = match &self.extra {
            TrackShape::Plain => 0,
            TrackShape::Rigid(..) | TrackShape::Triangles(..) => 3,
            TrackShape::Billboard(_) | TrackShape::Camera(_) => 1,
        };
        let mut out = serializer.serialize_struct("TrackNode", 18 + count)?;
        out.serialize_field("kind", "node")?;
        out.serialize_field("className", n.class)?;
        out.serialize_field("name", &n.name)?;
        out.serialize_field("children", &ObjectValues(&n.children))?;
        out.serialize_field("childOccurrences", &n.children)?;
        out.serialize_field("transform", &n.basis)?;
        out.serialize_field("position", &n.position)?;
        out.serialize_field("scale", &n.scale)?;
        out.serialize_field("bounds0", &n.bounds0)?;
        out.serialize_field("serializedBoundsOverride", &n.bounds_override)?;
        out.serialize_field("cullingTraversalMode", &n.traversal_mode)?;
        out.serialize_field("bounds1", &n.bounds1)?;
        out.serialize_field("rawScalar", &n.scalar)?;
        out.serialize_field("nodeEnabled", &n.enabled)?;
        out.serialize_field(
            "slots",
            &n.slots.map(|value| value.map(ObjectOccurrence::value)),
        )?;
        out.serialize_field("slotOccurrences", &n.slots)?;
        out.serialize_field(
            "additionalProperty",
            &n.property.map(FieldOccurrence::value),
        )?;
        out.serialize_field("additionalPropertyOccurrence", &n.property)?;
        match &self.extra {
            TrackShape::Plain => {}
            TrackShape::Rigid(sort_depth, geometry) => {
                out.serialize_field("sortDepthBias", sort_depth)?;
                out.serialize_field("rigidGeometry", &geometry.value())?;
                out.serialize_field("rigidGeometryOccurrence", geometry)?;
            }
            TrackShape::Triangles(sort_depth, vertices) => {
                out.serialize_field("sortDepthBias", sort_depth)?;
                out.serialize_field("vertexData", &vertices.value())?;
                out.serialize_field("vertexDataOccurrence", vertices)?;
            }
            TrackShape::Billboard(mode) => out.serialize_field("orientationMode", mode)?,
            TrackShape::Camera(camera) => out.serialize_field("camera", camera)?,
        }
        out.end()
    }
}
