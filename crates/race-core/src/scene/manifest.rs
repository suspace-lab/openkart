//! Build scene requirements directly from the CPU graph, without a view or GPU.
use super::*;
use crate::RuntimeError;
fn error(message: &str) -> RuntimeError {
    message.into()
}

#[derive(Default)]
struct DurationWalk {
    native: Vec<u64>,
    edited: std::collections::BTreeSet<usize>,
    links: Vec<openkart_resources::asset_graph::AnimationReference>,
}

impl DurationWalk {
    fn insert(&mut self, key: SceneIdentity) -> bool {
        // Object and field IDs have separate 16-bit namespaces. Edited values
        // retain pointer identity, even when they share identical contents.
        let bit = match key {
            SceneIdentity::Native(id) => usize::from(id) * 2,
            SceneIdentity::NativeField(id) => usize::from(id) * 2 + 1,
            SceneIdentity::Edited(ptr) => return self.edited.insert(ptr),
        };
        let word = bit / 64;
        if self.native.len() <= word {
            self.native.resize(word + 1, 0);
        }
        let mask = 1 << (bit % 64);
        let fresh = self.native[word] & mask == 0;
        self.native[word] |= mask;
        fresh
    }
}

fn duration(g: &AssetGraph, value: &Value, seen: &mut DurationWalk) -> R<f64> {
    if let Some(id) = object_reference(value) {
        return duration_object(g, id, seen);
    }
    if value.get("$object").is_none() && value.get("$objectValue").is_none() {
        if let Some(id) = value
            .get("$field")
            .or_else(|| value.get("$fieldValue"))
            .and_then(Value::as_u64)
            .and_then(|id| u16::try_from(id).ok())
        {
            return duration_field(g, id, seen);
        }
    }
    duration_resolved(g, g.resolve(value)?, seen)
}

fn duration_resolved(g: &AssetGraph, value: &Value, seen: &mut DurationWalk) -> R<f64> {
    if !value.is_object() && !value.is_array() {
        return Ok(0.);
    }
    if !seen.insert(SceneIdentity::Edited(value as *const Value as usize)) {
        return Ok(0.);
    }
    let mut result = g.resolve(&value["base"])?["stopTimeWord"]
        .as_f64()
        .unwrap_or(0.);
    match value {
        Value::Array(values) => {
            for child in values {
                result = result.max(duration(g, child, seen)?);
            }
        }
        Value::Object(values) => {
            for child in values.values() {
                result = result.max(duration(g, child, seen)?);
            }
        }
        _ => {}
    }
    Ok(result)
}
fn duration_object(g: &AssetGraph, id: u16, seen: &mut DurationWalk) -> R<f64> {
    use openkart_resources::asset_graph::AnimationReference;
    if !seen.insert(SceneIdentity::Native(id)) {
        return Ok(0.);
    }
    let start = seen.links.len();
    let Some(stop) = g.scene_duration_links(id, &mut seen.links) else {
        return duration_resolved(
            g,
            g.object(id)
                .ok_or("Asset graph object reference is dangling")?,
            seen,
        );
    };
    let mut end = f64::from(stop);
    for i in start..seen.links.len() {
        let child = match seen.links[i] {
            AnimationReference::Object(id) => duration_object(g, id, seen)?,
            AnimationReference::Field(id) => duration_field(g, id, seen)?,
        };
        end = end.max(child);
    }
    seen.links.truncate(start);
    Ok(end)
}

fn duration_field(g: &AssetGraph, id: u16, seen: &mut DurationWalk) -> R<f64> {
    use openkart_resources::AssetField;
    if !seen.insert(SceneIdentity::NativeField(id)) {
        return Ok(0.);
    }
    let field = g
        .typed_field(id)
        .ok_or("Asset graph field reference is dangling")?;
    match field {
        AssetField::Vertex(mesh) => match mesh.property_id() {
            Some(id) => duration_object(g, id, seen),
            None => Ok(0.),
        },
        AssetField::Morph(morph) => {
            let mut end = 0_f64;
            for target in morph.targets() {
                end = end.max(duration_field(g, target.keys, seen)?);
            }
            Ok(end)
        }
        AssetField::Data(value) => duration_resolved(g, value, seen),
        _ => Ok(0.),
    }
}

fn last_decoration_key(g: &AssetGraph, keys: SceneKeys<'_>, multiple: bool) -> R<f64> {
    let rows = keys.rows(g)?;
    Ok(if rows.len() > if multiple { 1 } else { 0 } {
        word(rows.last().unwrap().as_ref(), 0)? as f64
    } else {
        0.
    })
}

fn decoration_channel(g: &AssetGraph, controller: ControllerSource<'_>) -> R<f64> {
    use openkart_resources::{asset_graph::TrackController, AssetField};
    let value = match controller {
        ControllerSource::Native {
            controller:
                TrackController::Prs {
                    position,
                    rotation,
                    scale,
                    first_last_cache,
                    ..
                },
            ..
        } => {
            let mut end = 0_f64;
            for (index, key) in [position, rotation, scale].into_iter().enumerate() {
                if !SceneKeys::from_field(g, key)?.is_null() {
                    end = end.max(f64::from(first_last_cache[index * 2 + 1]));
                }
            }
            return Ok(end);
        }
        ControllerSource::Native {
            controller:
                TrackController::Scalar {
                    keys,
                    contributes_decoration_duration: true,
                    ..
                },
            ..
        } => {
            return last_decoration_key(g, SceneKeys::from_field(g, Some(keys))?, true);
        }
        ControllerSource::Native {
            id,
            controller: TrackController::Morph { data, .. },
        } => {
            if let Some(AssetField::Morph(morph)) = g.typed_field(data) {
                let mut end = 0_f64;
                for target in morph.targets() {
                    end = end.max(last_decoration_key(
                        g,
                        SceneKeys::from_field(g, Some(target.keys))?,
                        false,
                    )?);
                }
                return Ok(end);
            }
            g.object(id)
                .ok_or("Asset graph object reference is dangling")?
        }
        ControllerSource::Native { .. } | ControllerSource::Other(_) => return Ok(0.),
        ControllerSource::Edited(value) => value,
    };
    match value["kind"].as_str().unwrap_or("") {
        "prs" => {
            let cache = arr(&value["firstLastCache"])?;
            let mut end = 0_f64;
            for (index, key) in ["position", "rotation", "scale"].into_iter().enumerate() {
                if !SceneKeys::read(g, &value[key])?.is_null() {
                    end = end.max(num(&cache[index * 2 + 1])?);
                }
            }
            Ok(end)
        }
        "morph-controller" => {
            let mut end = 0_f64;
            for target in arr(field(g, value, "data")?)? {
                end = end.max(last_decoration_key(
                    g,
                    SceneKeys::read(g, &target["keys"])?,
                    false,
                )?);
            }
            Ok(end)
        }
        "visibility" | "float-controller" | "color-controller" => {
            last_decoration_key(g, SceneKeys::read(g, &value["keys"])?, true)
        }
        _ => Ok(0.),
    }
}

fn decoration_duration(g: &AssetGraph, node: SceneNode<'_>, equipped: bool) -> R<f64> {
    use openkart_resources::asset_graph::TrackController;
    let mut duration = 0_f64;
    if equipped {
        for i in [0, 1] {
            duration = duration.max(decoration_channel(g, node.controller(g, i)?)?);
        }
        duration = duration.max(decoration_channel(g, node.vertex_controller(g)?)?);
        let texture = node.property(g, 7)?;
        for controller in texture.decoration_uv(g)?.iter(g) {
            duration = duration.max(decoration_channel(g, controller?)?);
        }
        duration = duration.max(decoration_channel(g, texture.alpha_controller(g)?)?);
        let material = node.property(g, 6)?;
        for controller in material.decoration_colors(g)?.iter(g) {
            duration = duration.max(decoration_channel(g, controller?)?);
        }
    } else {
        match node.controller(g, 1)? {
            ControllerSource::Native {
                controller:
                    TrackController::Prs {
                        first_last_cache, ..
                    },
                ..
            } => {
                for value in first_last_cache {
                    duration = duration.max(f64::from(value));
                }
            }
            ControllerSource::Edited(prs) if prs["kind"] == "prs" => {
                for value in arr(&prs["firstLastCache"])? {
                    duration = duration.max(num(value)?);
                }
            }
            _ => {}
        }
    }
    for child in node.children(g)? {
        duration = duration.max(decoration_duration(g, child?, equipped)?);
    }
    Ok(duration)
}
/// Small texture/node binding manifest; raw geometry/controllers never leave Rust.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct SceneManifest<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    authored_camera: Option<Value>,
    decoration_duration: f64,
    duration: f64,
    equipped_aura_duration: f64,
    nodes: Vec<SceneBinding<'a>>,
    root_kind: &'a str,
    root_object: u16,
    textures: Vec<TextureBinding<'a>>,
    toon: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    track_projection_bindings: Option<bool>,
}

pub fn requirements(g: &AssetGraph) -> Result<String, RuntimeError> {
    let compiled = compile(g, &[]).map_err(error)?;
    let nodes = &compiled.nodes;
    let mut textures = vec![];
    let mut bindings = Vec::with_capacity(nodes.len());
    for (i, n) in nodes.iter().enumerate() {
        let class = n.source.class().unwrap_or("");
        bindings.push(compiled.binding(i, None));
        if !n.source.matrix_only()
            && !n.source.skip_collection()
            && matches!(class, "ReTriList" | "ReTriStrip" | "ReToonRigid")
        {
            textures.push(
                n.state
                    .texture_binding(g, i, class == "ReToonRigid")
                    .map_err(error)?,
            );
        }
    }
    scene_manifest(g, &compiled, bindings, textures).and_then(|value| {
        serde_json::to_string(&value).map_err(|_| error("Raw scene manifest serialization"))
    })
}

fn scene_manifest<'a>(
    g: &'a AssetGraph,
    compiled: &crate::scene::Compiled,
    bindings: Vec<SceneBinding<'a>>,
    textures: Vec<TextureBinding<'a>>,
) -> Result<SceneManifest<'a>, RuntimeError> {
    let nodes = &compiled.nodes;
    let scene_root = nodes
        .first()
        .ok_or_else(|| error("Decoration scene root"))?
        .source;
    let root_kind = if g.root_course().is_some() {
        "track"
    } else if object_reference(&g.root["root"])
        .and_then(|id| g.track_node_view(id))
        .is_some()
    {
        "node"
    } else {
        g.resolve(&g.root["root"]).map_err(error)?["kind"]
            .as_str()
            .unwrap_or("")
    };
    let root_object = *compiled
        .objects
        .first()
        .ok_or_else(|| error("Decoration scene root"))?;
    let decoration_duration_ms = decoration_duration(g, scene_root, false).map_err(error)?;
    let equipped_aura_duration = decoration_duration(g, scene_root, true).map_err(error)?;
    let duration = duration(g, &g.root, &mut DurationWalk::default()).map_err(error)?;
    let authored_camera = if root_kind == "node" {
        first_authored_camera(compiled)
            .map(serde_json::to_value)
            .transpose()
            .map_err(|_| error("Raw scene camera serialization"))?
    } else {
        None
    };
    Ok(SceneManifest {
        authored_camera,
        decoration_duration: decoration_duration_ms,
        duration,
        equipped_aura_duration,
        nodes: bindings,
        root_kind,
        root_object,
        textures,
        toon: nodes
            .iter()
            .any(|n| n.source.class() == Some("ReToonRigid")),
        track_projection_bindings: (root_kind == "track").then_some(true),
    })
}

#[derive(serde::Serialize)]
struct AuthoredCamera {
    object: u16,
    #[serde(flatten)]
    optics: openkart_resources::asset_graph::CameraOptics,
}

fn first_authored_camera(compiled: &crate::scene::Compiled) -> Option<AuthoredCamera> {
    // Compiled scene nodes follow the source's pre-order traversal. Keep the
    // first camera, including an unsupported one, as the former host walk did.
    let index = compiled
        .nodes
        .iter()
        .position(|node| node.source.class() == Some("ReCamera"))?;
    Some(AuthoredCamera {
        object: compiled.objects[index],
        optics: compiled.nodes[index].source.camera(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duration_visited_ids_do_not_alias_across_namespaces_or_bitset_growth() {
        let mut walk = DurationWalk::default();
        for id in [0, 31, 32, u16::MAX] {
            assert!(walk.insert(SceneIdentity::Native(id)));
            assert!(walk.insert(SceneIdentity::NativeField(id)));
            assert!(walk.insert(SceneIdentity::Edited(usize::from(id))));
        }
        for id in [u16::MAX, 32, 31, 0] {
            assert!(!walk.insert(SceneIdentity::Native(id)));
            assert!(!walk.insert(SceneIdentity::NativeField(id)));
            assert!(!walk.insert(SceneIdentity::Edited(usize::from(id))));
        }
    }

    use std::collections::BTreeMap;
    fn element(name: &str) -> Value {
        json!({
            "kind":"node","className":"Relement","name":name,
            "position":[0.,0.,0.],"scale":[1.,1.,1.],
            "transform":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]],
            "serializedBoundsOverride":0.,"cullingTraversalMode":0.,"nodeEnabled":1.,
            "bounds0":{"min":[0.,0.,0.],"max":[0.,0.,0.]},
            "slots":[null,null,null,null,null,null,null,null,null,null,null],
            "children":[]
        })
    }
    #[test]
    fn offline_sampling_preserves_the_live_scene_and_releases_temporary_columns() {
        let mut root = element("moving");
        root["position"] = json!([2., 3., 4.]);
        let graph = AssetGraph {
            root: json!({"root":{"$objectValue":1}}),
            objects: BTreeMap::from([(1, root)]).into(),
            fields: Default::default(),
            base: None,
            road_records: Default::default(),
        };
        let mut world = World::new();
        core::prepare_world(&mut world);
        let resident = compile(&graph, &[1]).unwrap().install(&mut world).unwrap();
        let mut columns = world.query::<&core::SceneColumns>();
        assert_eq!(columns.iter(&world).count(), 1);
        assert_eq!(
            sample_track_motion(&mut world, true, &graph, &[1], &[0.]),
            Err("Offline motion sampling requires an idle runtime")
        );
        assert_eq!(
            sample_track_motion(&mut world, true, &graph, &[1], &[-1.]),
            Err("Invalid offline motion sample ages or roots")
        );
        for _ in 0..2 {
            let points = sample_track_motion(&mut world, false, &graph, &[1], &[0., 16.]).unwrap();
            assert_eq!(points, [2., 3., 4., 2., 3., 4.]);
            assert_eq!(columns.iter(&world).count(), 1);
            assert!(world
                .resource::<core::SceneIndex>()
                .entity(resident)
                .is_some());
        }
        core::scenes::dispose(&mut world, resident);
    }

    fn manifest_of(graph: &AssetGraph) -> Value {
        let compiled = crate::scene::compile(graph, &[]).unwrap();
        serde_json::to_value(super::scene_manifest(graph, &compiled, vec![], vec![]).unwrap())
            .unwrap()
    }
    #[test]
    fn manifest_names_the_compile_start_without_projecting_the_graph() {
        let node = AssetGraph {
            root: json!({"root":{"$objectValue":1}}),
            objects: BTreeMap::from([(1, element("root"))]).into(),
            fields: BTreeMap::new(),
            base: None,
            road_records: Default::default(),
        };
        let manifest = manifest_of(&node);
        assert_eq!(manifest["rootKind"], "node");
        assert_eq!(manifest["rootObject"], 1);
        assert!(
            manifest.get("objects").is_none(),
            "manifest must not carry the object graph"
        );
        let track = AssetGraph {
            root: json!({"root":{"$objectValue":1}}),
            objects: BTreeMap::from([
                (
                    1,
                    json!({"kind":"track","scene":{"$objectValue":2},"trackObjects":[]}),
                ),
                (2, element("scene")),
            ])
            .into(),
            fields: BTreeMap::new(),
            base: None,
            road_records: Default::default(),
        };
        let manifest = manifest_of(&track);
        assert_eq!(manifest["rootKind"], "track");
        assert_eq!(manifest["rootObject"], 2);
    }

    #[test]
    fn manifest_keeps_first_authored_camera_and_its_source_identity() {
        let mut root = element("root");
        root["children"] = json!([{"$objectValue":8},{"$objectValue":3}]);
        let mut first = element("first");
        first["className"] = json!("ReCamera");
        first["camera"] = json!({
            "projectionMode": 2,
            "fieldOfViewDegrees": 37.5,
            "nearClip": 0.125,
            "farClip": {"$float32": 0x7f800000_u32},
            "fieldOfViewController": {"$objectValue":18}
        });
        let mut second = element("second");
        second["className"] = json!("ReCamera");
        second["camera"] = json!({"projectionMode":0});
        let graph = AssetGraph {
            root: json!({"root":{"$objectValue":1}}),
            objects: BTreeMap::from([
                (1, root),
                (3, second),
                (8, first),
                (
                    18,
                    json!({"kind":"float-controller","base":{"stopTimeWord":0}}),
                ),
            ])
            .into(),
            fields: BTreeMap::new(),
            base: None,
            road_records: Default::default(),
        };
        assert_eq!(
            manifest_of(&graph)["authoredCamera"],
            json!({
                "object": 8,
                "projectionMode": 2,
                "fieldOfViewDegrees": 37.5,
                "nearClip": 0.125,
                "farClip": {"$float32": 0x7f800000_u32},
                "animatedOptics": true
            })
        );
    }
}
