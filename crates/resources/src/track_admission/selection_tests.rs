//! Independent unoptimized run_graph path versus the shallow selection path.
//! No external assets, timing or second World involved.
use super::{selection::TrackObject, *};
use std::collections::BTreeMap;
use std::sync::Arc;

fn parsed_event_course(
    strip: bool,
    indices: &[u16],
    first_word: u32,
    valid_backface: bool,
) -> AssetGraph {
    parsed_geometry_course(strip, indices, first_word, valid_backface, None, None)
}

#[test]
fn direct_course_binding_wire_preserves_ids_and_float_words() {
    use crate::track_summary::{run, wire_json};

    for word in [0x8000_0000, 0x7fc0_0023, 0.1_f32.to_bits()] {
        let graph = parsed_event_course(false, &[0, 1, 2], word, true);
        let expected = run(&graph, "courseBindings", None, false, false).unwrap();
        let wire = wire_json(&graph, "courseBindings", None, false, false).unwrap();
        let decoded: Value = serde_json::from_str(&wire).unwrap();
        assert_eq!(decoded, expected);
        assert_eq!(decoded["root"]["id"], 1);
        assert_eq!(decoded["objects"]["3"]["property"]["field"], 44);
        let first = &decoded["nodes"]["4"]["positions"][0][0];
        let value = f32::from_bits(word);
        if value.is_finite() {
            assert_eq!(
                first.as_f64().unwrap().to_bits(),
                f64::from(value).to_bits()
            );
        } else {
            assert_eq!(first["$float32"], word);
        }
    }
}

#[derive(Clone, Copy)]
struct ObstacleFixture<'a> {
    vel_factor: Option<&'a str>,
    position_kind: u32,
    rotation_scalar_kind: u32,
    positions: bool,
}

fn parsed_geometry_course(
    strip: bool,
    indices: &[u16],
    first_word: u32,
    valid_backface: bool,
    obstacle: Option<ObstacleFixture<'_>>,
    road: Option<&str>,
) -> AssetGraph {
    parsed_geometry_and_route_course(
        strip,
        indices,
        first_word,
        valid_backface,
        obstacle,
        road,
        false,
    )
}

fn parsed_geometry_and_route_course(
    strip: bool,
    indices: &[u16],
    first_word: u32,
    valid_backface: bool,
    obstacle: Option<ObstacleFixture<'_>>,
    road: Option<&str>,
    route: bool,
) -> AssetGraph {
    fn string(bytes: &mut Vec<u8>, value: &str) {
        bytes.extend((value.encode_utf16().count() as u32).to_le_bytes());
        for unit in value.encode_utf16() {
            bytes.extend(unit.to_le_bytes());
        }
    }
    fn header(bytes: &mut Vec<u8>, stamp: u32, id: u16) {
        bytes.extend(0x47aa_u16.to_le_bytes());
        bytes.extend(stamp.to_le_bytes());
        bytes.extend(id.to_le_bytes());
    }
    fn named(bytes: &mut Vec<u8>, stamp: u32, id: u16, name: &str) {
        header(bytes, stamp, id);
        string(bytes, name);
    }
    fn reference(bytes: &mut Vec<u8>, id: u16) {
        bytes.extend(0x47bb_u16.to_le_bytes());
        bytes.extend(id.to_le_bytes());
    }
    fn xml_node(bytes: &mut Vec<u8>, name: &str, attributes: &[(&str, &str)], children: u32) {
        string(bytes, name);
        string(bytes, "");
        bytes.extend((attributes.len() as u32).to_le_bytes());
        for &(name, value) in attributes {
            string(bytes, name);
            string(bytes, value);
        }
        bytes.extend(children.to_le_bytes());
    }
    fn xml_field(bytes: &mut Vec<u8>, id: u16, children: u32) {
        bytes.push(1);
        bytes.extend(0x27aa_u16.to_le_bytes());
        bytes.extend(id.to_le_bytes());
        xml_node(bytes, "property", &[], children);
    }

    const NODE_BEFORE_SLOTS: usize = 15 * 4 + 6 * 4 + 1 + 4 + 6 * 4 + 4 + 1;
    let pose = |bytes: &mut Vec<u8>| {
        let start = bytes.len();
        bytes.resize(start + NODE_BEFORE_SLOTS, 0);
        if road.is_some() {
            for index in [0, 4, 8, 12, 13, 14] {
                let offset = start + index * 4;
                bytes[offset..offset + 4].copy_from_slice(&1_f32.to_le_bytes());
            }
        }
    };

    let mut bytes = Vec::new();
    named(&mut bytes, 0x28f90598, 1, "course");
    named(&mut bytes, 0x0e07033c, 2, "event scene");
    bytes.extend(2_u32.to_le_bytes());
    named(
        &mut bytes,
        if strip { 0x14fc03f8 } else { 0x10d40382 },
        4,
        "triangle",
    );
    bytes.extend(0_u32.to_le_bytes());
    pose(&mut bytes);
    bytes.push(0);
    bytes.push(u8::from(obstacle.is_some()));
    if let Some(config) = obstacle {
        header(&mut bytes, 0x224b052a, 6);
        bytes.extend([0; 8 * 4]); // Controller base.
        bytes.push(1);
        bytes.extend(0x27aa_u16.to_le_bytes());
        bytes.extend(50_u16.to_le_bytes());
        bytes.extend(config.position_kind.to_le_bytes());
        bytes.extend(1_u32.to_le_bytes());
        let position_width = match config.position_kind {
            0 => 40,
            2 => 28,
            _ => 16,
        };
        bytes.resize(bytes.len() + position_width, 0);
        bytes.push(1);
        bytes.extend(0x27aa_u16.to_le_bytes());
        bytes.extend(51_u16.to_le_bytes());
        bytes.extend(4_u32.to_le_bytes()); // Composite rotation.
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend([0; 5 * 4]);
        for kind in [0, config.rotation_scalar_kind, 3] {
            bytes.extend(kind.to_le_bytes());
            bytes.extend(1_u32.to_le_bytes());
            bytes.resize(bytes.len() + if kind == 0 { 16 } else { 8 }, 0);
        }
        bytes.push(0); // Scale.
        bytes.extend([0; 6 * 4]);
    }
    bytes.extend([0; 2]);
    bytes.push(1);
    if valid_backface {
        header(&mut bytes, 0x32390645, 5);
        bytes.extend(3_u32.to_le_bytes());
    } else if obstacle.is_some() {
        reference(&mut bytes, 6); // PRS in the authored backface slot.
    } else {
        header(&mut bytes, 0x1f4b04fc, 5);
        bytes.push(1);
    }
    bytes.extend([0; 2]); // Slots 6 and 7.
    bytes.push(u8::from(road.is_some()));
    if let Some(surface) = road {
        header(&mut bytes, 0x1a790496, 7);
        bytes.extend([0; 4 + 1 + 6 * 4 + 5 + 4 + 1]);
        xml_field(&mut bytes, 45, 1);
        xml_node(&mut bytes, "road", &[("surface", surface)], 0);
    }
    bytes.extend([0; 3 + 1]); // Remaining slots and additional property.
    bytes.extend(0_u32.to_le_bytes()); // Sort bias.
    bytes.extend(0x27aa_u16.to_le_bytes());
    bytes.extend(42_u16.to_le_bytes());
    bytes.extend(3_u16.to_le_bytes());
    let positions = obstacle.is_none_or(|config| config.positions);
    bytes.push(u8::from(positions));
    if positions {
        for word in [first_word, 0, 0, 0x3f800000, 0, 0, 0, 0x3f800000, 0] {
            bytes.extend(word.to_le_bytes());
        }
    }
    bytes.extend([0; 2]); // Normals and colors.
    let uv_sets = if road.is_some() { 2_u16 } else { 0 };
    bytes.extend(uv_sets.to_le_bytes());
    if uv_sets != 0 {
        let uvs: [[f32; 2]; 6] = [[0., 0.], [1., 0.], [0., 1.], [0., 0.], [1., 1.], [0., 1.]];
        for uv in uvs.into_iter().flatten() {
            bytes.extend(uv.to_le_bytes());
        }
    }
    bytes.push(0); // Vertex property.
    bytes.extend((indices.len() as u16).to_le_bytes());
    for index in indices {
        bytes.extend(index.to_le_bytes());
    }
    reference(&mut bytes, 4);
    pose(&mut bytes);
    bytes.extend([0; 11]);
    xml_field(&mut bytes, 43, if obstacle.is_some() { 6 } else { 3 });
    xml_node(&mut bytes, "inv", &[], 0);
    xml_node(
        &mut bytes,
        "scale",
        &[("value", "10"), ("value\0alias", "150")],
        0,
    );
    if obstacle.is_some() {
        xml_node(&mut bytes, "ob\0metadata", &[], 0);
        xml_node(&mut bytes, "press100", &[], 0);
        xml_node(&mut bytes, "press", &[], 0);
    }
    xml_node(
        &mut bytes,
        "sound",
        &[
            ("filename", "sample.wav"),
            ("panning", "false"),
            ("timeLine2", "30"),
            ("timeLine1", "10"),
        ],
        0,
    );
    bytes.extend((1_u32 + 2 * u32::from(route)).to_le_bytes());
    named(&mut bytes, 0x2e6105e0, 3, "event placement");
    xml_field(&mut bytes, 44, 1);
    let mut properties = vec![(
        "type",
        if obstacle.is_some() {
            "obstacle"
        } else {
            "event"
        },
    )];
    if let Some(factor) = obstacle.and_then(|config| config.vel_factor) {
        properties.push(("velFactor", factor));
    }
    xml_node(&mut bytes, "object", &properties, 0);
    bytes.extend([0; 15 * 4]);
    reference(&mut bytes, 2);
    bytes.extend(29_u32.to_le_bytes());
    if route {
        named(&mut bytes, 0x1953044c, 8, "track");
        xml_field(&mut bytes, 46, 1);
        xml_node(&mut bytes, "course", &[], 1);
        xml_node(
            &mut bytes,
            "road",
            &[("name", "loop"), ("final", "start")],
            0,
        );
        named(&mut bytes, 0x07de0249, 9, "loop");
        bytes.extend([0, 1]); // No property, cyclic road.
        bytes.extend(1_u32.to_le_bytes());
        string(&mut bytes, "start");
        bytes.extend(4_u32.to_le_bytes());
        for word in [-0_f32, 0., 0., 1., 0., 0., 0., 1., 0., 1., 1., 0.] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(2_u32.to_le_bytes());
        for index in [0_u16, 1, 2, 1, 2, 3] {
            bytes.extend(index.to_le_bytes());
        }
        string(&mut bytes, "BSroad");
        bytes.extend(1_u32.to_le_bytes());
        for index in [0_u16, 1, 2] {
            bytes.extend(index.to_le_bytes());
        }
        bytes.extend(2_u32.to_le_bytes());
        for word in [
            -0_f32, 0., 0., 1., 0., 0., 0., 0., 1., 1., 0., 0., 1., 0., 0., 0., 0., 1.,
        ] {
            bytes.extend(word.to_le_bytes());
        }
    }
    crate::object_parser::parse_track(&bytes).unwrap()
}

#[test]
fn native_summary_keeps_container_borrowed_and_matches_legacy_projection() {
    use crate::track_summary::{run as summary, wire_json};
    let wire_value = |graph: &AssetGraph, operation, object_id, reverse, recorded| {
        serde_json::from_str::<Value>(
            &wire_json(graph, operation, object_id, reverse, recorded).unwrap(),
        )
        .unwrap()
    };
    let graph = parsed_geometry_and_route_course(
        false,
        &[0, 1, 2],
        (-0.0_f32).to_bits(),
        true,
        None,
        Some("BSroad"),
        true,
    );
    let mut results = Vec::new();
    for op in ["route", "collision", "summary", "runtimeSummary"] {
        for (reverse, recorded) in [(false, false), (true, true)] {
            let result = summary(&graph, op, None, reverse, recorded).unwrap();
            assert_eq!(
                serde_json::to_vec(&result).unwrap(),
                serde_json::to_vec(&summary(&graph, op, Some(1), reverse, recorded).unwrap())
                    .unwrap()
            );
            results.push((op, reverse, recorded, result));
        }
    }
    assert!(!graph.objects.track_container_projection_cached(1));
    assert!(!graph.objects.track_placement_projection_cached(3));
    let (op, reverse, recorded, whole_course_collision) =
        results.iter().find(|(op, ..)| *op == "collision").unwrap();
    let standalone = summary(&graph, op, Some(2), *reverse, *recorded).unwrap();
    assert_eq!(standalone, *whole_course_collision);
    for id in [2, 4] {
        assert!(
            !graph.objects.track_node_projection_cached(id),
            "native track node {id} used a compatibility projection"
        );
    }
    let mut legacy = graph.clone();
    legacy.object_mut(1).unwrap();
    let mut mixed = graph.clone();
    mixed.object_mut(3).unwrap();
    for (op, reverse, recorded, result) in results {
        let expected = serde_json::to_vec(&result).unwrap();
        for graph in [&legacy, &mixed] {
            let projected = summary(graph, op, None, reverse, recorded).unwrap();
            assert_eq!(serde_json::to_vec(&projected).unwrap(), expected);
        }
        if matches!(op, "summary" | "runtimeSummary") {
            let expected: Value = serde_json::from_slice(&expected).unwrap();
            let expected = serde_json::to_vec(&expected).unwrap();
            for graph in [&graph, &legacy, &mixed] {
                for id in [None, Some(1)] {
                    let direct = wire_value(graph, op, id, reverse, recorded);
                    assert_eq!(serde_json::to_vec(&direct).unwrap(), expected);
                }
            }
            assert_eq!(result["containerName"], "course");
            assert_eq!(result["route"]["sections"][0]["surface"], "BSroad");
        }
    }

    legacy.object_mut(1).unwrap()["name"] = json!({
        "text":[-0.0,"legacy"],
        "slots":[null,{"$fieldValue":65535}],
        "rigidGeometry":{},
        "ignored":true
    });
    let projected = summary(&legacy, "summary", None, false, false).unwrap();
    let direct = wire_value(&legacy, "summary", None, false, false);
    assert_eq!(
        direct["containerName"]["text"][0]
            .as_f64()
            .unwrap()
            .to_bits(),
        (-0.0_f64).to_bits(),
    );
    assert_eq!(
        serde_json::to_vec(&projected["containerName"]).unwrap(),
        serde_json::to_vec(
            &json!({"text":[-0.0,"legacy"],"slots":[null,true],"rigidGeometry":true})
        )
        .unwrap()
    );

    let mut broken = graph.clone();
    broken.fields.remove(&42);
    broken.objects.insert(3, json!({"$objectValue":65534}));
    assert_eq!(
        summary(&broken, "route", None, false, false).unwrap_err(),
        "Asset graph field reference is dangling"
    );
    assert_eq!(
        wire_json(&broken, "runtimeSummary", None, false, false).unwrap_err(),
        "Asset graph field reference is dangling"
    );
    broken.fields.insert(42, graph.fields[&42].clone());
    assert_eq!(
        summary(&broken, "route", None, false, false).unwrap_err(),
        "Asset graph object reference is dangling"
    );
}

#[test]
fn mixed_route_only_projects_edited_placements() {
    use crate::track_summary::run as summary;
    let fixture = || {
        parsed_geometry_and_route_course(
            false,
            &[0, 1, 2],
            (-0.0_f32).to_bits(),
            true,
            None,
            Some("BSroad"),
            true,
        )
    };
    let mut legacy = fixture();
    legacy.object_mut(1).unwrap();
    let mut mixed = fixture();
    let original = mixed
        .track_container(1)
        .unwrap()
        .objects
        .iter()
        .map(|occurrence| occurrence.id)
        .filter(|&id| id != 3)
        .collect::<Vec<_>>();
    mixed.object_mut(3).unwrap()["name"] = json!("edited decorative occurrence");
    for (reverse, recorded) in [(false, false), (true, true)] {
        let expected = summary(&legacy, "route", None, reverse, recorded).unwrap();
        let actual = summary(&mixed, "route", None, reverse, recorded).unwrap();
        assert_eq!(
            serde_json::to_vec(&actual).unwrap(),
            serde_json::to_vec(&expected).unwrap()
        );
    }
    assert!(!original.is_empty());
    for id in original {
        assert!(!mixed.objects.track_placement_projection_cached(id));
    }
}

#[test]
fn collision_borrows_binary_road_columns_with_projection_parity() {
    let compare = |strip, indices: &[u16], first_word| {
        let graph = parsed_geometry_course(strip, indices, first_word, true, None, Some("BSroad"));
        let node = graph.object(2).unwrap();
        let projected = expand(&graph, node, 0).unwrap();
        let direct = crate::track_summary::run(&graph, "collision", Some(2), false, false);
        let legacy = crate::track_summary::plain("collision", &projected, false, false);
        assert_eq!(
            direct
                .as_ref()
                .map(|value| serde_json::to_vec(value).unwrap()),
            legacy
                .as_ref()
                .map(|value| serde_json::to_vec(value).unwrap()),
        );
        direct
    };

    for (strip, indices) in [(false, &[0, 1, 2, 9][..]), (true, &[0, 1, 2, 2, 0][..])] {
        let summary = compare(strip, indices, (-0_f32).to_bits()).unwrap();
        assert_eq!(summary["stats"]["roadMeshCount"], 2);
        assert_eq!(summary["stats"]["reversedTriangleCount"], 2);
        assert_eq!(summary["stats"]["admittedTriangleCount"], 2);
        assert_eq!(summary["triangles"][0]["localIndices"], json!([0, 2, 1]));
        assert_eq!(
            summary["triangles"][0]["auxiliaryDirection"]["y"].as_f64(),
            Some(0.)
        );
    }
    let nonfinite = compare(false, &[0, 1, 2], f32::NAN.to_bits()).unwrap();
    assert_eq!(nonfinite["stats"]["admittedTriangleCount"], 0);
    assert_eq!(
        compare(false, &[0, 1, 9], 0).unwrap_err(),
        "triangle road index out of bounds"
    );
}

#[test]
fn collision_node_and_property_overrides_match_the_projected_scene() {
    let compare = |graph: &AssetGraph, id| {
        let projected = expand(graph, graph.object(id).unwrap(), 0).unwrap();
        let direct = crate::track_summary::run(graph, "collision", Some(id), false, false);
        let legacy = crate::track_summary::plain("collision", &projected, false, false);
        assert_eq!(
            direct
                .as_ref()
                .map(|value| serde_json::to_vec(value).unwrap()),
            legacy
                .as_ref()
                .map(|value| serde_json::to_vec(value).unwrap()),
        );
        direct
    };
    let mut graph = parsed_geometry_course(false, &[0, 1, 2], 0, true, None, Some("BSroad"));
    // Select a bare root and a child occurrence so both use parsed node data.
    assert_eq!(
        compare(&graph, 4).unwrap()["stats"]["admittedTriangleCount"],
        1
    );
    assert_eq!(
        compare(&graph, 2).unwrap()["stats"]["admittedTriangleCount"],
        2
    );

    graph.object_mut(5).unwrap()["cull"] = json!(2);
    let edited_cull = compare(&graph, 2).unwrap();
    assert_eq!(edited_cull["stats"]["reversedTriangleCount"], 0);
    assert_eq!(
        edited_cull["triangles"][0]["localIndices"],
        json!([0, 1, 2])
    );

    graph.fields.insert(
        45,
        crate::AssetField::from(json!({
            "name":"property", "text":"", "attributes":[],
            "children":[{"name":"road","text":"overlaid text","attributes":[],"children":[]}]
        })),
    );
    let edited_road = compare(&graph, 2).unwrap();
    assert_eq!(edited_road["stats"]["deferredTriangleCount"], 2);
    assert_eq!(edited_road["issues"][0]["reason"], "road text is not empty");

    graph.object_mut(4).unwrap()["position"] = json!([4, 3, 0]);
    assert_eq!(
        compare(&graph, 4).unwrap()["deferredTriangles"][0]["a"]["x"].as_f64(),
        Some(4.)
    );

    let invalid = parsed_geometry_course(false, &[0, 1, 2], 0, false, None, Some("BSroad"));
    assert_eq!(
        compare(&invalid, 4).unwrap_err(),
        "triangle slot 5 is not a BackFaceProperty"
    );

    let wrong_controller = parsed_geometry_course(
        false,
        &[0, 1, 2],
        0,
        false,
        Some(ObstacleFixture {
            vel_factor: None,
            position_kind: 1,
            rotation_scalar_kind: 3,
            positions: true,
        }),
        Some("BSroad"),
    );
    let rejected = crate::track_summary::run(&wrong_controller, "collision", Some(2), false, false);
    assert_eq!(
        rejected.unwrap_err(),
        "triangle slot 5 is not a BackFaceProperty"
    );
    assert!(!wrong_controller.objects.track_node_projection_cached(4));
    assert!(!wrong_controller.objects.track_record_projection_cached(6));
}

#[test]
fn runtime_roads_keep_binary_declarations_moving_vertices_and_legacy_errors() {
    let mut graph = parsed_geometry_course(
        false,
        &[0, 1, 2],
        (-0.0_f32).to_bits(),
        true,
        None,
        Some("BSroad"),
    );
    graph.fields.insert(
        45,
        crate::AssetField::xml(crate::BinaryXml {
            name: "property".into(),
            text: String::new(),
            attributes: vec![],
            children: vec![crate::BinaryXml {
                name: "road".into(),
                text: String::new(),
                children: vec![],
                attributes: [("surface", "BSroad"), ("movable", "true")]
                    .into_iter()
                    .map(|(name, value)| crate::reader::BinaryXmlAttribute {
                        name: name.into(),
                        value: value.into(),
                    })
                    .collect(),
            }],
        }),
    );
    let runtime = |graph: &AssetGraph| {
        crate::track_summary::runtime_collision_projection(
            graph,
            &graph.object(1).unwrap()["scene"],
        )
    };
    let native = runtime(&graph).unwrap();
    assert_eq!(native["summary"]["stats"]["deferredTriangleCount"], 2);
    assert_eq!(native["nodes"].as_array().unwrap().len(), 3);
    assert_eq!(native["nodes"][1]["parent"], 0);
    assert_eq!(native["nodes"][1]["object"], 4);
    assert_eq!(native["nodes"][2]["object"], 4);
    let declaration = &native["declarations"][0];
    assert_eq!(declaration["textureId"], 7);
    assert_eq!(declaration["propertyId"], 45);
    assert_eq!(declaration["textureEncoding"], "new");
    assert_eq!(declaration["propertyEncoding"], "new");
    assert_eq!(
        declaration["road"]["attributes"][1],
        json!({"name":"movable","value":"true"})
    );
    assert_eq!(native["movingVertices"][0]["mesh"], 1);
    assert_eq!(native["movingVertices"][1]["mesh"], 2);
    let vertices = native["movingVertices"][0]["vertices"].as_array().unwrap();
    assert_eq!(
        vertices
            .iter()
            .map(|row| row[0].as_u64().unwrap())
            .collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    assert_eq!(
        vertices[0][1][0].as_f64().unwrap().to_bits(),
        (-0.0_f64).to_bits()
    );

    let mut legacy = graph.clone();
    for id in [2, 4, 5, 7] {
        legacy.object_mut(id).unwrap();
    }
    let property = legacy.field(45).unwrap().clone();
    legacy.fields.insert(45, property.into());
    assert_eq!(
        serde_json::to_vec(&native).unwrap(),
        serde_json::to_vec(&runtime(&legacy).unwrap()).unwrap(),
    );

    legacy.object_mut(4).unwrap()["slotOccurrences"][7]["id"] = Value::Null;
    assert_eq!(
        runtime(&legacy).unwrap_err(),
        "Missing native road declaration identity"
    );
}

#[test]
fn road_admission_ledger_preserves_binary_ids_and_legacy_labels() {
    let compare = |graph: &AssetGraph| {
        let input =
            json!({"mode":"strict","provenance":{"logicalPath":"track_/collision/track.1s"}});
        let direct = run_graph(graph, "admissionLedger", &input).unwrap();
        let root = graph.object(1).unwrap();
        let mut projected = expand(graph, root, 0).unwrap();
        retain_occurrences(&mut projected, root);
        let mut legacy_input = input;
        legacy_input["root"] = projected;
        let legacy = run("admissionLedger", &legacy_input).unwrap();
        assert_eq!(
            serde_json::to_vec(&direct).unwrap(),
            serde_json::to_vec(&legacy).unwrap()
        );
        direct["records"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|record| record["occurrence"]["kind"] == "road-descriptor")
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut graph = parsed_geometry_course(false, &[0, 1, 2], 0, true, None, Some("BSroad"));
    let rows = compare(&graph);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["occurrence"]["objectId"], 7);
    assert_eq!(rows[0]["occurrence"]["encoding"], "new");
    assert_eq!(rows[0]["occurrence"]["detail"], "Typed27:45");

    graph.object_mut(7).unwrap()["propertyOccurrence"]["id"] = json!(
        "legacy
property"
    );
    let mesh = graph.object_mut(4).unwrap();
    mesh["slotOccurrences"][7]["id"] = json!({"legacy":true});
    mesh["slotOccurrences"][7]["encoding"] = json!([4, 5]);
    mesh["name"] = json!({"legacy":"mesh"});
    let rows = compare(&graph);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["occurrence"]["objectId"], json!({"legacy":true}));
    assert_eq!(rows[0]["occurrence"]["encoding"], json!([4, 5]));
    assert_eq!(rows[0]["occurrence"]["name"], json!({"legacy":"mesh"}));
    assert_eq!(
        rows[0]["occurrence"]["detail"],
        format!(
            "Typed27:{}",
            json!(
                "legacy
property"
            )
        )
    );
}

#[test]
fn native_obstacles_keep_prs_geometry_and_failure_precedence() {
    fn compare(graph: &AssetGraph) -> Result<Value> {
        let native = run_graph(graph, "admissionObstacle", &json!({"objectId":3}));
        let projected = expand(graph, graph.object(3).unwrap(), 0).unwrap();
        let legacy = run("admissionObstacle", &json!({"source":projected}));
        assert_eq!(
            native
                .as_ref()
                .map(|value| serde_json::to_vec(value).unwrap()),
            legacy
                .as_ref()
                .map(|value| serde_json::to_vec(value).unwrap()),
        );
        native
    }
    let config = ObstacleFixture {
        vel_factor: Some(" -0.125suffix"),
        position_kind: 1,
        rotation_scalar_kind: 3,
        positions: true,
    };
    for (strip, indices) in [
        (false, &[0_u16, 1, 2, 9][..]),
        (true, &[0_u16, 1, 2, 2, 0][..]),
    ] {
        let graph = parsed_geometry_course(strip, indices, 0, true, Some(config), None);
        let placement = graph.track_placement(3).unwrap();
        assert!(parsed_obstacle(&graph, placement, config.vel_factor)
            .unwrap()
            .is_ok());
        let plan = compare(&graph).unwrap();
        assert_eq!(plan["status"], "admit");
        assert_eq!(plan["hasPrs"], true);
        assert_eq!(plan["pressMode"], "directional");
        assert_eq!(plan["velFactor"], -0.125);
        assert_eq!(plan["markerProfile"], json!(["inv", "ob", "scale"]));
        assert_eq!(plan["collisionTriangleCount"], 2);
        assert_eq!(plan["bindings"][0]["node"], 1);
        assert_eq!(plan["bindings"][1]["node"], 2);
        assert_eq!(plan["bindings"][0]["indices"], json!([0, 2, 1]));

        let mut request =
            json!({"mode":"time-attack","provenance":{"logicalPath":"track_/obstacle/track.1s"}});
        let actual_ledger = run_graph(&graph, "admissionLedger", &request).unwrap();
        let actual_issues = run_graph(&graph, "admissionRuntimeIssues", &request).unwrap();
        assert_eq!(actual_issues, json!([]));
        let raw = graph.object(1).unwrap();
        request["root"] = expand(&graph, raw, 0).unwrap();
        retain_occurrences(&mut request["root"], raw);
        let old = run("admissionLedger", &request).unwrap();
        assert_eq!(
            serde_json::to_vec(&actual_ledger).unwrap(),
            serde_json::to_vec(&old).unwrap()
        );
        assert_eq!(
            actual_issues,
            run("admissionRuntimeIssues", &request).unwrap()
        );
    }
    for (config, indices, reason) in [
        (
            ObstacleFixture {
                position_kind: 2,
                ..config
            },
            [0, 1, 9],
            "triangle position Vec3 keyType 2",
        ),
        (
            ObstacleFixture {
                rotation_scalar_kind: 1,
                ..config
            },
            [0, 1, 2],
            "triangle rotation scalar keyType 1",
        ),
        (
            ObstacleFixture {
                positions: false,
                vel_factor: Some("wrong"),
                ..config
            },
            [0, 1, 2],
            "triangle obstacle geometry is missing positions",
        ),
        (config, [0, 1, 9], "triangle obstacle index out of bounds"),
        (
            ObstacleFixture {
                vel_factor: Some("wrong"),
                ..config
            },
            [0, 1, 2],
            "invalid velFactor=wrong",
        ),
    ] {
        let graph = parsed_geometry_course(false, &indices, 0, true, Some(config), None);
        assert_eq!(
            compare(&graph).unwrap(),
            json!({"status":"block","reason":reason})
        );
    }

    let mut graph = parsed_geometry_course(false, &[0, 1, 2], 0, true, Some(config), None);
    let mut wire = expand(&graph, graph.object(3).unwrap(), 0).unwrap();
    let children = &mut wire["object"]["children"];
    children[0]["slotOccurrences"][1]["value"]["kind"] = json!("wire");
    children[1]["slotOccurrences"][1]["value"]["position"]["records"][0]["$bytes"] = json!([0]);
    assert_eq!(
        run("admissionObstacle", &json!({"source":wire})).unwrap_err(),
        "offset out of bounds",
    );
    graph
        .fields
        .insert(50, json!({"type":1,"records":[{"$bytes":[0]}]}).into());
    assert!(
        parsed_obstacle(&graph, graph.track_placement(3).unwrap(), config.vel_factor).is_none()
    );
    assert_eq!(compare(&graph).unwrap_err(), "offset out of bounds");
}

#[test]
fn native_event_geometry_matches_legacy_triangles_and_failures() {
    fn compare(graph: &AssetGraph, expect_native: bool) -> Value {
        let output = run_graph(graph, "admissionEvent", &json!({"objectId":3})).unwrap();
        if expect_native {
            assert!(!graph.objects.track_placement_projection_cached(3));
            for id in [2, 4] {
                assert!(!graph.objects.track_node_projection_cached(id));
            }
        }
        let expanded = expand(graph, graph.object(3).unwrap(), 0).unwrap();
        let expected = run("admissionEvent", &json!({"source":expanded})).unwrap();
        assert_eq!(
            serde_json::to_vec(&output).unwrap(),
            serde_json::to_vec(&expected).unwrap()
        );
        output
    }
    for (strip, indices, source_count, skipped) in [
        (false, &[0_u16, 1, 2][..], 2, 0),
        (true, &[0_u16, 1, 2, 2, 0][..], 6, 4),
    ] {
        let graph = parsed_event_course(strip, indices, 0x80000000, true);
        let placement = graph.track_placement(3).unwrap();
        assert!(parsed_event(&graph, placement).is_some());
        let plan = compare(&graph, true);
        assert_eq!(plan["status"], "parsed");
        assert_eq!(plan["sourceTriangleCount"], source_count);
        assert_eq!(plan["skippedTriangleCount"], skipped);
        assert_eq!(plan["selectedTriangleCount"], 2);
        assert_eq!(plan["triangleBindings"][0]["indices"], json!([0, 2, 1]));
        assert_eq!(
            plan["triangleBindings"][0]["nodePreorderPath"],
            json!([0, 0])
        );
        assert_eq!(
            plan["triangleBindings"][1]["nodePreorderPath"],
            json!([0, 1])
        );
        assert_eq!(
            plan["triangleBindings"][0]["localVertexBits"][0][0],
            "80000000"
        );
        assert_eq!(plan["triangleBindings"][0]["inheritedInv"], true);
        assert_eq!(plan["scalePercent"], 150.0);
        assert_eq!(plan["sound"]["timeLine"], json!([30.0, 10.0]));

        let mut request =
            json!({"mode":"time-attack","provenance":{"logicalPath":"track_/event/track.1s"}});
        let actual = run_graph(&graph, "admissionLedger", &request).unwrap();
        let raw = graph.object(1).unwrap();
        request["root"] = expand(&graph, raw, 0).unwrap();
        retain_occurrences(&mut request["root"], raw);
        let old = run("admissionLedger", &request).unwrap();
        assert_eq!(
            serde_json::to_vec(&actual).unwrap(),
            serde_json::to_vec(&old).unwrap()
        );
    }
    for (indices, word, backface, reason) in [
        (
            &[0_u16, 1][..],
            0,
            true,
            "triangle event ReTriList index count malformed",
        ),
        (
            &[0_u16, 1, 9][..],
            0,
            true,
            "triangle event index out of range",
        ),
        (
            &[0_u16, 1, 2][..],
            0x7f800000,
            true,
            "triangle event geometry malformed vertex/index data",
        ),
        (
            &[0_u16, 1][..],
            0x7f800000,
            false,
            "triangle BackFace property malformed",
        ),
    ] {
        let graph = parsed_event_course(false, indices, word, backface);
        let event = compare(&graph, true);
        assert_eq!(event["status"], "block");
        assert_eq!(event["reason"], reason);
    }
    let degenerate = parsed_event_course(false, &[0, 1, 2], 0x3f800000, true);
    let plan = compare(&degenerate, true);
    assert_eq!(plan["degenerateTriangleCount"], 2);
    assert_eq!(plan["selectedTriangleCount"], 2);
    let mut dangling = degenerate.clone();
    dangling.fields.remove(&43);
    assert_eq!(
        run_graph(&dangling, "admissionEvent", &json!({"objectId":3})).unwrap_err(),
        "Asset graph field reference is dangling",
    );

    let mut edited = parsed_event_course(false, &[0, 1, 2], 0, true);
    edited.object_mut(5).unwrap()["cull"] = json!("wrong");
    assert!(parsed_event(&edited, edited.track_placement(3).unwrap()).is_none());
    assert_eq!(
        compare(&edited, false)["reason"],
        "triangle BackFace property malformed"
    );
}

fn parsed_admission_course(surfaces: Option<&[&str]>) -> AssetGraph {
    parsed_admission_course_with_map_item(surfaces, "banana", true)
}

fn parsed_admission_course_with_map_item(
    surfaces: Option<&[&str]>,
    kind: &str,
    only_item: bool,
) -> AssetGraph {
    fn string(bytes: &mut Vec<u8>, value: &str) {
        bytes.extend((value.encode_utf16().count() as u32).to_le_bytes());
        for unit in value.encode_utf16() {
            bytes.extend(unit.to_le_bytes());
        }
    }
    fn object(bytes: &mut Vec<u8>, stamp: u32, id: u16, name: &str) {
        bytes.extend(0x47aa_u16.to_le_bytes());
        bytes.extend(stamp.to_le_bytes());
        bytes.extend(id.to_le_bytes());
        string(bytes, name);
    }
    fn reference(bytes: &mut Vec<u8>, id: u16) {
        bytes.extend(0x47bb_u16.to_le_bytes());
        bytes.extend(id.to_le_bytes());
    }
    fn property(bytes: &mut Vec<u8>, id: u16, child: &str, attrs: &[(&str, &str)]) {
        bytes.push(1);
        bytes.extend(0x27aa_u16.to_le_bytes());
        bytes.extend(id.to_le_bytes());
        string(bytes, "property");
        string(bytes, "");
        bytes.extend(0_u32.to_le_bytes()); // Root attributes.
        bytes.extend(1_u32.to_le_bytes()); // Root children.
        string(bytes, child);
        string(bytes, "");
        bytes.extend((attrs.len() as u32).to_le_bytes());
        for &(name, value) in attrs {
            string(bytes, name);
            string(bytes, value);
        }
        bytes.extend(0_u32.to_le_bytes());
    }
    let mut bytes = Vec::new();
    object(&mut bytes, 0x28f90598, 1, "course");
    object(&mut bytes, 0x0e07033c, 2, "scene");
    bytes.extend(0_u32.to_le_bytes()); // Children.
    bytes.extend([0; 15 * 4 + 6 * 4 + 1 + 4 + 6 * 4 + 4 + 1 + 11 + 1]);
    bytes.extend(
        (4_u32 + if kind == "audio" { 7 } else { 0 } + if surfaces.is_some() { 4 } else { 0 })
            .to_le_bytes(),
    );
    object(&mut bytes, 0x2e6105e0, 3, "");
    property(
        &mut bytes,
        40,
        "object\0suffix",
        &[
            ("type\0suffix", "event\0metadata"),
            ("type", "obstacle"),
            ("onlyItemGame", "TrUe\0suffix"),
        ],
    );
    bytes.extend([0; 15 * 4]); // Placement transform.
    reference(&mut bytes, 2);
    bytes.extend(71_u32.to_le_bytes());
    object(&mut bytes, 0x14b603d1, 4, "cube");
    bytes.push(0);
    bytes.extend([0; 15 * 4]);
    bytes.extend(21_u32.to_le_bytes());
    reference(&mut bytes, 3);
    object(&mut bytes, 0x2e6105e0, 5, "");
    bytes.push(0);
    bytes.extend([0; 15 * 4]);
    reference(&mut bytes, 4);
    bytes.extend(81_u32.to_le_bytes());
    if let Some(surfaces) = surfaces {
        object(&mut bytes, 0x07de0249, 6, "admission road");
        bytes.extend([0; 2]); // Property and cyclic flags.
        bytes.extend((surfaces.len() as u32).to_le_bytes());
        for surface in surfaces {
            string(&mut bytes, "segment");
            bytes.extend([0; 2 * 4]); // Positions and gates.
            string(&mut bytes, surface);
            bytes.extend([0; 2 * 4]); // Surface indices and frames.
        }
        reference(&mut bytes, 6);
        object(&mut bytes, 0x0aa802cf, 7, "sound_sample");
        property(&mut bytes, 41, "sound", &[("filename", "sample.wav")]);
        bytes.extend([0; 15 * 4]);
        object(&mut bytes, 0x2e6105e0, 8, "movable_sample");
        let map_kind = format!("{kind}\0suffix");
        property(
            &mut bytes,
            42,
            "object",
            &[
                ("type", &map_kind),
                (
                    "onlyItemGame",
                    if only_item { "TrUe\0suffix" } else { "false" },
                ),
            ],
        );
        bytes.extend([0; 15 * 4]);
        reference(&mut bytes, 2);
        bytes.extend(82_u32.to_le_bytes());
    }
    if kind == "audio" {
        object(&mut bytes, 0x2e6105e0, 9, "door");
        property(
            &mut bytes,
            43,
            "sound",
            &[
                ("filename", "impact"),
                ("timeLine1", "5433.3"),
                ("timeLine2", "5995"),
                ("spacing", "4566.7"),
                ("maxVolume", ".7"),
                ("panning", "true"),
            ],
        );
        bytes.extend([0; 15 * 4]);
        reference(&mut bytes, 2);
        bytes.extend(83_u32.to_le_bytes());
        reference(&mut bytes, 9);
        for (id, filename, spacing, mark) in [
            (11, "second", "1.4", "5433.3"),
            (13, "impact", "1e40", "5433.3"),
            (14, "impact", "1.4", "1e40"),
            (12, "third", "4566.7", "5433.3"),
        ] {
            object(&mut bytes, 0x0aa802cf, id, "sound_sample");
            property(
                &mut bytes,
                40 + id,
                "sound",
                &[
                    ("filename", filename),
                    ("spacing", spacing),
                    ("timeLine1", mark),
                ],
            );
            bytes.extend([0; 15 * 4]);
        }
        object(&mut bytes, 0x1953044c, 10, "track");
        property(
            &mut bytes,
            44,
            "LightningEffect",
            &[("rainVolume", "0.5"), ("uvRect", "0 0 64 64")],
        );
    }
    crate::object_parser::parse_track(&bytes).unwrap()
}

#[test]
fn movable_property_queries_match_expanded_sources_and_validate_nested_references() {
    let operations = ["admissionMovableType", "admissionItemOnly"];
    let compare = |graph: &AssetGraph, object_id: u16, expected: [Value; 2]| {
        let projected = expand(graph, graph.object(object_id).unwrap(), 0).unwrap();
        let request = json!({"objectId":object_id});
        for (operation, expected) in operations.into_iter().zip(expected) {
            assert_eq!(
                run(operation, &json!({"source":projected})),
                Ok(expected.clone())
            );
            assert_eq!(run_graph(graph, operation, &request), Ok(expected));
        }
    };
    let graph = parsed_admission_course(Some(&[]));
    for (id, kind, only_item) in [
        (3, "event", true),
        (5, "<missing>", false),
        (8, "banana", true),
    ] {
        let placement = graph.track_placement(id).unwrap();
        assert!(ParsedProperty::read(&graph, placement).is_some());
        compare(&graph, id, [json!(kind), json!(only_item)]);
    }
    let mut selected_root = graph.clone();
    selected_root.root["root"] = json!({"$objectValue":3});
    for (operation, expected) in operations.into_iter().zip([json!("event"), json!(true)]) {
        assert_eq!(
            run_graph(&selected_root, operation, &Value::Null),
            Ok(expected)
        );
    }

    let mut legacy = graph.clone();
    legacy.object_mut(3).unwrap()["property"] = json!({
        "children":[{"name":"object","attributes":[
            {"name":"type","value":""},{"name":"onlyItemGame","value":" false "}
        ]}]
    });
    assert!(legacy.track_placement(3).is_none());
    compare(&legacy, 3, [json!("<empty>"), json!(false)]);

    let mut invalid = graph;
    invalid.object_mut(2).unwrap()["unusedChild"] = json!({"$objectValue":404});
    for operation in operations {
        let expected = expand(&invalid, invalid.object(3).unwrap(), 0).unwrap_err();
        assert_eq!(
            run_graph(&invalid, operation, &json!({"objectId":3})),
            Err(expected)
        );
    }
}

#[test]
fn single_native_placement_keeps_admission_and_caller_occurrence_identity() {
    let graph = parsed_admission_course(Some(&["rail"]));
    for object_id in [3, 4, 5, 6, 7, 8] {
        let projected = expand(&graph, graph.object(object_id).unwrap(), 0).unwrap();
        for (mode, sound, map_item) in [
            ("time-attack", true, true),
            ("speed-team", true, false),
            ("training", false, true),
            ("strict", true, true),
        ] {
            for occurrence in [
                Value::Null,
                json!({"value":{"ignored":true}}),
                json!({"encoding":[2,-0.0],"id":{"caller":[false,3]}}),
                json!({"encoding":"reference","id":65432}),
            ] {
                let request = json!({
                    "mode":mode, "index":7, "objectId":object_id, "occurrence":occurrence,
                    "provenance":{"logicalPath":"track_/retained.1s","extension":-0.0},
                    "courseSound":sound, "mapItem":map_item,
                });
                let actual = run_graph(&graph, "admissionObject", &request).unwrap();
                let mut legacy = request;
                legacy["occurrence"]["value"] = projected.clone();
                let expected = run("admissionObject", &legacy).unwrap();
                assert_eq!(
                    serde_json::to_vec(&actual).unwrap(),
                    serde_json::to_vec(&expected).unwrap()
                );
            }
        }
    }
    let mut invalid = graph;
    invalid.object_mut(2).unwrap()["unusedChild"] = json!({"$objectValue":404});
    assert_eq!(
        run_graph(&invalid, "admissionObject", &json!({"objectId":3})).unwrap_err(),
        "Asset graph object reference is dangling"
    );
}

#[test]
fn parsed_road_surfaces_keep_ledger_order_and_occurrence_identity() {
    let surfaces = ["", "rail, norain", "warpnext", "event:turnLeft", "flash"];
    let graph = parsed_admission_course(Some(&surfaces));
    let raw = graph.object(1).unwrap();
    let objects = native_admission_objects(&graph, graph.track_container(1).unwrap()).unwrap();
    assert!(matches!(objects[0], LedgerObject::Parsed { .. }));
    assert!(matches!(
        objects[1],
        LedgerObject::Parsed { road: None, .. }
    ));
    assert!(matches!(
        objects[3],
        LedgerObject::Parsed { road: None, .. }
    ));
    assert!(matches!(
        objects[4],
        LedgerObject::Parsed { road: Some(_), .. }
    ));
    assert!(matches!(
        objects[5],
        LedgerObject::Parsed { road: Some(_), .. }
    ));
    assert!(matches!(
        objects[6],
        LedgerObject::Parsed { road: None, .. }
    ));
    assert!(matches!(
        objects[7],
        LedgerObject::Parsed { road: None, .. }
    ));
    let provenance = json!({"logicalPath":"track_/candidate/track.1s","extension":[1,2]});
    let options = json!({
        "trainingCourse":{"track":"candidate","type":1},
        "warp":{"inType":"fairy"},
        "courseSound":true,
        "weather":{"rainEnabled":true,"rainOnStart":false,"snowEnabled":true}
    });
    for mode in ["strict", "speed-individual", "time-attack", "training"] {
        let mut input =
            json!({"provenance":provenance,"options":options,"mode":mode,"mapItems":[7]});
        let actual = run_graph(&graph, "admissionLedger", &input).unwrap();
        let mut projected = expand(&graph, raw, 0).unwrap();
        retain_occurrences(&mut projected, raw);
        input["root"] = projected;
        let expected = run("admissionLedger", &input).unwrap();
        assert_eq!(
            serde_json::to_vec(&actual).unwrap(),
            serde_json::to_vec(&expected).unwrap(),
            "{mode}",
        );
        let rows = actual["records"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["occurrence"]["className"] == "ToRoad")
            .collect::<Vec<_>>();
        if mode == "speed-individual" {
            assert!(actual["records"].as_array().unwrap().iter().any(|row| {
                row["occurrence"]["objectId"] == 7 && row["reason"] == "track-dummy-sound-admitted"
            }));
        }
        let count_per_occurrence = 1 + surfaces.len();
        assert_eq!(rows.len(), 2 * count_per_occurrence);
        for (offset, encoding) in ["new", "reference"].into_iter().enumerate() {
            let road = &rows[offset * count_per_occurrence..][..count_per_occurrence];
            assert_eq!(road[0]["reason"], "course-road");
            assert_eq!(road[0]["occurrence"]["objectId"], 6);
            assert_eq!(road[0]["occurrence"]["encoding"], encoding);
            assert_eq!(road[0]["occurrence"]["index"], 4 + offset);
            for (index, surface) in surfaces.iter().enumerate() {
                assert_eq!(
                    road[1 + index]["occurrence"]["detail"],
                    format!("{index}:{surface}")
                );
            }
        }
    }
    let mut projected_course = graph.clone();
    projected_course.object_mut(1).unwrap()["trackObjectOccurrences"] = json!([]);
    assert_eq!(
        run_graph(&projected_course, "admissionLedger", &json!({})).unwrap_err(),
        "TrackContainer is missing complete Object47 occurrence provenance",
    );
}

#[test]
fn typed_admission_uses_course_occurrences_without_projecting_the_root() {
    let native = parsed_admission_course(Some(&["rail", "warpnext"]));
    let ledger = run_graph(&native, "admissionLedger", &json!({})).unwrap();
    let request = json!({"selection":"movable","ledger":ledger});
    let selected = run_graph(&native, "admissionSelection", &request).unwrap();
    assert!(!native.objects.track_container_projection_cached(1));
    assert_eq!(
        run_graph(&native, "admissionLedger", &json!({"objectId":1})).unwrap(),
        ledger
    );
    assert!(!native.objects.track_container_projection_cached(1));

    let mut projected = native.clone();
    projected.object_mut(1).unwrap();
    assert_eq!(
        serde_json::to_vec(&run_graph(&projected, "admissionLedger", &json!({})).unwrap()).unwrap(),
        serde_json::to_vec(&ledger).unwrap()
    );
    assert_eq!(
        run_graph(&projected, "admissionSelection", &request).unwrap(),
        selected
    );

    let compare = |graph: &AssetGraph| {
        let course = graph.track_container(1).unwrap();
        let expected = validate_expansion(graph, graph.object(1).unwrap());
        assert_eq!(validate_course_expansion(graph, course), expected);
    };
    let mut invalid = native.clone();
    invalid.object_mut(2).unwrap()["extra"] = json!({"$objectValue":400});
    invalid.fields.remove(&40);
    compare(&invalid);
    assert_eq!(
        run_graph(&invalid, "admissionLedger", &json!({"mode":"training"})).unwrap_err(),
        "Asset graph object reference is dangling"
    );

    let mut cyclic = native;
    cyclic.object_mut(2).unwrap()["extra"] = json!({"$objectValue":1});
    compare(&cyclic);
    assert_eq!(
        run_graph(&cyclic, "admissionLedger", &json!({})).unwrap_err(),
        "Native admission nesting exceeds limit"
    );
}

#[test]
fn edited_course_still_borrows_original_placements_for_admission() {
    let fixture = || parsed_admission_course(Some(&["rail", "warpnext"]));
    let mut mixed = fixture();
    mixed.object_mut(1).unwrap()["name"] = json!("edited container");
    mixed.object_mut(4).unwrap()["name"] = json!("edited cube");
    let mut legacy = fixture();
    for id in legacy.object_ids() {
        legacy.object_mut(id).unwrap();
    }
    legacy.object_mut(1).unwrap()["name"] = json!("edited container");
    legacy.object_mut(4).unwrap()["name"] = json!("edited cube");
    let ledger = run_graph(&legacy, "admissionLedger", &json!({})).unwrap();
    for (operation, request) in [
        ("admissionLedger", json!({})),
        (
            "admissionRuntimeIssues",
            json!({"selectedIndices":[0,1,3,7]}),
        ),
        (
            "admissionSelection",
            json!({"selection":"movable","ledger":ledger}),
        ),
    ] {
        assert_eq!(
            run_graph(&mixed, operation, &request).map(|row| serde_json::to_vec(&row).unwrap()),
            run_graph(&legacy, operation, &request).map(|row| serde_json::to_vec(&row).unwrap()),
            "{operation}"
        );
    }
    for id in [3, 5, 6, 7, 8] {
        assert!(
            !mixed.objects.track_placement_projection_cached(id),
            "placement {id}"
        );
    }
}

#[test]
fn typed_track_records_keep_texture_and_controller_error_order() {
    let graph = || {
        parsed_geometry_course(
            false,
            &[0, 1, 2],
            0,
            true,
            Some(ObstacleFixture {
                vel_factor: None,
                position_kind: 1,
                rotation_scalar_kind: 3,
                positions: true,
            }),
            Some("BSroad"),
        )
    };
    let compare = |graph: &AssetGraph, expected: Result<()>| {
        let course = graph.track_container(1).unwrap();
        let native = validate_course_expansion(graph, course);
        assert_eq!(native, expected);
        assert_eq!(native, validate_expansion(graph, graph.object(1).unwrap()));
    };

    let valid = graph();
    validate_course_expansion(&valid, valid.track_container(1).unwrap()).unwrap();
    for id in [5, 6, 7] {
        assert!(!valid.objects.track_record_projection_cached(id));
    }

    let mut texture_first = graph();
    texture_first
        .fields
        .insert(45, json!({"$objectValue":404}).into());
    texture_first.fields.remove(&42);
    compare(
        &texture_first,
        Err("Asset graph object reference is dangling".into()),
    );

    let mut controller_first = texture_first;
    controller_first.fields.remove(&50);
    compare(
        &controller_first,
        Err("Asset graph field reference is dangling".into()),
    );
}

#[test]
fn typed_scene_admission_keeps_shared_depth_and_reference_error_order() {
    let graph = || parsed_event_course(false, &[0, 1, 2], 0x80000000, true);
    let compare = |graph: &AssetGraph, expected: Result<()>| {
        let course = graph.track_container(1).unwrap();
        let native = validate_course_expansion(graph, course);
        assert_eq!(native, expected);
        assert_eq!(native, validate_expansion(graph, graph.object(1).unwrap()));
    };
    let valid = graph();
    validate_course_expansion(&valid, valid.track_container(1).unwrap()).unwrap();
    for id in [2, 4] {
        assert!(!valid.objects.track_node_projection_cached(id));
    }

    // The scene is both the course root and the nested object of a placement.
    // The XML fits the first occurrence, but a deeper occurrence gets less
    // room than the one that originally filled the height cache.
    let xml = |children| crate::BinaryXml {
        name: "property".into(),
        text: String::new(),
        attributes: Vec::new(),
        children,
    };
    for (nesting, accepted) in [(124, true), (125, false)] {
        let mut graph = graph();
        let property = (0..nesting).fold(xml(Vec::new()), |child, _| xml(vec![child]));
        graph.fields.insert(43, crate::AssetField::xml(property));
        let native = validate_course_expansion(&graph, graph.track_container(1).unwrap());
        assert!(!graph.objects.track_node_projection_cached(2));
        assert_eq!(native.is_ok(), accepted, "{nesting}");
        assert_eq!(native, validate_expansion(&graph, graph.object(1).unwrap()));
    }

    let mut property_first = graph();
    property_first.fields.remove(&43);
    property_first
        .objects
        .insert(4, json!({"$objectValue":404}));
    compare(
        &property_first,
        Err("Asset graph field reference is dangling".into()),
    );

    let mut slot_before_vertices = graph();
    slot_before_vertices
        .objects
        .insert(5, json!({"$objectValue":404}));
    slot_before_vertices.fields.remove(&42);
    compare(
        &slot_before_vertices,
        Err("Asset graph object reference is dangling".into()),
    );

    let mut cycle = graph();
    cycle.objects.insert(4, json!({"$objectValue":2}));
    compare(&cycle, Err("Native admission nesting exceeds limit".into()));
}

#[test]
fn typed_placement_validation_keeps_reference_order_and_xml_depth() {
    let native = parsed_admission_course(Some(&["rail"]));
    for (id, operation) in [
        (3, "admissionMovableType"),
        (3, "admissionItemOnly"),
        (4, "admissionObject"),
        (6, "admissionObject"),
    ] {
        assert!(run_graph(&native, operation, &json!({"objectId":id})).is_ok());
        assert!(!native.objects.track_placement_projection_cached(id));
    }
    let _ = run_graph(&native, "admissionLedger", &json!({})).unwrap();
    for id in [4, 5, 6, 7, 8] {
        assert!(!native.objects.track_placement_projection_cached(id));
    }

    let xml = |children| crate::BinaryXml {
        name: "property".into(),
        text: String::new(),
        attributes: Vec::new(),
        children,
    };
    for (nesting, standalone_ok, course_ok) in
        [(125, true, true), (126, true, false), (127, false, false)]
    {
        let mut graph = parsed_admission_course(None);
        let property = (0..nesting).fold(xml(Vec::new()), |child, _| xml(vec![child]));
        graph.fields.insert(40, crate::AssetField::xml(property));
        let native = validate_placement_expansion(&graph, 3);
        let course = validate_course_expansion(&graph, graph.track_container(1).unwrap());
        assert_eq!(native.is_ok(), standalone_ok);
        assert_eq!(course.is_ok(), course_ok);
        assert!(!graph.objects.track_placement_projection_cached(3));
        assert_eq!(native, validate_expansion(&graph, graph.object(3).unwrap()));
        assert_eq!(course, validate_expansion(&graph, graph.object(1).unwrap()));
    }

    let mut cycle = parsed_admission_course(None);
    cycle.object_mut(2).unwrap()["extra"] = json!({"$objectValue":3});
    let native = validate_placement_expansion(&cycle, 3);
    assert_eq!(
        native.as_ref().err().map(String::as_str),
        Some("Native admission nesting exceeds limit")
    );
    assert_eq!(native, validate_expansion(&cycle, cycle.object(3).unwrap()));
}

#[test]
fn native_runtime_issues_validate_only_selected_occurrences_in_source_order() {
    let native = parsed_admission_course(Some(&["rail", "warpnext"]));
    let mut projected = parsed_admission_course(Some(&["rail", "warpnext"]));
    for id in projected.object_ids() {
        projected.object_mut(id).unwrap();
    }
    let selected = [
        Value::Null,
        json!([]),
        json!([7, 0, 3, 1]),
        json!([7, 7]),
        json!([8]),
        json!([0.5]),
        json!({"invalid":true}),
    ];
    for mode in ["strict", "time-attack", "training", "school-speed"] {
        for legacy in [false, true] {
            for indices in &selected {
                let request = json!({"mode":mode,"legacy":legacy,"selectedIndices":indices});
                assert_eq!(
                    run_graph(&native, "admissionRuntimeIssues", &request),
                    run_graph(&projected, "admissionRuntimeIssues", &request),
                    "{request}"
                );
            }
            let request = json!({"objectId":1,"mode":mode,"legacy":legacy});
            assert_eq!(
                run_graph(&native, "admissionRuntimeIssues", &request),
                run_graph(&projected, "admissionRuntimeIssues", &request)
            );
        }
    }
    assert!(!native.objects.track_container_projection_cached(1));

    let mut invalid = native;
    invalid.object_mut(2).unwrap()["extra"] = json!({"$objectValue":404});
    invalid.fields.remove(&40);
    assert_eq!(
        run_graph(
            &invalid,
            "admissionRuntimeIssues",
            &json!({"selectedIndices":[1]})
        ),
        Ok(json!(["ToItemCube cube has no runtime consumer"]))
    );
    assert_eq!(
        run_graph(
            &invalid,
            "admissionRuntimeIssues",
            &json!({"selectedIndices":[0]})
        )
        .unwrap_err(),
        "Asset graph object reference is dangling"
    );
    assert_eq!(
        run_graph(
            &invalid,
            "admissionRuntimeIssues",
            &json!({"selectedIndices":[0,0]})
        )
        .unwrap_err(),
        "Native track runtime selection contains a duplicate index"
    );
    assert!(!invalid.objects.track_container_projection_cached(1));
}

#[test]
fn parsed_admission_keeps_source_indices_properties_and_errors() {
    let graph = parsed_admission_course(None);
    assert_eq!(
        parsed_selections(&graph, graph.track_container(1).unwrap())
            .unwrap()
            .unwrap(),
        [
            TrackObject::MovableNode,
            TrackObject::Other,
            TrackObject::MovableNode,
            TrackObject::Movable
        ],
    );
    let mut projected = graph.clone();
    for id in projected.object_ids() {
        projected.object_mut(id).unwrap();
    }
    for selection in ["movable", "mapMotion", "dummyRoots", "unknown"] {
        let request = input(
            selection,
            [3, 2, 0]
                .into_iter()
                .map(|index| {
                    record(
                        json!(index),
                        "admit",
                        "movable-dummy-visual-admitted",
                        "",
                        "placement",
                    )
                })
                .collect(),
        );
        same(&graph, &request);
        assert_eq!(
            run_graph(&graph, "admissionSelection", &request),
            run_graph(&projected, "admissionSelection", &request),
        );
    }
    let issue = |graph, request: &Value| run_graph(graph, "admissionRuntimeIssues", request);
    for mode in ["strict", "speed-individual", "time-attack", "training"] {
        for selected in [
            json!([3, 0, 2]),
            json!([1]),
            json!([0, 0]),
            json!([5]),
            Value::Null,
        ] {
            for legacy in [false, true] {
                let request = json!({"selectedIndices":selected,"mode":mode,"legacy":legacy});
                assert_eq!(issue(&graph, &request), issue(&projected, &request));
            }
        }
    }
    assert_eq!(
        issue(&graph, &json!({"selectedIndices":[3,0]})).unwrap(),
        json!([
            "ToMovableObject #71 object type=event has no runtime support",
            "ToMovableObject #81 object type=<missing> has no runtime consumer",
        ]),
    );
    let mut broken = graph.clone();
    broken.fields.remove(&40);
    assert_eq!(
        issue(&broken, &json!({"selectedIndices":[0]})).unwrap_err(),
        "Asset graph field reference is dangling",
    );
    assert_eq!(
        issue(&broken, &json!({"selectedIndices":[0,0]})).unwrap_err(),
        "Native track runtime selection contains a duplicate index",
    );
    assert!(issue(&broken, &json!({"selectedIndices":[1]})).is_ok());
    same(&broken, &input("movable", vec![]));

    for reference in [
        json!({"$fieldValue":40}),
        json!({"$field":40,"encoding":"new","id":40}),
    ] {
        let at_limit = (0..250).fold(reference, |value, _| Value::Array(vec![value]));
        assert!(validate_expansion(&graph, &at_limit).is_ok());
        assert!(expand(&graph, &at_limit, 0).is_ok());
        let beyond_limit = Value::Array(vec![at_limit]);
        assert_eq!(
            validate_expansion(&graph, &beyond_limit).unwrap_err(),
            expand(&graph, &beyond_limit, 0).unwrap_err(),
        );
    }
}

#[test]
fn typed_morph_columns_keep_key_order_depth_and_compatibility() {
    fn fixture() -> AssetGraph {
        fn header(bytes: &mut Vec<u8>, stamp: u32, id: u16) {
            bytes.extend(0x47aa_u16.to_le_bytes());
            bytes.extend(stamp.to_le_bytes());
            bytes.extend(id.to_le_bytes());
        }
        fn field(bytes: &mut Vec<u8>, id: u16) {
            bytes.extend(0x27aa_u16.to_le_bytes());
            bytes.extend(id.to_le_bytes());
        }
        let mut bytes = Vec::new();
        header(&mut bytes, 0x28f90598, 1);
        bytes.extend(0_u32.to_le_bytes()); // Track name.
        header(&mut bytes, 0x0e07033c, 2);
        bytes.extend([0; 8]); // Scene name and child count.
        bytes.extend([0; 15 * 4 + 6 * 4 + 1 + 4 + 6 * 4 + 4 + 1]);
        bytes.extend([0, 0, 0, 1]); // The fourth scene slot owns the controller.
        header(&mut bytes, 0x30e9063b, 3);
        bytes.extend([0; 8 * 4]); // Controller base.
        field(&mut bytes, 60);
        bytes.extend(2_u32.to_le_bytes());
        bytes.extend(1_u16.to_le_bytes()); // First record vertex count.
        bytes.push(1);
        for word in [0x80000000_u32, 0xff800000, 0x7f800123] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.push(0); // Normals.
        bytes.push(1);
        bytes.extend(0x3f800000_u32.to_le_bytes()); // Scalar.
        bytes.push(1);
        bytes.extend([0; 8]); // UVs.
        field(&mut bytes, 61);
        bytes.extend(1_u32.to_le_bytes()); // Float key type.
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend([0; 2 + 4]); // Second record, no vertices or columns.
        field(&mut bytes, 62);
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend([0; 8]); // One key.
        bytes.extend([0; 7 + 1 + 4]); // Remaining slots, property and placements.
        crate::object_parser::parse_track(&bytes).unwrap()
    }

    let legacy = fixture();
    for depth in [0, 247, 248, 249, 250, 251, 252] {
        let graph = fixture();
        validate_course_expansion(&graph, graph.track_container(1).unwrap()).unwrap();
        let at_depth = (0..depth).fold(json!({"$fieldValue":60}), |value, _| json!([value]));
        let typed = validate_expansion(&graph, &at_depth);
        assert_eq!(typed.is_ok(), depth <= 248, "{depth}");
        assert_eq!(typed, expand(&legacy, &at_depth, 0).map(|_| ()));
        let crate::AssetField::Morph(morph) = graph.typed_field(60).unwrap() else {
            panic!("expected native morph data");
        };
        assert!(morph.json.get().is_none(), "{depth}");
    }

    let mut invalid = fixture();
    invalid.fields.remove(&61);
    invalid
        .fields
        .insert(62, json!({"$objectValue":404}).into());
    let reference = json!({"$fieldValue":60});
    let rejected = validate_expansion(&invalid, &reference);
    assert_eq!(
        rejected.as_ref().err().map(String::as_str),
        Some("Asset graph field reference is dangling")
    );
    assert_eq!(rejected, expand(&invalid, &reference, 0).map(|_| ()));

    let mut cycle = fixture();
    cycle.fields.insert(61, json!({"$fieldValue":60}).into());
    assert_eq!(
        validate_expansion(&cycle, &reference),
        expand(&cycle, &reference, 0).map(|_| ())
    );
}

#[test]
fn typed_key_arrays_match_legacy_depth_at_the_limit() {
    use crate::{
        object_parser::key_tracks::{KeyCategory, KeyTrack},
        AssetField, Reader,
    };

    fn fixed(bytes: &mut Vec<u8>, count: u32) {
        bytes.extend(1_u32.to_le_bytes()); // Float key type.
        bytes.extend(count.to_le_bytes());
        bytes.resize(bytes.len() + 8 * count as usize, 0);
    }
    for model in [false, true] {
        for (category, populated, height) in [
            (KeyCategory::Float, false, 1),
            (KeyCategory::Float, true, 4),
            (KeyCategory::Vec3, false, 3),
            (KeyCategory::Rotation, true, 6),
        ] {
            let mut bytes = Vec::new();
            if matches!(category, KeyCategory::Float) {
                fixed(&mut bytes, u32::from(populated));
            } else {
                let (kind, header_words) = if matches!(category, KeyCategory::Vec3) {
                    (5_u32, 4)
                } else {
                    (4_u32, 5)
                };
                bytes.extend(kind.to_le_bytes());
                bytes.extend(1_u32.to_le_bytes());
                bytes.resize(bytes.len() + header_words * 4, 0);
                fixed(&mut bytes, 0);
                fixed(&mut bytes, u32::from(populated));
                fixed(&mut bytes, 0);
            }
            let keys = KeyTrack::read(&mut Reader::new(&bytes, 10), category, model, 0).unwrap();
            assert_eq!(keys.projection_height(), height);
            let mut graph = fixture();
            graph.fields.insert(8, AssetField::Keys(Arc::new(keys)));
            let at_limit = (0..(255 - height)).fold(json!({"$fieldValue":8}), |value, _| {
                Value::Array(vec![value])
            });
            assert!(validate_expansion(&graph, &at_limit).is_ok());
            assert!(expand(&graph, &at_limit, 0).is_ok());
            let beyond_limit = Value::Array(vec![at_limit]);
            assert_eq!(
                validate_expansion(&graph, &beyond_limit).unwrap_err(),
                expand(&graph, &beyond_limit, 0).unwrap_err(),
            );
        }
    }
}

#[test]
fn typed_mesh_columns_keep_the_expansion_depth_limit() {
    use crate::{
        mesh_fields::{ObjectOccurrence, OccurrenceEncoding, RigidMesh, VertexMesh},
        AssetField, Reader,
    };

    for (count, position, uv, local_height) in [
        (0_u16, None, None, 1),
        (1, None, None, 2),
        (1, Some(0x80000000_u32), None, 3),
        (1, Some(0xff800000), None, 4),
        (1, Some(0), Some(0_u32), 4),
        (1, None, Some(0x7f800001), 5),
    ] {
        let mut bytes = count.to_le_bytes().to_vec();
        bytes.push(u8::from(position.is_some()));
        if let Some(word) = position {
            for component in [word, 0, 0] {
                bytes.extend(component.to_le_bytes());
            }
        }
        bytes.extend([0; 2]); // Normals and colors.
        bytes.extend(u16::from(uv.is_some()).to_le_bytes());
        if let Some(word) = uv {
            bytes.extend(word.to_le_bytes());
            bytes.extend(0_u32.to_le_bytes());
        }
        bytes.extend(0_u16.to_le_bytes()); // Indices.
        let mut reader = Reader::new(&bytes, 10);
        let columns = VertexMesh::read_columns(&mut reader).unwrap();
        let mesh = VertexMesh::finish(&mut reader, columns, None, false).unwrap();
        let (before, after) = mesh.local_projection_heights();
        assert_eq!(before.max(after), local_height);

        let mut graph = fixture();
        graph.fields.insert(8, AssetField::Vertex(Arc::new(mesh)));
        for reference in [
            json!({"$fieldValue":8}),
            json!({"$field":8,"encoding":"new","id":8}),
        ] {
            let at_limit =
                (0..(255 - local_height)).fold(reference, |value, _| Value::Array(vec![value]));
            assert!(validate_expansion(&graph, &at_limit).is_ok());
            assert!(expand(&graph, &at_limit, 0).is_ok());
            let beyond_limit = Value::Array(vec![at_limit]);
            assert_eq!(
                validate_expansion(&graph, &beyond_limit).unwrap_err(),
                expand(&graph, &beyond_limit, 0).unwrap_err(),
            );
        }

        let mut reader = Reader::new(&bytes, 10);
        let columns = VertexMesh::read_columns(&mut reader).unwrap();
        let property = ObjectOccurrence::new(OccurrenceEncoding::New, 9);
        let mesh = VertexMesh::finish(&mut reader, columns, Some(property), false).unwrap();
        graph.fields.insert(8, AssetField::Vertex(Arc::new(mesh)));
        let reference = json!({"$fieldValue":8});
        assert_eq!(
            validate_expansion(&graph, &reference).unwrap_err(),
            expand(&graph, &reference, 0).unwrap_err(),
        );
        graph.objects.insert(9, json!({"nested":[{"values":[0]}]}));
        for depth in [0, 246, 247, 248, 249, 250, 251, 252] {
            let root = (0..depth).fold(reference.clone(), |value, _| Value::Array(vec![value]));
            assert_eq!(
                validate_expansion(&graph, &root),
                expand(&graph, &root, 0).map(|_| ()),
            );
        }
        graph.objects.get_mut(&9).unwrap()["recursive"] = reference.clone();
        assert_eq!(
            validate_expansion(&graph, &reference).unwrap_err(),
            expand(&graph, &reference, 0).unwrap_err(),
        );
    }

    for (word, face, local_height) in [
        (None, false, 1),
        (Some(0_u32), false, 3),
        (Some(0x7f800000), false, 4),
        (Some(0), true, 4),
    ] {
        let mut bytes = u32::from(word.is_some()).to_le_bytes().to_vec();
        if let Some(word) = word {
            for component in [word, 0, 0] {
                bytes.extend(component.to_le_bytes());
            }
        }
        let count = u32::from(face).to_le_bytes();
        bytes.extend(count);
        if face {
            bytes.extend([0; 3 * 4]);
        }
        bytes.extend(count);
        if face {
            bytes.extend([0; 2 * 2 + 2 * 4]);
        }
        bytes.extend(count);
        if face {
            bytes.extend([0; 9 * 2 + 2]);
        }
        let mesh = RigidMesh::parse(&mut Reader::new(&bytes, 10), false).unwrap();
        assert_eq!(mesh.projection_height(), local_height);
        let mut graph = fixture();
        graph.fields.insert(8, AssetField::Rigid(Arc::new(mesh)));
        let at_limit = (0..(255 - local_height)).fold(json!({"$fieldValue":8}), |value, _| {
            Value::Array(vec![value])
        });
        assert!(validate_expansion(&graph, &at_limit).is_ok());
        assert!(expand(&graph, &at_limit, 0).is_ok());
        let beyond_limit = Value::Array(vec![at_limit]);
        assert_eq!(
            validate_expansion(&graph, &beyond_limit).unwrap_err(),
            expand(&graph, &beyond_limit, 0).unwrap_err(),
        );
    }
}

fn fixture() -> AssetGraph {
    AssetGraph {
        base: None,
        road_records: Default::default(),
        root: json!({"root":{"$objectValue":1}}),
        objects: BTreeMap::from([
            (
                1,
                json!({"kind":"track","scene":{"$objectValue":4},
                "trackObjects":[{"$objectValue":2},{"$objectValue":3},{"$objectValue":2},{"$objectValue":5},{"$objectValue":7}],
                "trackObjectOccurrences":[{"encoding":"new","id":2},{"encoding":"new","id":3},{"encoding":"reference","id":2},{"encoding":"new","id":5},{"encoding":"new","id":7}]}),
            ),
            (
                2,
                json!({"kind":"ToMovableObject","name":"first","object":{"$objectValue":4}}),
            ),
            (3, json!({"kind":"ToDummy","name":"structural"})),
            (
                4,
                json!({"kind":"node","children":[],"geometry":{"$fieldValue":8},"slots":[null,{"$object":404}]}),
            ),
            (
                5,
                json!({"kind":"ToMovableObject","name":"other","object":{"$objectValue":6}}),
            ),
            (6, json!({"kind":"unsupported-nested-schema"})),
            (7, json!({"kind":"ToRoad"})),
        ]).into(),
        fields: BTreeMap::from([(8, json!([[1, 2, 3], [4, 5, 6], [7, 8, 9]]).into())]),
    }
}

fn record(index: Value, decision: &str, reason: &str, detail: &str, name: &str) -> Value {
    json!({"occurrence":{"kind":"track-object","index":index,"detail":detail,"name":name},"decision":decision,"reason":reason})
}
fn input(selection: &str, records: Vec<Value>) -> Value {
    json!({"selection":selection,"ledger":{"mode":"speed-individual","records":records}})
}

// Baseline selection route and policy. This reference implementation still
// materializes every unused scene/mesh field and applies the projected JSON
// selection directly.
fn legacy(graph: &AssetGraph, input: &Value) -> Result<Value> {
    let mut input = input.clone();
    let object_id = input["objectId"].as_u64().filter(|id| *id <= 65535);
    let raw = if let Some(id) = object_id {
        graph
            .object(id as u16)
            .ok_or("Native admission object identity missing")?
    } else {
        graph.resolve(&graph.root["root"])?
    };
    let mut root = expand(graph, raw, 0)?;
    if let Some(occurrences) = raw["trackObjectOccurrences"].as_array() {
        root["trackObjectOccurrences"] = Value::Array(
            occurrences
                .iter()
                .map(|o| json!({"id":o["id"],"encoding":o["encoding"]}))
                .collect(),
        );
    }
    input["root"] = root;
    let root = &input["root"];
    let mut selected = Vec::new();
    if root["kind"] == "track" {
        let selection = text(&input["selection"]);
        let records = arr(&input["ledger"]["records"]);
        for (index, object) in arr(&root["trackObjects"]).iter().enumerate() {
            if selection == "movable" {
                if object["kind"] == "ToMovableObject"
                    && records.iter().any(|r| {
                        r["occurrence"]["kind"] == "track-object"
                            && r["decision"] == "admit"
                            && n(&r["occurrence"]["index"]) == index as f64
                    })
                {
                    selected.push(index)
                }
            } else if selection == "mapMotion" {
                if object["kind"] == "ToMovableObject"
                    && object["object"]["kind"] == "node"
                    && records.iter().any(|r| {
                        r["occurrence"]["kind"] == "track-object"
                            && n(&r["occurrence"]["index"]) == index as f64
                            && (r["decision"] == "omit"
                                && r["reason"] == "excluded-nonboost-item-runtime"
                                && ["banana", "waterMine"]
                                    .contains(&text(&r["occurrence"]["detail"]))
                                || r["reason"] == "map-item-runtime-admitted")
                    })
                {
                    selected.push(index)
                }
            }
        }
        if selection == "dummyRoots" {
            for r in records {
                if r["occurrence"]["kind"] == "track-object"
                    && r["reason"] == "movable-dummy-visual-admitted"
                {
                    let index = n(&r["occurrence"]["index"]) as usize;
                    let object = &root["trackObjects"][index];
                    if object["kind"] != "ToMovableObject" || object["object"]["kind"] != "node" {
                        return Err(format!(
                            "ToMovableObject {} is missing its nested item scene",
                            text(&r["occurrence"]["name"])
                        ));
                    }
                    selected.push(index)
                }
            }
        }
    }
    Ok(json!(selected))
}
fn same(graph: &AssetGraph, input: &Value) {
    assert_eq!(
        run_graph(graph, "admissionSelection", input),
        legacy(graph, input)
    );
}

#[test]
fn selection_occurrences_and_current_caller_ledger() {
    let graph = fixture();
    let records = vec![
        record(json!(2), "admit", "", "", "later occurrence"),
        record(json!(0), "admit", "", "", "first occurrence"),
        record(json!(3), "admit", "", "", "unsupported nested"),
    ];
    let mut request = input("movable", records);
    assert_eq!(
        run_graph(&graph, "admissionSelection", &request).unwrap(),
        json!([0, 2, 3])
    );
    same(&graph, &request);
    request["ledger"]["records"][0]["decision"] = json!("block");
    assert_eq!(
        run_graph(&graph, "admissionSelection", &request).unwrap(),
        json!([0, 3])
    );
    same(&graph, &request);
    request["ledger"]["records"] = json!([]);
    assert_eq!(
        run_graph(&graph, "admissionSelection", &request).unwrap(),
        json!([])
    );
    same(&graph, &request);

    let request = input(
        "dummyRoots",
        vec![2, 0, 2]
            .into_iter()
            .map(|i| {
                record(
                    json!(i),
                    "omit",
                    "movable-dummy-visual-admitted",
                    "",
                    "duplicate",
                )
            })
            .collect(),
    );
    assert_eq!(
        run_graph(&graph, "admissionSelection", &request).unwrap(),
        json!([2, 0, 2])
    );
    same(&graph, &request);
    let request = input(
        "mapMotion",
        vec![
            record(
                json!(0),
                "omit",
                "excluded-nonboost-item-runtime",
                "banana",
                "a",
            ),
            record(
                json!(2),
                "omit",
                "excluded-nonboost-item-runtime",
                "waterMine",
                "b",
            ),
            record(
                json!(3),
                "admit",
                "map-item-runtime-admitted",
                "",
                "non-node",
            ),
            record(
                json!(1),
                "admit",
                "map-item-runtime-admitted",
                "",
                "non-movable",
            ),
        ],
    );
    assert_eq!(
        run_graph(&graph, "admissionSelection", &request).unwrap(),
        json!([0, 2])
    );
    same(&graph, &request);
}

#[test]
fn selection_keeps_legacy_policy_errors_and_unsupported_shapes() {
    let graph = fixture();
    for selection in ["movable", "dummyRoots", "mapMotion", "unknown", ""] {
        for index in [
            json!(0),
            json!(2),
            json!(3),
            json!(999),
            json!(-1),
            json!(0.5),
            Value::Null,
            json!("0"),
        ] {
            same(
                &graph,
                &input(
                    selection,
                    vec![record(
                        index,
                        "admit",
                        "movable-dummy-visual-admitted",
                        "banana",
                        "caller name",
                    )],
                ),
            );
        }
    }
    let request = input(
        "dummyRoots",
        vec![
            record(
                json!(3),
                "omit",
                "movable-dummy-visual-admitted",
                "",
                "first error",
            ),
            record(
                json!(999),
                "omit",
                "movable-dummy-visual-admitted",
                "",
                "second error",
            ),
        ],
    );
    assert_eq!(
        run_graph(&graph, "admissionSelection", &request).unwrap_err(),
        "ToMovableObject first error is missing its nested item scene"
    );
    same(&graph, &request);
    for object_id in [
        json!(1),
        json!(4),
        json!(65535),
        json!(65536),
        json!(-1),
        Value::Null,
    ] {
        let mut request = input("movable", vec![]);
        request["objectId"] = object_id;
        same(&graph, &request);
    }

    // Occurrences preserve their wrapper; aliases preserve their underlying
    // value. Unknown shapes must use expand(), not a more permissive decoder.
    let mut unusual = fixture();
    unusual.objects.get_mut(&1).unwrap()["trackObjects"][0] =
        json!({"$object":2,"encoding":"reference","id":2});
    assert!(selection_root(&unusual, unusual.object(1).unwrap())
        .unwrap()
        .is_none());
    same(
        &unusual,
        &input("movable", vec![record(json!(0), "admit", "", "", "a")]),
    );
    let mut unusual = fixture();
    unusual
        .fields
        .insert(9, unusual.objects[&1]["trackObjects"].clone().into());
    unusual.objects.get_mut(&1).unwrap()["trackObjects"] = json!({"$fieldValue":9});
    assert!(selection_root(&unusual, unusual.object(1).unwrap())
        .unwrap()
        .is_none());
    same(
        &unusual,
        &input("movable", vec![record(json!(0), "admit", "", "", "a")]),
    );
}

#[test]
fn selection_unsupported_root_reference_keys_keep_legacy_resolution() {
    for (key, target) in [
        ("$objectValue", 4),
        ("$fieldValue", 9),
        ("$object", 4),
        ("$field", 9),
    ] {
        let mut graph = fixture();
        graph.fields.insert(9, (json!({"kind":"node"})).into());
        graph.objects.get_mut(&1).unwrap()[key] = json!(target);
        assert!(selection_root(&graph, graph.object(1).unwrap())
            .unwrap()
            .is_none());
        same(
            &graph,
            &input("movable", vec![record(json!(0), "admit", "", "", "a")]),
        );
    }
}

fn nested(depth: usize, mut value: Value) -> Value {
    for _ in 0..depth {
        value = json!({"next":value});
    }
    value
}

#[test]
fn parsed_course_depth_and_error_priority_do_not_materialize_objects() {
    for broken_property in [false, true] {
        for id in [1, 2, 3] {
            for depth in 247..=257 {
                let make_graph = || {
                    let mut graph = parsed_admission_course(None);
                    if broken_property {
                        graph.fields.remove(&40);
                    }
                    graph
                };
                let native = make_graph();
                let legacy = make_graph();
                let request = nested(depth, json!({"$objectValue":id}));
                assert_eq!(
                    validate_expansion(&native, &request),
                    expand(&legacy, &request, 0).map(|_| ()),
                    "depth={depth}, object={id}, broken_property={broken_property}"
                );
                assert!(!native.objects.track_container_projection_cached(1));
                assert!(!native.objects.track_node_projection_cached(2));
                assert!(!native.objects.track_placement_projection_cached(3));
            }
        }
    }
}

#[test]
fn selection_preserves_expansion_depth_reference_and_error_priority() {
    let request = input(
        "dummyRoots",
        vec![record(
            json!(999),
            "omit",
            "movable-dummy-visual-admitted",
            "",
            "ledger error",
        )],
    );
    for depth in [
        0, 1, 120, 240, 248, 249, 250, 251, 252, 253, 254, 255, 256, 257,
    ] {
        let mut graph = fixture();
        graph.fields.insert(9, (nested(depth, Value::Null)).into());
        // First access caches a target at a shallow depth. Later occurrence
        // must still check that cached height against its deeper path.
        graph.objects.get_mut(&1).unwrap()["a"] = json!({"$fieldValue":9});
        graph.objects.get_mut(&1).unwrap()["z"] = nested(4, json!({"$fieldValue":9}));
        same(&graph, &request);
        same(&graph, &input("unknown", vec![]));
    }
    for (bad, error) in [
        (
            json!({"$object":999}),
            "Asset graph object reference is dangling",
        ),
        (
            json!({"$field":999}),
            "Asset graph field reference is dangling",
        ),
        (
            json!({"$fieldValue":9}),
            "Native admission nesting exceeds limit",
        ),
        (
            json!({"$objectValue":65537}),
            "Asset graph reference ID is outside u16",
        ),
    ] {
        let mut graph = fixture();
        graph.fields.insert(9, (bad.clone()).into());
        if bad.get("$fieldValue").is_some() {
            graph.fields.insert(9, (json!({"$fieldValue":10})).into());
            graph.fields.insert(10, (json!({"$fieldValue":9})).into());
        }
        graph.objects.get_mut(&4).unwrap()["unused"] = bad;
        assert_eq!(
            run_graph(&graph, "admissionSelection", &request).unwrap_err(),
            error
        );
        same(&graph, &request);
    }
    // Expansion rejects unresolved value references and continues to ignore
    // slot values and unused occurrence metadata.
    let mut graph = fixture();
    graph.objects.get_mut(&4).unwrap()["unused"] = json!({"$objectValue":999});
    graph.objects.get_mut(&1).unwrap()["rootOccurrence"] = json!({"$object":999});
    same(
        &graph,
        &input("movable", vec![record(json!(0), "admit", "", "", "a")]),
    );
    graph.fields.insert(9, (json!({"$fieldValue":9})).into());
    graph.objects.get_mut(&4).unwrap()["unused"] = json!({"$fieldValue":9});
    same(
        &graph,
        &input("movable", vec![record(json!(0), "admit", "", "", "a")]),
    );
}

#[test]
fn selection_metadata_excludes_scene_geometry_and_keeps_occurrence_positions() {
    let graph = fixture();
    let raw = graph.object(1).unwrap();
    let shallow = selection_root(&graph, raw).unwrap().unwrap();
    assert_eq!(
        shallow,
        [
            TrackObject::MovableNode,
            TrackObject::Other,
            TrackObject::MovableNode,
            TrackObject::Movable,
            TrackObject::Other,
        ]
    );
    assert!(expand(&graph, raw, 0).unwrap().get("scene").is_some());
}

#[test]
fn runtime_features_report_admitted_events_obstacles_and_mode_map_items() {
    let events = runtime_features(
        &parsed_event_course(false, &[0, 1, 2], 0x8000_0000, true),
        "time-attack",
    )
    .unwrap();
    assert_eq!(events["eventCount"], json!(1));
    assert_eq!(events["events"].as_array().unwrap().len(), 1);
    assert_eq!(events["events"][0]["name"], json!("event placement"));
    assert_eq!(events["events"][0]["admission"]["status"], json!("parsed"));
    assert!(!events["events"][0]["admission"]["triangleBindings"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(events["obstacles"].as_array().unwrap().len(), 0);
    assert_eq!(events["obstacleCapacity"], json!(0));
    assert_eq!(events["mapItems"], json!(0));
    assert_eq!(events["itemCubes"], json!(0));

    let obstacle = parsed_geometry_course(
        false,
        &[0, 1, 2],
        0,
        true,
        Some(ObstacleFixture {
            vel_factor: Some("1.25"),
            position_kind: 0,
            rotation_scalar_kind: 0,
            positions: true,
        }),
        None,
    );
    let features = runtime_features(&obstacle, "time-attack").unwrap();
    assert_eq!(features["eventCount"], json!(0));
    assert_eq!(features["obstacles"].as_array().unwrap().len(), 1);
    assert_eq!(
        features["obstacles"][0]["admission"]["status"],
        json!("admit")
    );
    assert!(features["obstacleCapacity"].as_u64().unwrap() > 0);
    assert_eq!(features["mapItems"], json!(0));
    // Item-mode admission keeps track-authored item cube counts while still
    // separating events/obstacles by mode.
    let item = runtime_features(&obstacle, "item").unwrap();
    assert_eq!(item["obstacleCapacity"], json!(0));
    assert_eq!(item["mapItems"], json!(0));
    assert_eq!(item["itemCubes"], json!(0));
    let only_item = parsed_admission_course_with_map_item(Some(&[]), "banana", true);
    assert_eq!(
        runtime_features(&only_item, "time-attack").unwrap()["mapItemDescriptors"],
        json!([])
    );
    for mode in ["item-individual", "item-team"] {
        let room = runtime_features(&obstacle, mode).unwrap();
        assert_eq!(room["obstacles"], features["obstacles"]);
        let layout = runtime_features(&only_item, mode).unwrap();
        assert_eq!(layout["mapItemDescriptors"][0]["kind"], "banana");
        assert!(layout["admissionLedger"]["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["reason"] == "map-item-runtime-admitted"));
    }
}

#[test]
fn runtime_features_admit_shared_map_items_and_factory_force_zone_by_track() {
    let banana = parsed_admission_course_with_map_item(Some(&[]), "banana", false);
    let features = runtime_features_for_track(&banana, "time-attack", "factory_I02").unwrap();
    assert_eq!(features["mapItemDescriptors"].as_array().unwrap().len(), 1);
    assert_eq!(features["mapItemDescriptors"][0]["kind"], json!("banana"));
    assert!(features["admissionLedger"]["records"]
        .as_array()
        .unwrap()
        .iter()
        .any(|record| record["reason"] == "map-item-runtime-admitted"));

    let force_zone = parsed_admission_course_with_map_item(Some(&[]), "forceZone", false);
    let enabled =
        runtime_features_for_track(&force_zone, "time-attack", "course/factory_I02").unwrap();
    assert_eq!(enabled["mapItemDescriptors"].as_array().unwrap().len(), 1);
    assert_eq!(enabled["mapItemDescriptors"][0]["kind"], json!("forceZone"));
    assert!(enabled["admissionLedger"]["records"]
        .as_array()
        .unwrap()
        .iter()
        .any(|record| record["reason"] == "map-force-zone-admitted"));

    let disabled =
        runtime_features_for_track(&force_zone, "time-attack", "course/factory_I01").unwrap();
    assert!(disabled["mapItemDescriptors"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(disabled["admissionLedger"]["records"]
        .as_array()
        .unwrap()
        .iter()
        .any(|record| record["reason"] == "excluded-nonboost-item-runtime"));

    let item_only = parsed_admission_course_with_map_item(Some(&[]), "banana", true);
    let omitted = runtime_features_for_track(&item_only, "time-attack", "factory_I02").unwrap();
    assert!(omitted["mapItemDescriptors"].as_array().unwrap().is_empty());
}

#[test]
fn placement_av_sources_keep_one_voice_per_object() {
    let graph = parsed_admission_course_with_map_item(Some(&[]), "audio", false);
    let features = runtime_features(&graph, "time-attack").unwrap();
    let sounds = &features["courseSounds"];
    assert_eq!(sounds[0]["config"]["filename"], "sample.wav");
    assert_eq!(sounds[1]["config"]["timeLine"], json!([5433.3, 5995.]));
    assert_eq!(sounds[1]["config"]["maxVolume"], 0.7);
    assert_eq!(sounds[1]["config"]["spacing"], 4566.7);
    assert_eq!(sounds.as_array().unwrap().len(), 4);
    assert_eq!(sounds[2]["config"]["spacing"], 1.4);
    assert_eq!(sounds[3]["config"]["timeLine"], json!([5433.3]));
    assert_eq!(sounds[3]["config"]["spacing"], 4566.7);
}

#[test]
fn placement_av_skips_only_overflowing_schedules_even_for_shared_clips() {
    let graph = parsed_admission_course_with_map_item(Some(&[]), "audio", false);
    let features = runtime_features(&graph, "time-attack").unwrap();
    let sounds = features["courseSounds"].as_array().unwrap();
    assert_eq!(
        sounds
            .iter()
            .map(|s| s["placementObjectId"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [7, 9, 11, 12]
    );
    assert_eq!(sounds[1]["config"]["filename"], "impact");
    assert_eq!(
        features["courseSoundIssues"],
        json!([
            {"placementObjectId":13,"reason":"invalid spacing"},
            {"placementObjectId":14,"reason":"invalid timeLine"}
        ])
    );
}

#[test]
fn placement_av_weather_comes_from_track_object() {
    let graph = parsed_admission_course_with_map_item(Some(&[]), "audio", false);
    let display = crate::track_summary::run(&graph, "display", None, false, false).unwrap();
    assert_eq!(display["lightningEffect"]["name"], "LightningEffect");
}
