use super::*;
use openkart_simulation::session::*;
use sha2::{Digest, Sha256};
use std::sync::Arc;

fn point(value: &Value) -> [f64; 3] {
    ["x", "y", "z"].map(|key| value[key].as_f64().unwrap())
}

fn frame(value: &Value) -> CourseFrame {
    CourseFrame {
        position: point(&value["position"]),
        forward: point(&value["forward"]),
        up: point(&value["up"]),
    }
}

fn drive(summary: &Value) -> Vec<SimTelemetry> {
    let route = &summary["route"];
    let mut frames = Vec::new();
    let mut edges = Vec::new();
    let mut gates = Vec::new();
    let mut sections = Vec::new();
    for section in route["sections"].as_array().unwrap() {
        let frame_start = frames.len();
        frames.extend(section["frames"].as_array().unwrap().iter().map(frame));
        let outgoing_start = edges.len();
        let outgoing_count = section["outgoing"].as_array().unwrap().len();
        for direction in ["outgoing", "incoming"] {
            for edge in section[direction].as_array().unwrap() {
                let gate = &edge["gate"];
                edges.push(Edge {
                    section: edge["section"].as_u64().unwrap() as u32,
                    gate: gates.len() as u32,
                });
                gates.push(Gate {
                    triangles: std::array::from_fn(|i| {
                        std::array::from_fn(|j| point(&gate["triangles"][i][j]))
                    }),
                    forward: point(&gate["normal"]),
                    final_gate: gate["final"].as_bool().unwrap(),
                });
            }
        }
        sections.push(Section {
            length: section["length"].as_f64().unwrap(),
            frame_start,
            frame_count: frames.len() - frame_start,
            outgoing_start,
            outgoing_count,
            incoming_start: outgoing_start + outgoing_count,
            incoming_count: edges.len() - outgoing_start - outgoing_count,
            surface: 0,
            rail: false,
        });
    }
    let triangles: Vec<_> = summary["collision"]["triangles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|triangle| RoadTriangle {
            vertices: ["a", "b", "c"].map(|key| point(&triangle[key])),
            normal: point(&triangle["normal"]),
            surface: 0,
            auxiliary: point(&triangle["auxiliaryDirection"]),
        })
        .collect();
    let start_section = route["firstSection"].as_u64().unwrap() as u32;
    let track = StaticTrack::new(TrackSource {
        triangles: &triangles,
        surfaces: &[RoadSurface::default()],
        sections: &sections,
        frames: &frames,
        gates: &gates,
        edges: &edges,
        start_section,
        finish_section: route["lastSection"].as_u64().unwrap() as u32,
        laps: 3,
    })
    .unwrap();
    let start = frame(&route["start"]);
    let [ux, uy, uz] = start.up;
    let [fx, fy, fz] = start.forward;
    let mut pose = Pose {
        position: start.position,
        forward: start.forward,
        up: start.up,
        right: [uy * fz - uz * fy, uz * fx - ux * fz, ux * fy - uy * fx],
    };
    pose.position[1] += 0.5;
    let mut session = SimSession::new(
        Arc::new(track),
        VehicleSetup::default(),
        StepConfig::default(),
        pose,
        0,
    )
    .unwrap();
    let mut seed = 0x8723563_u32;
    (1..=1750)
        .map(|tick| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let steering = (f64::from(seed >> 24) - 127.5) * 0.00002;
            session
                .advance(
                    tick * 8,
                    ControlInput {
                        throttle: 1.,
                        steering,
                        raw_steering: steering,
                        ..Default::default()
                    },
                )
                .unwrap()
        })
        .collect()
}

fn summary(graph: &AssetGraph) -> String {
    openkart_resources::track_summary::wire_json(graph, "summary", None, false, true).unwrap()
}

fn draw_identity(graph: &Arc<AssetGraph>) -> ([u8; 32], usize) {
    let compiled = crate::asset_core_scene::compile(graph, &[]).unwrap();
    let pool = build_geometry_pool(graph, &compiled.nodes).unwrap();
    let mut hash = Sha256::new();
    for value in pool.geometry.vertices.iter() {
        hash.update(value.to_le_bytes());
    }
    for value in pool.geometry.indices.iter() {
        hash.update(value.to_le_bytes());
    }
    (hash.finalize().into(), compiled.nodes.len())
}

#[test]
#[ignore = "requires the two read-only village_R01 track.1s members"]
fn village_r01_visual_projection_keeps_authority_deterministic() {
    let [authority, target] = [
        (
            "KART_P872_VILLAGE_TRACK",
            "10016edb72b44190e84b03976b728e20c0f86bc3a4e35e3e02dc00f65320f30f",
        ),
        (
            "KART_P3563_VILLAGE_TRACK",
            "85f4bccb58587fa3e6d384e8af1f26606d3693a1085cceef00858bdc0d45f994",
        ),
    ]
    .map(|(variable, expected)| {
        let bytes = std::fs::read(std::env::var_os(variable).expect(variable)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(&bytes)), expected);
        Arc::new(openkart_resources::parse_track(&bytes).unwrap())
    });
    let baseline = summary(&authority);
    assert_ne!(summary(&target), baseline);
    let authority_digest = format!("{:x}", Sha256::digest(baseline.as_bytes()));
    let root = target.root_course().unwrap().scene_id();
    let options = json!({"roots":[root],"trackVisualOnly":true,"invisible":[],"matrixOnly":[],"poses":[],"alpha":[],"z":[]});
    let visual = Arc::new(crate::asset_core_scene::variant(&target, &options).unwrap());
    assert!(visual.root_course().is_none());
    assert!(
        openkart_resources::track_summary::wire_json(&visual, "summary", None, false, true)
            .is_err()
    );

    let p872_draw = draw_identity(&authority);
    let p3563_draw = draw_identity(&visual);
    assert_eq!(p3563_draw, draw_identity(&target));
    assert_ne!(p3563_draw.0, p872_draw.0);
    let with_p3563_visual = summary(&authority);
    assert_eq!(with_p3563_visual, baseline);
    let baseline = drive(&serde_json::from_str(&baseline).unwrap());
    let alternate = drive(&serde_json::from_str(&with_p3563_visual).unwrap());
    assert!(baseline
        .iter()
        .any(|tick| tick.route.section != baseline[0].route.section));
    for (baseline, alternate) in baseline.iter().zip(alternate) {
        assert_eq!(format!("{baseline:?}"), format!("{alternate:?}"));
        let bits = |tick: &SimTelemetry| {
            [
                tick.pose.position,
                tick.pose.forward,
                tick.world_velocity,
                [
                    tick.route.local_distance,
                    tick.route.completed_distance,
                    tick.route.continuous_distance,
                ],
            ]
            .map(|values| values.map(f64::to_bits))
        };
        assert_eq!(bits(baseline), bits(&alternate));
    }
    println!(
        "Authority collision/route SHA {authority_digest}; P872/P3563 mesh hashes {:02x?} / {:02x?}; {} identical driving ticks",
        &p872_draw.0[..6],
        &p3563_draw.0[..6],
        baseline.len()
    );
}
