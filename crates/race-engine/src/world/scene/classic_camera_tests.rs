//! Finite authored input through ResourceAsset -> resident Scene -> the actual
//! ClassicAction preparation schedule. No mocked classic_prepare, GPU or P872
//! archive is involved; this certifies timing/ownership, not a played intro.
use super::*;

struct Writer<'a>(Vec<u8>, &'a [(u32, f32)]);
impl Writer<'_> {
    fn u8(&mut self, value: u8) {
        self.0.push(value);
    }
    fn u16(&mut self, value: u16) {
        self.0.extend(value.to_le_bytes());
    }
    fn u32(&mut self, value: u32) {
        self.0.extend(value.to_le_bytes());
    }
    fn f(&mut self, value: f32) {
        self.0.extend(value.to_le_bytes());
    }
    fn floats(&mut self, values: &[f32]) {
        for value in values {
            self.f(*value);
        }
    }
    fn object(&mut self, stamp: u32, id: u16) {
        self.u16(0x47aa);
        self.u32(stamp);
        self.u16(id);
    }
    fn field(&mut self, id: u16) {
        self.u16(0x27aa);
        self.u16(id);
    }
    fn head(&mut self, stamp: u32, id: u16, children: u32) {
        self.object(stamp, id);
        self.u32(0);
        self.u32(children);
    }
    fn base(&mut self) {
        for value in [0, 2, 0, 0] {
            self.u32(value);
        }
        self.f(1.);
        for value in [0, 0, 100] {
            self.u32(value);
        }
    }
    fn prs(&mut self, id: u16, x: f32) {
        self.object(0x224b052a, id);
        self.base();
        self.u8(1);
        self.field(id);
        self.u32(3);
        self.u32(3);
        for (time, offset) in [(0, 0.), (50, 32.), (100, 64.)] {
            self.u32(time);
            self.floats(&[x + offset, 0., 0.]);
        }
        self.u8(0);
        self.u8(0);
        for _ in 0..3 {
            self.u32(0);
            self.u32(100);
        }
    }
    fn alpha(&mut self) {
        self.object(0x1a790496, 300);
        self.u32(4);
        self.u8(0);
        for value in [1, 1, 2, 2, 2, 1] {
            self.u32(value);
        }
        for _ in 0..5 {
            self.u8(0);
        }
        self.f(1.);
        self.u8(1);
        self.object(0x2fff062b, 301);
        self.base();
        self.field(301);
        self.u32(3);
        self.u32(self.1.len() as u32);
        for &(time, value) in self.1 {
            self.u32(time);
            self.f(value);
        }
        self.u8(0);
    }
    fn tail(&mut self, id: u16, x: f32, animated: bool, alpha: bool) {
        self.floats(&[
            1., 0., 0., 0., 1., 0., 0., 0., 1., x, 0., 0., 1., 1., 1., -1., -1., -1., 1., 1., 1.,
        ]);
        self.u8(0);
        self.u32(0);
        self.floats(&[-1., -1., -1., 1., 1., 1., 1.]);
        self.u8(1);
        for slot in 0..11 {
            if slot == 1 && animated {
                self.u8(1);
                self.prs(100 + id, x);
            } else if slot == 7 && alpha {
                self.u8(1);
                self.alpha();
            } else {
                self.u8(0);
            }
        }
        self.u8(0);
    }
}

pub(super) fn bytes(animate_camera: bool, animate_parent: bool) -> Vec<u8> {
    scene_bytes(
        animate_camera,
        animate_parent,
        &[(0, 0.25), (50, 0.5), (100, 0.75)],
    )
}

fn scene_bytes(animate_camera: bool, animate_parent: bool, alpha: &[(u32, f32)]) -> Vec<u8> {
    let mut w = Writer(Vec::new(), alpha);
    w.head(0x0e07033c, 1, 2);
    w.head(0x0cf20300, 2, 0);
    w.tail(2, 2., animate_camera, false);
    w.u8(0);
    w.f(45.);
    w.u8(0);
    w.f(1.);
    w.u8(0);
    w.f(1000.);
    w.u8(0);
    w.head(0x10d40382, 3, 0);
    w.tail(3, 4., false, true);
    w.f(0.25);
    w.field(200);
    w.u16(3);
    w.u8(1);
    w.floats(&[0., 0., 0., 1., 0., 0., 0., 1., 0.]);
    w.u8(1);
    w.floats(&[0., 0., 1., 0., 0., 1., 0., 0., 1.]);
    w.u8(0);
    w.u16(1);
    w.floats(&[0., 0., 1., 0., 0., 1.]);
    w.u8(0);
    w.u16(3);
    w.u16(0);
    w.u16(1);
    w.u16(2);
    w.tail(1, 10., animate_parent, false);
    w.0
}

#[test]
fn parsed_scene_matches_edited_node_and_controller_buffers_and_manifest() {
    use crate::asset_core_scene::{compile, material_key};
    use crate::asset_resources::ResourceAsset;

    let source = bytes(true, true);
    let asset = ResourceAsset::new("track", &source).unwrap();
    let mut projected = ResourceAsset::new("track", &source).unwrap();
    let mut graph = projected.graph.as_ref().clone();
    for id in graph.object_ids() {
        graph.object_mut(id).unwrap();
    }
    projected.graph = std::sync::Arc::new(graph);

    let native = compile(&asset.graph, &[]).unwrap();
    let compatibility = compile(&projected.graph, &[]).unwrap();
    assert_eq!(native.objects, compatibility.objects);
    assert_eq!(native.ranges, compatibility.ranges);
    assert_eq!(native.counts, compatibility.counts);
    assert_eq!(native.buffers.len(), compatibility.buffers.len());
    for ((left_kind, left), (right_kind, right)) in
        native.buffers.iter().zip(&compatibility.buffers)
    {
        assert_eq!(left_kind, right_kind);
        assert!(
            left.iter()
                .map(|value| value.to_bits())
                .eq(right.iter().map(|value| value.to_bits())),
            "scene buffer {left_kind}"
        );
    }
    for (native_node, compatibility_node) in native.nodes.iter().zip(&compatibility.nodes) {
        assert_eq!(
            material_key(&asset.graph, native_node).unwrap(),
            material_key(&projected.graph, compatibility_node).unwrap()
        );
    }
    assert_eq!(
        asset.scene_requirements().unwrap(),
        projected.scene_requirements().unwrap()
    );
}

struct Fixture {
    world: World,
    view: u32,
    scene: u32,
    camera: u32,
}
fn fixture(animate_camera: bool, animate_parent: bool, parent_x: f64) -> Fixture {
    fixture_from_bytes(&bytes(animate_camera, animate_parent), parent_x)
}

fn fixture_from_bytes(data: &[u8], parent_x: f64) -> Fixture {
    fixture_with_source(data, parent_x, |world, view, asset, parent| {
        raw_source(world, view, asset, parent, &[]).unwrap()
    })
}

fn fixture_with_source(
    data: &[u8],
    parent_x: f64,
    load: impl FnOnce(&mut World, u32, &crate::asset_resources::ResourceAsset, &[f64]) -> u32,
) -> Fixture {
    let mut world = World::new();
    world.init_resource::<simulation::Owner>();
    let session = simulation::begin(&mut world).unwrap();
    world.init_resource::<Handles>();
    world.init_resource::<views::Handles>();
    world.init_resource::<crate::race_lifecycle::Sessions>();
    world.init_resource::<crate::gpu_publication::Queue>();
    let view = views::create_view(&mut world).unwrap();
    create(&mut world, view, session, false).unwrap();
    let asset = crate::asset_resources::ResourceAsset::new("track", data).unwrap();
    let mut parent = ident().to_vec();
    parent[12] = parent_x;
    parent.push(0.);
    let scene = load(&mut world, view, &asset, &parent);
    command(&mut world, view, 1, 1, 0.).unwrap();
    Fixture {
        world,
        view,
        scene,
        camera: 1,
    }
}
fn stats(world: &World) -> serde_json::Value {
    serde_json::from_str(&crate::engine_schedule::stats(world)).unwrap()
}
fn sample(f: &mut Fixture, time: f64, expected_x: f64) -> (Vec<f32>, Vec<f64>) {
    let prior = stats(&f.world);
    let callbacks_before = crate::asset_core_scene::bank::debug_stats(&mut f.world)[5];
    classic_prepare(
        &mut f.world,
        f.view,
        time,
        f.scene,
        f.camera,
        &[0., 45., 1., 1000., 64., 64.],
    )
    .unwrap();
    let next = stats(&f.world);
    assert_eq!(
        next["completedViews"].as_u64().unwrap(),
        prior["completedViews"].as_u64().unwrap() + 1,
        "one complete native preparation per requested frame"
    );
    assert_eq!(
        next["simulationRequests"], prior["simulationRequests"],
        "presentation never steps physics"
    );
    assert_eq!(
        crate::asset_core_scene::bank::debug_stats(&mut f.world)[5] - callbacks_before,
        2.,
        "one enabled sample and one actual material callback, without a pre-frame callback"
    );
    let model = get_model(&f.world, f.view).unwrap();
    assert_eq!(
        model.view.camera_world[12], expected_x,
        "current authored camera and ancestor world pose"
    );
    assert_eq!(model.view.prepared_time, Some(time));
    let uniforms = model.view.uniforms.to_vec();
    let entity = f
        .world
        .resource::<core::SceneIndex>()
        .entity(f.scene)
        .unwrap();
    let columns = f.world.get::<core::SceneColumns>(entity).unwrap();
    assert_eq!(
        columns.matrix(f.camera).unwrap()[12],
        expected_x,
        "scene and camera share the same instant"
    );
    let clocks = f
        .world
        .get_mut::<core::SceneColumns>(entity)
        .unwrap()
        .instance()
        .states(0, 30, None)
        .unwrap();
    (uniforms, clocks)
}

#[test]
fn viewport_projection_uses_logical_aspect_without_resizing_the_target() {
    let mut f = fixture(false, false, 0.);
    let (legacy, _) = sample(&mut f, 0., 12.);
    classic_prepare(
        &mut f.world,
        f.view,
        0.,
        f.scene,
        f.camera,
        &[0., 45., 1., 1000., 64., 64., 2., 16. / 9.],
    )
    .unwrap();
    let view = &get_model(&f.world, f.view).unwrap().view;
    assert_eq!(view.viewport, [64., 64.]);
    assert_eq!(view.uniforms[0], legacy[0]);
    assert_eq!(view.uniforms[10], legacy[10]);
    assert!((legacy[5] / legacy[0] - 4. / 3.).abs() < 1e-6);
    assert!((view.uniforms[5] / view.uniforms[0] - 16. / 9.).abs() < 1e-6);
}

#[test]
fn first_classic_frame_and_animated_camera_are_current_on_zero_100_100() {
    let mut f = fixture(true, false, 0.);
    sample(&mut f, 0., 12.);
    let first = sample(&mut f, 100., 44.);
    let repeated = sample(&mut f, 100., 44.);
    assert_eq!(
        first, repeated,
        "same timestamp cannot catch up a previously stale camera"
    );
}

#[test]
fn classic_ancestor_and_source_parent_are_sampled_before_camera_extraction() {
    let mut f = fixture(false, true, 7.);
    sample(&mut f, 0., 19.);
    let first = sample(&mut f, 100., 51.);
    assert_eq!(first, sample(&mut f, 100., 51.));
}

#[test]
fn classic_reset_seek_and_first_nonzero_sample_do_not_double_advance() {
    let mut f = fixture(true, true, 0.);
    sample(&mut f, 100., 76.);
    sample(&mut f, 25., 12.);
    sample(&mut f, 100., 76.);
    command(&mut f.world, f.view, 0, 200, 0.).unwrap();
    sample(&mut f, 225., 12.);
    let first = sample(&mut f, 275., 76.);
    assert_eq!(first, sample(&mut f, 275., 76.));
    sample(&mut f, 200., 12.);
}

#[test]
fn live_item_scenes_join_sealed_world_move_hide_respawn_and_retire() {
    let mut f = fixture(false, false, 0.);
    let sample = |f: &mut Fixture, time: f64, _x: f64| {
        get_native_model_mut(&mut f.world, f.view)
            .unwrap()
            .instance
            .role = crate::world_scene::ViewRole::HudScene;
        let mut camera = ident().to_vec();
        camera.extend(ident());
        camera.extend(ident());
        camera.extend([1., 1., 1., 1000., 0.]);
        frame(&mut f.world, f.view, time, &camera).unwrap();
    };
    sample(&mut f, 0., 12.);
    let session = get_model(&f.world, f.view).unwrap().session;
    let asset = crate::asset_resources::ResourceAsset::new("track", &bytes(false, false)).unwrap();
    let manifest: serde_json::Value = serde_json::from_str(
        &crate::asset_core_scene::create(&mut f.world, session, &asset, &[]).unwrap(),
    )
    .unwrap();
    let scene = manifest["scene"].as_u64().unwrap() as u32;
    let mut parent = ident().to_vec();
    parent.push(0.);
    let source = live_source(&mut f.world, f.view, &asset, &parent, &[-3., scene as f64]).unwrap();
    assert_eq!(
        source, 1,
        "late resources append after the already sealed course"
    );
    let frame = |visible: f64, x: f64| {
        let mut row = vec![source as f64, visible];
        let mut matrix = ident();
        matrix[12] = x;
        row.extend(matrix);
        row
    };
    live_sources(&mut f.world, f.view, &frame(1., 3.)).unwrap();
    sample(&mut f, 25., 12.);
    let item_draw = get_model(&f.world, f.view)
        .unwrap()
        .instance
        .draws
        .iter()
        .position(|draw| draw.source.scene() == Some(source as usize))
        .unwrap();
    assert!(
        get_model(&f.world, f.view)
            .unwrap()
            .view
            .order
            .contains(&item_draw),
        "visible item enters the final native draw order"
    );
    assert_eq!(
        get_model(&f.world, f.view).unwrap().view.draw_world[item_draw][12],
        17.,
        "external placement reaches the final native draw, with authored root and child transforms"
    );
    live_sources(&mut f.world, f.view, &frame(0., 3.)).unwrap();
    sample(&mut f, 50., 12.);
    assert!(
        !get_model(&f.world, f.view)
            .unwrap()
            .view
            .order
            .contains(&item_draw),
        "collected or inactive scene cannot draw"
    );
    live_sources(&mut f.world, f.view, &frame(1., 8.)).unwrap();
    sample(&mut f, 75., 12.);
    assert_eq!(
        get_model(&f.world, f.view).unwrap().view.draw_world[item_draw][12],
        22.,
        "reuse/respawn publishes the new pose"
    );
    live_sources(&mut f.world, f.view, &frame(-1., 0.)).unwrap();
    core::in_world(&mut f.world, || core::batch(&[42, 40], &[scene as f64])).unwrap();
    sample(&mut f, 100., 12.);
    assert!(
        !get_model(&f.world, f.view)
            .unwrap()
            .view
            .order
            .contains(&item_draw),
        "retired source never reads the released core scene"
    );
    command(&mut f.world, f.view, 0, 0, 0.).unwrap();
    sample(&mut f, 0., 12.);
}

#[test]
fn water_mine_repeated_hits_restart_clamped_materials_once() {
    use openkart_simulation::race_driver::ScenePlacement;
    // Representative clamped splash and bubble curves with transparent tails.
    let curves: [(u32, &'static [(u32, f32)]); 2] = [
        (500, &[(0, 0.), (100, 1.), (900, 0.), (1000, 0.)]),
        (1500, &[(0, 0.), (166, 1.), (1900, 0.), (2100, 0.)]),
    ];
    for (age, keys) in curves {
        let mut f = fixture_from_bytes(&scene_bytes(false, false, keys), 0.);
        let mut row = ScenePlacement {
            scene: f.scene,
            parent: ident(),
            visible: true,
            restart_at: None,
        };
        let place = |f: &mut Fixture, row: &ScenePlacement| {
            apply_scene_placements(&mut f.world, f.view, std::slice::from_ref(row)).unwrap();
        };
        let alpha =
            |f: &Fixture| get_model(&f.world, f.view).unwrap().instance.materials[0].values[7];
        // Skip the hidden frame between hits. Retry then reuses the same timestamp.
        for start in [100, 4100, 4100] {
            row.restart_at = Some(start);
            place(&mut f, &row);
            sample(&mut f, (start + age) as f64, 12.);
            assert_eq!(alpha(&f), 1., "start={start}, age={age}");
            // Another restart would republish the bank over this temporary override.
            get_model_mut(&mut f.world, f.view)
                .unwrap()
                .instance
                .materials[0]
                .values[7] = 0.25;
            place(&mut f, &row);
            assert_eq!(alpha(&f), 0.25);
            sample(&mut f, (start + 2500) as f64, 12.);
            assert_eq!(alpha(&f), 0.);
            if start == 4100 {
                command(&mut f.world, f.view, 0, 1, 0.).unwrap();
            }
        }
    }
}

#[path = "item_scene_sweep.rs"]
mod item_scene_sweep;
