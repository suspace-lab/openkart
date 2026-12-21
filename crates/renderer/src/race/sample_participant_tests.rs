//! G2 display sampling runs the real resident View schedule without a GPU or
//! archive. These finite fixtures certify participant pose/reset and live
//! event isolation; they do not certify original actor/FX asset admission.
use bevy::prelude::*;
use openkart_simulation::app_runtime as core;

use crate::{actor_model::Actor, engine_frame, replay_runtime, world_scene};

const SESSION: u32 = 1;
const VIEWPORT: [f64; 2] = [800., 600.];

struct Fixture {
    world: World,
    view: u32,
    race: u32,
    ghost: u32,
    local_actor: Entity,
    ghost_actor: Entity,
}

fn fixture() -> Fixture {
    let mut world = World::new();
    world.insert_resource(crate::simulation::Owner {
        generation: SESSION,
        active: true,
        ..Default::default()
    });
    world.init_resource::<crate::race_lifecycle::Sessions>();
    world.init_resource::<crate::race_modes::ModeOwners>();
    world.init_resource::<crate::views::Handles>();
    world.init_resource::<crate::views::Handles>();
    world.init_resource::<crate::gpu_publication::Queue>();
    core::in_world(&mut world, core::prepare);
    let race = crate::race_lifecycle::create(&mut world, SESSION, &[], true).unwrap();
    engine_frame::commit(&mut world, SESSION, race, true).unwrap();
    let ghost = replay_runtime::create(
        &mut world,
        2,
        &[
            0., 0., 0., 0., 10000., 0., 0., 0., 4., 1., 10., 20., 50., 10000., 0., 0., 0., 8192.,
        ],
        "",
    )
    .unwrap();
    let view = crate::views::create_view(&mut world).unwrap();
    world_scene::create(&mut world, view, SESSION, false).unwrap();
    for _ in 0..2 {
        world_scene::append_actor(
            &mut world,
            view,
            crate::actor_model::actor_component_tests::actor(),
        )
        .unwrap();
    }
    world_scene::participants(&mut world, view, &[1, ghost, 2], &[], "[]").unwrap();
    // A genuine local vehicle row exercises DrivingFxParams::sample in the
    // production schedule. Empty visual bindings keep this fixture CPU-only.
    world_scene::vehicle_sources(
        &mut world,
        view,
        r#"[{"actor":0,"pose":0,"root":0,"lamp":0,"tail":0,"lamps":[],"tails":[]}]"#,
    )
    .unwrap();
    let actors = world_scene::get_model(&world, view)
        .unwrap()
        .instance
        .actors
        .clone();
    let instance = world_scene::get_model_mut(&mut world, view)
        .unwrap()
        .instance;
    instance.race_enabled = true;
    instance.race_paused = true;
    instance.race_sampled = true;
    Fixture {
        world,
        view,
        race,
        ghost,
        local_actor: actors[0],
        ghost_actor: actors[1],
    }
}

fn sample_ghost(f: &mut Fixture, time: f64) {
    replay_runtime::command(&mut f.world, f.ghost, 0, &[time], "native").unwrap();
}

fn display(f: &mut Fixture, time: f64) {
    let mut sample = [0.; 55];
    sample[..15].copy_from_slice(&[
        time, 20., -30., 1., 0., 0., 0., 0., 1., 0., 1., 0., 1., 1., 1.,
    ]);
    sample[15..31].copy_from_slice(&[
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ]);
    sample[45..49].fill(0.5);
    sample[50] = 1.;
    sample[32] = 0.25;
    sample[51..55].copy_from_slice(&[-0.6, 4., 0., 40.]);
    let (actor, camera) = crate::race_sample::prepare(
        &sample,
        &[4., 5., 6., 0., 0., 0., 1., 60., 1., 101.],
        &VIEWPORT,
    )
    .unwrap();
    world_scene::set_actor_inputs(&mut f.world, f.view, &actor, &VIEWPORT).unwrap();
    world_scene::frame(&mut f.world, f.view, time, &camera).unwrap();
    let input = f.world.get::<Actor>(f.local_actor).unwrap().input;
    assert_eq!(
        (input[1], input[35]),
        (-0.6, 0.25),
        "rider input is not smoothed wheel steering"
    );
    assert_eq!(
        (input[42], input[43], input[44], input[46]),
        (0., 4., 40., 1.),
        "native vehicle animation consumes the archived presentation input"
    );
}

fn ghost_matrix(f: &Fixture) -> [f64; 16] {
    f.world.get::<Actor>(f.ghost_actor).unwrap().matrices[0]
}

fn physics(f: &mut Fixture) -> ([u64; 512], [u8; 36]) {
    let (numbers, flags) = crate::physics_observation::snapshot(&mut f.world).unwrap();
    (numbers.map(f64::to_bits), flags)
}

#[test]
fn archived_ghost_follows_history_while_ordinary_pause_keeps_its_last_frame() {
    let mut f = fixture();
    sample_ghost(&mut f, 100.);
    display(&mut f, 100.);
    let latest = ghost_matrix(&f);
    assert_eq!(&latest[12..15], &[1., 591., -2.]);

    sample_ghost(&mut f, 0.);
    world_scene::get_model_mut(&mut f.world, f.view)
        .unwrap()
        .instance
        .race_sampled = false;
    display(&mut f, 0.);
    assert_eq!(
        ghost_matrix(&f),
        latest,
        "ordinary pause must not sample a peer"
    );
    assert_eq!(
        &f.world.get::<Actor>(f.local_actor).unwrap().matrices[0][12..15],
        &[0., 20., -30.],
        "local archived pose remains a separate display input"
    );

    world_scene::get_model_mut(&mut f.world, f.view)
        .unwrap()
        .instance
        .race_sampled = true;
    display(&mut f, 0.);
    assert_eq!(&ghost_matrix(&f)[12..15], &[0., 590., 0.]);
    for time in [50., 50., 0., 100.] {
        sample_ghost(&mut f, time);
        display(&mut f, time);
        let pose = replay_runtime::actor_pose(&f.world, f.ghost).unwrap();
        assert_eq!(
            ghost_matrix(&f),
            world_scene::plain_ghost_matrix(pose.position, pose.basis)
        );
    }

    // View reset must remove hidden participant state and the old sample's
    // motion history before the same resident owner is used for a new seek.
    world_scene::command(&mut f.world, f.view, 4, 100, 2.).unwrap();
    display(&mut f, 100.);
    assert!(!f.world.get::<Actor>(f.ghost_actor).unwrap().visible[0]);
    world_scene::command(&mut f.world, f.view, 0, 0, 0.).unwrap();
    replay_runtime::command(&mut f.world, f.ghost, 1, &[], "").unwrap();
    sample_ghost(&mut f, 0.);
    display(&mut f, 0.);
    assert!(f.world.get::<Actor>(f.ghost_actor).unwrap().visible[0]);
    assert_eq!(&ghost_matrix(&f)[12..15], &[0., 590., 0.]);
    assert_eq!(
        world_scene::get_model(&f.world, f.view)
            .unwrap()
            .instance
            .actors,
        [f.local_actor, f.ghost_actor]
    );
    core::in_world(&mut f.world, core::reset);
}

#[test]
fn archived_sampling_leaves_simulation_and_pending_driving_events_unconsumed() {
    let mut f = fixture();
    core::in_world(&mut f.world, || {
        let mut flags = [0.; 35];
        for at in [22, 23, 25, 26, 32, 34] {
            flags[at] = 1.;
        }
        core::buffer(1, 1, 0, 0, flags.len(), Some(&flags)).unwrap();
        core::buffer(1, 0, 0, 92, 1, Some(&[9.])).unwrap();
    });
    let expected_physics = physics(&mut f);
    let expected_revision = engine_frame::revision(&f.world, SESSION, f.race).unwrap();
    for time in [100., 50., 50., 0., 100.] {
        sample_ghost(&mut f, time);
        display(&mut f, time);
        assert_eq!(
            physics(&mut f),
            expected_physics,
            "historical/repeated sampling must not acknowledge live landing/crash/audio"
        );
        assert_eq!(
            engine_frame::revision(&f.world, SESSION, f.race).unwrap(),
            expected_revision
        );
    }
    let stats: serde_json::Value =
        serde_json::from_str(&crate::engine_schedule::stats(&f.world)).unwrap();
    assert_eq!(stats["simulationRequests"], 0);
    assert_eq!(stats["completedSimulation"], 0);
    assert_eq!(stats["completedViews"], 5);
    assert_eq!(stats["phases"][0], 0);
    assert_eq!(stats["phases"][1], 0);
    assert_eq!(stats["phases"][2], 0);

    // Negative control: this same native vehicle consumer must acknowledge
    // those requests when the live View resumes. The fixture cannot pass just
    // because no consumer was installed or the real schedule did not execute.
    let instance = world_scene::get_model_mut(&mut f.world, f.view)
        .unwrap()
        .instance;
    instance.race_paused = false;
    instance.race_sampled = false;
    display(&mut f, 100.);
    let (numbers, flags) = physics(&mut f);
    assert_eq!(numbers, expected_physics.0);
    assert_eq!([flags[23], flags[26], flags[34]], [0; 3]);
    assert_eq!([flags[22], flags[25], flags[32]], [1; 3]);
    assert_eq!(
        engine_frame::revision(&f.world, SESSION, f.race).unwrap(),
        expected_revision
    );
    core::in_world(&mut f.world, core::reset);
}

#[test]
fn unfinished_live_preparation_keeps_requests_for_the_successful_retry() {
    let mut f = fixture();
    sample_ghost(&mut f, 100.);
    core::in_world(&mut f.world, || {
        let mut flags = [0.; 35];
        for at in [22, 23, 25, 26, 32, 34] {
            flags[at] = 1.;
        }
        core::buffer(1, 1, 0, 0, flags.len(), Some(&flags)).unwrap();
    });
    let expected = physics(&mut f);
    let revision = engine_frame::revision(&f.world, SESSION, f.race).unwrap();
    let instance = world_scene::get_model_mut(&mut f.world, f.view)
        .unwrap()
        .instance;
    instance.race_paused = false;
    instance.race_sampled = false;
    let identity = [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];
    let camera = crate::view_frame::ViewCamera {
        projection: identity,
        view: identity,
        world: identity,
        frustum: [1., 4. / 3., 1., 101.],
        occlusion: 0.,
    };
    // Run the real fallible vehicle stage, then abandon publication as a later
    // preparation failure would. It must not acknowledge the live requests.
    let mut parameters =
        bevy::ecs::system::SystemState::<world_scene::VehiclePreparation>::new(&mut f.world);
    parameters
        .get_mut(&mut f.world)
        .prepare(f.view, 100., &camera)
        .unwrap();
    parameters.apply(&mut f.world);
    assert_eq!(physics(&mut f), expected);
    assert_eq!(
        engine_frame::revision(&f.world, SESSION, f.race).unwrap(),
        revision
    );
    display(&mut f, 100.);
    let (_, flags) = physics(&mut f);
    assert_eq!([flags[23], flags[26], flags[34]], [0; 3]);
    assert_eq!([flags[22], flags[25], flags[32]], [1; 3]);
    assert_eq!(
        engine_frame::revision(&f.world, SESSION, f.race).unwrap(),
        revision
    );
    core::in_world(&mut f.world, core::reset);
}

#[test]
fn reset_and_paused_resize_use_the_restored_archived_native_camera() {
    let mut f = fixture();
    let source = [40., 50., 60., 0., 0., 0., 1., 63., 0.5, 250.];
    let archived = crate::race_sample::camera_projection(&source, &[4., 3.]).unwrap();
    world_scene::get_model_mut(&mut f.world, f.view)
        .unwrap()
        .instance
        .follow
        .camera = vec![9.; 53];
    world_scene::command(&mut f.world, f.view, 0, 25, 0.).unwrap();
    assert!(world_scene::get_model(&f.world, f.view)
        .unwrap()
        .instance
        .follow
        .camera
        .is_empty());
    crate::race_camera_frame::restore(
        world_scene::get_model_mut(&mut f.world, f.view)
            .unwrap()
            .instance,
        &archived,
        source[7],
    );
    let instance = world_scene::get_model(&f.world, f.view).unwrap().instance;
    for aspect in [4. / 3., 2., 0.6] {
        let follow =
            crate::actor_camera::refit_race_projection(&instance.follow.camera, aspect).unwrap();
        let orbit =
            crate::actor_camera::refit_race_projection(&instance.race_camera.previous, aspect)
                .unwrap();
        assert_eq!(
            crate::race_sample::camera_observation(&follow, instance.follow.vertical_fov).unwrap(),
            source
        );
        assert_eq!(
            crate::race_sample::camera_observation(&orbit, instance.race_camera.fov).unwrap(),
            source
        );
    }
    world_scene::command(&mut f.world, f.view, 0, 0, 0.).unwrap();
    let instance = world_scene::get_model(&f.world, f.view).unwrap().instance;
    assert!(instance.follow.camera.is_empty());
    assert!(instance.race_camera.previous.is_empty());
    core::in_world(&mut f.world, core::reset);
}

#[test]
fn desktop_exit_releases_live_views_before_reopening() {
    let mut f = fixture();
    crate::simulation::initialize(&mut f.world);
    sample_ghost(&mut f, 100.);
    display(&mut f, 100.);
    let foreign = SESSION + 1;
    assert!(crate::simulation::end(&mut f.world, foreign).is_err());
    assert!(world_scene::get_model(&f.world, f.view).is_some());
    crate::simulation::end(&mut f.world, SESSION).unwrap();
    assert!(world_scene::get_model(&f.world, f.view).is_none());
    assert!(engine_frame::revision(&f.world, SESSION, f.race).is_err());
    let next = crate::simulation::begin(&mut f.world).unwrap();
    assert_ne!(next, SESSION);
    crate::simulation::end(&mut f.world, next).unwrap();
}
