use super::{arr, field, num, object_reference, AssetGraph, ControllerSource, SceneNode, R};
use openkart_resources::asset_graph::{MaterialKey, TrackRecordRef, TrackRenderProperty};
use serde_json::{json, Value};

#[derive(Clone, Copy)]
pub(crate) enum Property<'a> {
    Default,
    Native { id: u16, record: TrackRecordRef<'a> },
    Edited(&'a Value),
}

impl<'a> Property<'a> {
    pub(super) fn slot(graph: &'a AssetGraph, node: SceneNode<'a>, index: usize) -> R<Self> {
        let id = match node {
            SceneNode::Native { node, .. } => node.slot(index),
            SceneNode::Edited { value, .. } => {
                let reference = &value["slots"][index];
                if let Some(id) = object_reference(reference) {
                    Some(id)
                } else {
                    return Ok(Self::Edited(graph.resolve(reference)?));
                }
            }
        };
        let Some(id) = id else {
            return Ok(Self::Edited(&Value::Null));
        };
        if let Some(record) = graph.track_record_view(id) {
            return Ok(Self::Native { id, record });
        }
        graph
            .object(id)
            .map(Self::Edited)
            .ok_or("Asset graph object reference is dangling")
    }

    fn authored(self) -> Option<TrackRenderProperty> {
        match self {
            Self::Native { record, .. } => record.render_property(),
            Self::Default | Self::Edited(_) => None,
        }
    }

    pub(super) fn is_null(self) -> bool {
        matches!(self, Self::Edited(value) if value.is_null())
    }

    pub(super) fn compatibility(self, graph: &'a AssetGraph, default: &'a Value) -> R<&'a Value> {
        match self {
            Self::Default => Ok(default),
            Self::Native { id, .. } => graph
                .object(id)
                .ok_or("Asset graph object reference is dangling"),
            Self::Edited(value) => Ok(value),
        }
    }

    pub(crate) fn aura_alpha(self, graph: &AssetGraph) -> R<Value> {
        let default = json!({
            "blendEnable": 0, "srcBlend": 2, "dstBlend": 1,
            "alphaTestEnable": 0, "compare": 8, "alphaRef": 0,
        });
        let mut row = self.compatibility(graph, &default)?.clone();
        row["blendEnable"] = json!(1);
        row["srcBlend"] = json!(5);
        row["dstBlend"] = json!(2);
        Ok(row)
    }

    pub(super) fn write_key(self, output: &mut MaterialKey, kind: PropertyKey) -> R<()> {
        match self {
            Self::Native { id, .. } => output.object(id),
            Self::Edited(row) if row.get("kind").is_some() => output.edited(row),
            Self::Edited(row) if !matches!(kind, PropertyKey::Texture | PropertyKey::Material) => {
                let mut edited = row.clone();
                edited["kind"] = kind.label().into();
                output.edited(&edited)
            }
            _ => {
                output.literal(kind.default_key());
                Ok(())
            }
        }
    }

    pub(crate) fn texture_scalar(self) -> R<f64> {
        match self {
            Self::Default => Ok(1.),
            Self::Edited(row) => num(&row["scalar"]),
            Self::Native { .. } => match self.authored() {
                Some(TrackRenderProperty::Texture(texture)) => {
                    let scalar = f32::from_bits(texture.scalar.0) as f64;
                    scalar
                        .is_finite()
                        .then_some(scalar)
                        .ok_or("Raw scene numeric field")
                }
                _ => Err("Raw scene numeric field"),
            },
        }
    }

    pub(crate) fn toon_words(self) -> R<[f64; 9]> {
        match self {
            Self::Default => Ok(DEFAULT_TOON_WORDS.map(f64::from)),
            Self::Edited(row) => super::numbers(&row["words"])?
                .try_into()
                .map_err(|_| "Raw toon mode/key"),
            Self::Native { .. } => match self.authored() {
                Some(TrackRenderProperty::Toon { words, .. }) => Ok(words.map(f64::from)),
                _ => Err("Raw scene array field"),
            },
        }
    }

    pub(crate) fn toon_enabled(self) -> R<bool> {
        match self {
            Self::Default => Ok(true),
            Self::Edited(row) => Ok(num(&row["flags"][1])? != 0.),
            Self::Native { .. } => match self.authored() {
                Some(TrackRenderProperty::Toon { flags, .. }) => Ok(flags[1] != 0),
                _ => Err("Raw scene numeric field"),
            },
        }
    }

    pub(crate) fn alpha_controller(self, graph: &'a AssetGraph) -> R<ControllerSource<'a>> {
        match self {
            Self::Edited(row) => ControllerSource::from_reference(graph, &row["alphaController"]),
            _ => {
                let id = match self.authored() {
                    Some(TrackRenderProperty::Texture(texture)) => texture.alpha_controller,
                    _ => None,
                };
                ControllerSource::from_optional_id(graph, id)
            }
        }
    }

    pub(crate) fn uv_controllers(self) -> R<ControllerLinks<'a, 5>> {
        match self {
            Self::Default => Ok(ControllerLinks::Native([None; 5])),
            Self::Edited(row) => Ok(ControllerLinks::Edited(arr(&row["uvControllers"])?)),
            Self::Native { .. } => match self.authored() {
                Some(TrackRenderProperty::Texture(texture)) => {
                    Ok(ControllerLinks::Native(texture.uv_controllers))
                }
                _ => Err("Raw scene array field"),
            },
        }
    }

    pub(crate) fn color_controllers(self) -> R<ControllerLinks<'a, 4>> {
        match self {
            Self::Default => Ok(ControllerLinks::Native([None; 4])),
            Self::Edited(row) => Ok(ControllerLinks::Edited(arr(&row["controllers"])?)),
            Self::Native { .. } => match self.authored() {
                Some(TrackRenderProperty::Material(material)) => {
                    Ok(ControllerLinks::Native(material.controller_ids()))
                }
                _ => Err("Raw scene array field"),
            },
        }
    }

    pub(crate) fn decoration_uv(self, graph: &'a AssetGraph) -> R<ControllerLinks<'a, 5>> {
        if let Self::Edited(row) = self {
            return Ok(ControllerLinks::Edited(
                field(graph, row, "uvControllers")?
                    .as_array()
                    .map_or(&[], Vec::as_slice),
            ));
        }
        Ok(match self.authored() {
            Some(TrackRenderProperty::Texture(texture)) => {
                ControllerLinks::Native(texture.uv_controllers)
            }
            _ => ControllerLinks::Edited(&[]),
        })
    }

    pub(crate) fn decoration_colors(self, graph: &'a AssetGraph) -> R<ControllerLinks<'a, 4>> {
        if let Self::Edited(row) = self {
            return Ok(ControllerLinks::Edited(
                field(graph, row, "controllers")?
                    .as_array()
                    .map_or(&[], Vec::as_slice),
            ));
        }
        Ok(match self.authored() {
            Some(TrackRenderProperty::Material(material)) => {
                ControllerLinks::Native(material.controller_ids())
            }
            _ => ControllerLinks::Edited(&[]),
        })
    }
}

// Preserve the manifest's key order, including null fields on edited textures.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TextureBinding<'a> {
    address_u: Value,
    address_v: Value,
    mag_filter: Value,
    max_anisotropy: Value,
    min_filter: Value,
    mip_filter: Value,
    pub(super) name: &'a Value,
    node: usize,
    scalar: Value,
    texture_op: Value,
    toon: bool,
    transparent: bool,
}

impl<'a> Properties<'a> {
    pub(crate) fn texture_binding(
        &self,
        graph: &'a AssetGraph,
        node: usize,
        toon: bool,
    ) -> R<TextureBinding<'a>> {
        if let Some(TrackRenderProperty::Texture(t)) = self.texture.authored() {
            let name = t.name_field.map_or(Ok(&Value::Null), |id| {
                graph
                    .field(id)
                    .ok_or("Asset graph field reference is dangling")
            })?;
            return Ok(TextureBinding {
                address_u: t.address_u.into(),
                address_v: t.address_v.into(),
                mag_filter: t.mag_filter.into(),
                max_anisotropy: t.max_anisotropy.into(),
                min_filter: t.min_filter.into(),
                mip_filter: t.mip_filter.into(),
                name,
                node,
                scalar: t.scalar.into(),
                texture_op: t.texture_op.into(),
                toon,
                transparent: self.alpha.blend_enable()? != 0.,
            });
        }
        let row = match self.texture {
            Property::Edited(row) => row,
            _ => &Value::Null,
        };
        let default = matches!(self.texture, Property::Default);
        Ok(TextureBinding {
            address_u: row["addressU"].clone(),
            address_v: row["addressV"].clone(),
            mag_filter: row["magFilter"].clone(),
            max_anisotropy: row["maxAnisotropy"].clone(),
            min_filter: row["minFilter"].clone(),
            mip_filter: row["mipFilter"].clone(),
            name: field(graph, row, "name")?,
            node,
            scalar: if default {
                1.into()
            } else {
                row["scalar"].clone()
            },
            texture_op: if default {
                1.into()
            } else {
                row["textureOp"].clone()
            },
            toon,
            transparent: self.alpha.blend_enable()? != 0.,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum PropertyKey {
    Texture,
    Alpha,
    Material,
    Zbuffer,
    Backface,
}

impl PropertyKey {
    fn label(self) -> &'static str {
        match self {
            Self::Texture => "texture",
            Self::Alpha => "alpha",
            Self::Material => "material",
            Self::Zbuffer => "zbuffer",
            Self::Backface => "backface",
        }
    }

    fn default_key(self) -> &'static str {
        match self {
            Self::Texture => {
                r#"{"addressU":1,"addressV":1,"kind":"texture","magFilter":1,"maxAnisotropy":1,"minFilter":1,"mipFilter":0,"scalar":1,"textureOp":1,"uvControllerOccurrences":[],"uvControllers":[],}"#
            }
            Self::Alpha => {
                r#"{"alphaRef":0,"alphaTestEnable":0,"blendEnable":0,"compare":8,"dstBlend":1,"kind":"alpha","srcBlend":2,}"#
            }
            Self::Material => {
                r#"{"ambient":4294967295,"controllerOccurrences":[],"controllers":[],"diffuse":4294967295,"emissive":4294967295,"kind":"material","mode":0,"power":1,"reserved":0,"specular":4294967295,}"#
            }
            Self::Zbuffer => r#"{"kind":"zbuffer","zFunc":4,"zWrite":1,}"#,
            Self::Backface => r#"{"cull":2,"kind":"backface",}"#,
        }
    }
}

const DEFAULT_TOON_WORDS: [u32; 9] = [1, 4, u32::MAX, 1065353216, 0, 2, 0, 4278190080, 2130706432];

// The edited arm reads the original authored field at exactly the point where
// its value is used. Missing or malformed edits retain the old validation.
macro_rules! number_field {
    ($method:ident, $key:literal, $default:expr, $pattern:pat => $value:expr) => {
        pub(crate) fn $method(self) -> R<f64> {
            match self {
                Self::Default => Ok($default),
                Self::Edited(row) => num(&row[$key]),
                Self::Native { .. } => match self.authored() {
                    Some($pattern) => Ok(f64::from($value)),
                    _ => Err("Raw scene numeric field"),
                },
            }
        }
    };
}

impl Property<'_> {
    number_field!(blend_enable, "blendEnable", 0., TrackRenderProperty::Alpha { blend_enable, .. } => blend_enable);
    number_field!(src_blend, "srcBlend", 2., TrackRenderProperty::Alpha { src_blend, .. } => src_blend);
    number_field!(dst_blend, "dstBlend", 1., TrackRenderProperty::Alpha { dst_blend, .. } => dst_blend);
    number_field!(alpha_test_enable, "alphaTestEnable", 0., TrackRenderProperty::Alpha { alpha_test_enable, .. } => alpha_test_enable);
    number_field!(compare, "compare", 8., TrackRenderProperty::Alpha { compare, .. } => compare);
    number_field!(alpha_ref, "alphaRef", 0., TrackRenderProperty::Alpha { alpha_ref, .. } => alpha_ref);
    number_field!(cull, "cull", 2., TrackRenderProperty::Backface(value) => value);
    number_field!(fog_selector, "selector", 0., TrackRenderProperty::Fog { selector, .. } => selector);
    number_field!(material_mode, "mode", 0., TrackRenderProperty::Material(material) => material.mode);
    number_field!(ambient, "ambient", f64::from(u32::MAX), TrackRenderProperty::Material(material) => material.ambient);
    number_field!(diffuse, "diffuse", f64::from(u32::MAX), TrackRenderProperty::Material(material) => material.diffuse);
    number_field!(specular, "specular", f64::from(u32::MAX), TrackRenderProperty::Material(material) => material.specular);
    number_field!(emissive, "emissive", f64::from(u32::MAX), TrackRenderProperty::Material(material) => material.emissive);
    number_field!(texture_op, "textureOp", 1., TrackRenderProperty::Texture(texture) => texture.texture_op);
    number_field!(wire_enabled, "enabled", 0., TrackRenderProperty::Wire(enabled) => enabled);
    number_field!(z_func, "zFunc", 4., TrackRenderProperty::Zbuffer { z_func, .. } => z_func);
    number_field!(z_write, "zWrite", 1., TrackRenderProperty::Zbuffer { z_write, .. } => z_write);
}

#[derive(Clone, Copy)]
pub(crate) enum ControllerLinks<'a, const N: usize> {
    Native([Option<u16>; N]),
    Edited(&'a [Value]),
}

impl<'a, const N: usize> ControllerLinks<'a, N> {
    pub(crate) fn len(self) -> usize {
        match self {
            Self::Native(links) => links.len(),
            Self::Edited(links) => links.len(),
        }
    }

    pub(crate) fn get(self, graph: &'a AssetGraph, index: usize) -> R<ControllerSource<'a>> {
        match self {
            Self::Native(links) => ControllerSource::from_optional_id(graph, links[index]),
            Self::Edited(links) => {
                ControllerSource::from_reference(graph, links.get(index).unwrap_or(&Value::Null))
            }
        }
    }

    pub(crate) fn iter(
        self,
        graph: &'a AssetGraph,
    ) -> impl Iterator<Item = R<ControllerSource<'a>>> {
        (0..self.len()).map(move |index| self.get(graph, index))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Properties<'a> {
    pub alpha: Property<'a>,
    pub back: Property<'a>,
    pub fog: Property<'a>,
    pub material: Property<'a>,
    pub texture: Property<'a>,
    pub toon: Property<'a>,
    pub wire: Property<'a>,
    pub z: Property<'a>,
}

impl Default for Properties<'_> {
    fn default() -> Self {
        use Property::Default;
        Self {
            alpha: Default,
            back: Default,
            fog: Default,
            material: Default,
            texture: Default,
            toon: Default,
            wire: Default,
            z: Default,
        }
    }
}
