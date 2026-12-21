//! Borrow Object47 model nodes and their inherited render properties.
use super::{arr, field, num, resource_vec3, AssetGraph, R};
use crate::asset_core_scene::object_reference;
use openkart_resources::{
    asset_graph::{ModelAlpha, ModelDepth, ModelNodeRef, ModelPropertyRef},
    AssetField,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
pub(super) enum ModelNodeSource<'a> {
    Native(ModelNodeRef<'a>),
    Edited(&'a Value),
}

impl<'a> ModelNodeSource<'a> {
    pub(super) fn at(graph: &'a AssetGraph, id: u16, missing: &'static str) -> R<Self> {
        if let Some(node) = graph.model_node_view(id) {
            return Ok(Self::Native(node));
        }
        graph
            .object(id)
            .map(Self::Edited)
            .ok_or_else(|| missing.into())
    }

    pub(super) fn from_reference(graph: &'a AssetGraph, reference: &'a Value) -> R<Self> {
        if let Some(id) = object_reference(reference) {
            return Self::at(graph, id, "Asset graph object reference is dangling");
        }
        Ok(Self::Edited(graph.resolve(reference)?))
    }

    pub(super) fn class(self) -> Option<&'a str> {
        match self {
            Self::Native(node) => Some(node.class()),
            Self::Edited(node) => node["className"].as_str(),
        }
    }

    pub(super) fn name(self) -> &'a str {
        match self {
            Self::Native(node) => node.name(),
            Self::Edited(node) => node["name"].as_str().unwrap_or(""),
        }
    }

    pub(super) fn children(self) -> R<ModelChildren<'a>> {
        match self {
            Self::Native(node) => Ok(ModelChildren::Native(node)),
            Self::Edited(node) => Ok(ModelChildren::Edited(arr(&node["children"])?)),
        }
    }

    pub(super) fn optional_child(self, index: usize) -> Option<ModelLink<'a>> {
        match self {
            Self::Native(node) => node.child(index).map(ModelLink::Native),
            Self::Edited(node) => node["children"]
                .as_array()?
                .get(index)
                .map(ModelLink::Edited),
        }
    }

    pub(super) fn optional_resolved_first(self, graph: &'a AssetGraph) -> R<Option<ModelLink<'a>>> {
        match self {
            Self::Native(node) => Ok(node.child(0).map(ModelLink::Native)),
            Self::Edited(node) => Ok(field(graph, node, "children")?
                .as_array()
                .and_then(|children| children.first())
                .map(ModelLink::Edited)),
        }
    }

    #[track_caller]
    pub(super) fn sort_depth(self) -> R<f64> {
        match self {
            Self::Native(node) => {
                super::mesh_wires::finite_word(node.sort_depth().ok_or_else(|| {
                    super::number_error("missing", std::panic::Location::caller())
                })?)
            }
            Self::Edited(node) => num(&node["sortDepthBias"]),
        }
    }

    pub(super) fn typed_geometry(
        self,
        graph: &'a AssetGraph,
        field_name: &str,
    ) -> Option<&'a AssetField> {
        match self {
            Self::Native(node) => graph.typed_field(model_geometry_id(node, field_name)?),
            Self::Edited(node) => graph.geometry_field(&node[field_name]),
        }
    }

    pub(super) fn geometry_projection(
        self,
        graph: &'a AssetGraph,
        field_name: &str,
    ) -> R<&'a Value> {
        match self {
            Self::Native(node) => {
                model_geometry_id(node, field_name).map_or(Ok(&Value::Null), |id| {
                    graph
                        .field(id)
                        .ok_or_else(|| "Asset graph field reference is dangling".into())
                })
            }
            Self::Edited(node) => field(graph, node, field_name),
        }
    }

    pub(super) fn coating_origin(self, graph: &'a AssetGraph) -> R<CoatingOrigin<'a>> {
        match self.typed_geometry(graph, "geometry") {
            Some(AssetField::Rigid(mesh)) => Ok(CoatingOrigin::Native(mesh.positions.first())),
            _ => Ok(CoatingOrigin::Edited(
                &self.geometry_projection(graph, "geometry")?["positions"][0],
            )),
        }
    }

    fn property(self, graph: &'a AssetGraph, slot: usize) -> R<ModelPropertyRef<'a>> {
        let id = match self {
            Self::Native(node) => node.slot(slot),
            Self::Edited(node) => {
                let reference = &node["slots"][slot];
                if let Some(id) = object_reference(reference) {
                    Some(id)
                } else {
                    return Ok(ModelPropertyRef::Edited(graph.resolve(reference)?));
                }
            }
        };
        id.map_or(Ok(ModelPropertyRef::Other), |id| {
            Ok(graph.model_property(id)?)
        })
    }
}

pub(super) enum CoatingOrigin<'a> {
    Native(Option<&'a [openkart_resources::ResourceFloat; 3]>),
    Edited(&'a Value),
}

impl CoatingOrigin<'_> {
    pub(super) fn words(self) -> R<[f64; 3]> {
        match self {
            Self::Native(Some(row)) => Ok(row.map(|word| f32::from_bits(word.0) as f64)),
            Self::Native(None) => Err("Raw scene array field".into()),
            Self::Edited(value) => Ok(resource_vec3(value)?),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum ModelChildren<'a> {
    Native(ModelNodeRef<'a>),
    Edited(&'a [Value]),
}

impl<'a> ModelChildren<'a> {
    pub(super) fn get(self, index: usize) -> Option<ModelLink<'a>> {
        match self {
            Self::Native(node) => node.child(index).map(ModelLink::Native),
            Self::Edited(children) => children.get(index).map(ModelLink::Edited),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum ModelLink<'a> {
    Native(u16),
    Edited(&'a Value),
}

impl<'a> ModelLink<'a> {
    #[track_caller]
    pub(super) fn identity(self) -> R<f64> {
        match self {
            Self::Native(id) => Ok(f64::from(id)),
            Self::Edited(reference) => num(&reference["id"]),
        }
    }

    pub(super) fn resolve(self, graph: &'a AssetGraph) -> R<ModelNodeSource<'a>> {
        match self {
            Self::Native(id) => {
                ModelNodeSource::at(graph, id, "Asset graph object reference is dangling")
            }
            Self::Edited(reference) => ModelNodeSource::from_reference(graph, reference),
        }
    }
}

fn model_geometry_id(node: ModelNodeRef<'_>, field: &str) -> Option<u16> {
    let expected = if node.class() == "ReTriList" {
        "vertexData"
    } else {
        "geometry"
    };
    (field == expected).then(|| node.geometry_field()).flatten()
}

#[derive(Clone, Copy)]
pub(super) enum Property<'a, T> {
    Native(T),
    Edited(&'a Value),
}

impl<T> Property<'_, T> {
    #[track_caller]
    pub(super) fn number(self, name: &str, read: impl FnOnce(T) -> f64) -> R<f64> {
        match self {
            Self::Native(value) => Ok(read(value)),
            Self::Edited(value) => num(&value[name]),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Properties<'a> {
    pub(super) alpha: Property<'a, ModelAlpha>,
    pub(super) z: Property<'a, ModelDepth>,
}

impl Default for Properties<'_> {
    fn default() -> Self {
        Self {
            alpha: Property::Native(ModelAlpha {
                blend_enable: 0,
                src_blend: 2,
                dst_blend: 1,
                alpha_test_enable: 0,
                alpha_func: 8,
                alpha_ref: 0,
            }),
            z: Property::Native(ModelDepth {
                mode: 4,
                enabled: 1,
            }),
        }
    }
}

pub(super) fn property_state<'a>(
    graph: &'a AssetGraph,
    node: ModelNodeSource<'a>,
    mut state: Properties<'a>,
) -> R<Properties<'a>> {
    let alpha = node.property(graph, 3)?;
    let z = node.property(graph, 10)?;
    match alpha {
        ModelPropertyRef::Alpha(alpha) => state.alpha = Property::Native(alpha),
        ModelPropertyRef::Edited(row) if row["className"] == "AlphaProperty" => {
            state.alpha = Property::Edited(row);
        }
        _ => {}
    }
    match z {
        ModelPropertyRef::Depth(z) => state.z = Property::Native(z),
        ModelPropertyRef::Edited(row) if row["className"] == "ZBufProperty" => {
            state.z = Property::Edited(row);
        }
        _ => {}
    }
    Ok(state)
}

pub(super) fn properties<'a>(
    graph: &'a AssetGraph,
    root: &'a Value,
    parent: Properties<'a>,
    out: &mut BTreeMap<u16, Properties<'a>>,
    seen: &mut BTreeSet<u16>,
) -> R<()> {
    let id = root["id"].as_u64().ok_or("Raw model Object47 identity")? as u16;
    if !seen.insert(id) {
        return Err("Shared raw model scene node".into());
    }
    property_tree(
        graph,
        ModelNodeSource::from_reference(graph, root)?,
        id,
        parent,
        out,
        seen,
    )
}

fn property_tree<'a>(
    graph: &'a AssetGraph,
    node: ModelNodeSource<'a>,
    id: u16,
    parent: Properties<'a>,
    out: &mut BTreeMap<u16, Properties<'a>>,
    seen: &mut BTreeSet<u16>,
) -> R<()> {
    let state = property_state(graph, node, parent)?;
    out.insert(id, state);
    match node {
        ModelNodeSource::Native(node) => {
            for id in node.children() {
                if !seen.insert(id) {
                    return Err("Shared raw model scene node".into());
                }
                let child =
                    ModelNodeSource::at(graph, id, "Asset graph object reference is dangling")?;
                property_tree(graph, child, id, state, out, seen)?;
            }
        }
        ModelNodeSource::Edited(node) => {
            for child in arr(&node["children"])? {
                properties(graph, child, state, out, seen)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> AssetGraph {
        fn object(bytes: &mut Vec<u8>, id: u16, stamp: u32) {
            bytes.extend(0x47aa_u16.to_le_bytes());
            bytes.extend(stamp.to_le_bytes());
            bytes.extend(id.to_le_bytes());
        }
        fn node(bytes: &mut Vec<u8>, id: u16, children: u32) {
            object(bytes, id, 0x0e07033c);
            bytes.extend(0_u32.to_le_bytes());
            bytes.extend(children.to_le_bytes());
        }
        let mut bytes = Vec::new();
        node(&mut bytes, 1, 1);
        node(&mut bytes, 2, 0);
        bytes.extend([0; 15 * 4 + 6 * 4 + 1 + 4 + 6 * 4 + 4 + 1 + 12]);
        bytes.extend([0; 15 * 4 + 6 * 4 + 1 + 4 + 6 * 4 + 4 + 1 + 3]);
        bytes.push(1);
        object(&mut bytes, 3, 0x2359054b);
        bytes.push(1);
        bytes.extend(5_u32.to_le_bytes());
        bytes.extend(6_u32.to_le_bytes());
        bytes.push(1);
        bytes.extend(8_u32.to_le_bytes());
        bytes.push(128);
        bytes.extend([0; 6]);
        bytes.push(1);
        object(&mut bytes, 4, 0x1de904dc);
        bytes.extend(7_u32.to_le_bytes());
        bytes.extend([0; 2]); // Depth write and root XML link.
        openkart_resources::parse_model(&bytes, "model").unwrap()
    }

    #[test]
    fn authored_model_material_inheritance_matches_edited_object47_rows() {
        let read = |graph: &AssetGraph| {
            let mut state = BTreeMap::new();
            properties(
                graph,
                &graph.root["root"],
                Properties::default(),
                &mut state,
                &mut BTreeSet::new(),
            )
            .unwrap();
            let inherited = &state[&2];
            [
                inherited
                    .alpha
                    .number("srcBlend", |alpha| f64::from(alpha.src_blend))
                    .unwrap(),
                inherited
                    .alpha
                    .number("alphaRef", |alpha| f64::from(alpha.alpha_ref))
                    .unwrap(),
                inherited.z.number("mode", |z| f64::from(z.mode)).unwrap(),
                inherited
                    .z
                    .number("enabled", |z| f64::from(z.enabled))
                    .unwrap(),
            ]
        };
        let native = fixture();
        let mut compatibility = fixture();
        for id in compatibility.object_ids() {
            compatibility.object_mut(id).unwrap();
        }
        assert_eq!(read(&native), [5., 128., 7., 0.]);
        assert_eq!(read(&native), read(&compatibility));
    }
}
