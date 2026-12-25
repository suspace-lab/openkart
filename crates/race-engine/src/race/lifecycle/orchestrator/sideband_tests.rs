use crate::race_lifecycle::Lifecycle;
use crate::race_modes::LifecycleAction;
use bevy::ecs::system::SystemState;
use bevy::prelude::Entity;
use bevy::prelude::World;
use openkart_simulation::app_runtime as core;
use openkart_simulation::race_driver::{Driver, DriverFrame};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;

const HAS_SIDEBAND: u32 = 1 << 1;

fn bare_driver(world: &mut World) -> Driver {
    let packet = core::in_world(world, || {
        core::prepare();
        assert_eq!(
            core::batch(&[1, 46, 51], &[1., 1., 1., 1., 0., 1., 2., 0., 0., 0., 0.]).unwrap(),
            [0.; 3]
        );
        let floor = [
            -100., 0., -100., -100., 0., 300., 300., 0., -100., 0., 1., 0.,
        ];
        core::buffer(0, 0, 0, 0, floor.len(), Some(&floor)).unwrap();
        assert_eq!(core::batch(&[43], &[]).unwrap(), [0.]);
        let section = [1000., 0., 2., 0., 0., 0., 0., 0.];
        let route = [
            0., 0., 0., 0., 0., 1., 0., 1., 0., 0., 0., 1000., 0., 0., 1., 0., 1., 0.,
        ];
        core::buffer(3, 0, 0, 0, section.len(), Some(&section)).unwrap();
        core::buffer(3, 1, 0, 0, route.len(), Some(&route)).unwrap();
        let mut kart = [0.; 512];
        kart[..18].copy_from_slice(&[
            0., 0.45, 0., 0., 0., 25., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 1., 0.,
        ]);
        for (offset, value) in [
            (88, 9.8),
            (119, 1.),
            (230, 10000.),
            (256, 100.),
            (257, 0.5),
            (258, 0.7),
            (282, 10.),
            (283, 60.),
            (284, 1.),
            (285, 1.),
            (288, 1.),
            (292, 1000.),
            (308, 2.),
            (341, 1000.),
        ] {
            kart[offset] = value;
        }
        core::buffer(1, 0, 0, 0, kart.len(), Some(&kart)).unwrap();
        let mut packet = [0.; 38];
        packet[6..10].copy_from_slice(&[1., 1., 1., 0.5]);
        packet[18..21].fill(1.);
        packet[23..26].fill(1.);
        packet
    });
    core::with_kernel(world, |kernel| Driver::new_with(kernel, &packet, 0, None)).unwrap()
}

fn solo_fixture() -> (World, u32, Entity) {
    let mut world = World::new();
    world.init_resource::<crate::race_lifecycle::Sessions>();
    world.insert_resource(crate::simulation::Owner {
        generation: 7,
        active: true,
        ..Default::default()
    });
    let driver = bare_driver(&mut world);
    let race = crate::race_lifecycle::create(&mut world, 7, &[], true).unwrap();
    let entity = crate::race_lifecycle::race_entity(&world, 7, race).unwrap();
    {
        let mut life = world.get_mut::<Lifecycle>(entity).unwrap();
        life.driver = Some(driver);
        life.clock.state[0] = 2.;
    }
    crate::race_frame::configure(
        &mut world,
        7,
        race,
        r#"{"slotCount":2,"bodyScale":1,"surfaces":[""]}"#,
    )
    .unwrap();
    crate::race_lifecycle::closed::configure_capabilities(
        &mut world,
        7,
        race,
        r#"{"surfaces":[""],"events":[],"movingRoadId":null,"railCaptureDistance":null}"#,
    )
    .unwrap();
    (world, race, entity)
}

fn multiplayer_fixture() -> (World, u32, Entity) {
    let mut world = World::new();
    world.init_resource::<crate::race_lifecycle::Sessions>();
    world.insert_resource(crate::simulation::Owner {
        generation: 7,
        active: true,
        ..Default::default()
    });
    let driver = bare_driver(&mut world);
    let multi = core::with_kernel(&mut world, |kernel| {
        crate::race_multiplayer::Driving::new_with(
            kernel,
            driver,
            &json!({"capabilities":{"surfaces":[""],"events":[],"movingRoadId":null,"railCaptureDistance":null}}),
        )
    })
    .unwrap();
    let race = crate::race_lifecycle::create(&mut world, 7, &[], true).unwrap();
    let entity = crate::race_lifecycle::race_entity(&world, 7, race).unwrap();
    {
        let mut life = world.get_mut::<Lifecycle>(entity).unwrap();
        life.multiplayer = Some(multi);
        life.clock.state[0] = 5.;
    }
    crate::race_frame::configure(
        &mut world,
        7,
        race,
        r#"{"slotCount":2,"bodyScale":1,"surfaces":[""]}"#,
    )
    .unwrap();
    (world, race, entity)
}

fn multiplayer_frame(world: &mut World, race: u32, request: u32, now: f64) -> Option<String> {
    let words =
        crate::engine_frame::advance_multiplayer_binary(world, 7, race, request, &[now, 0., 0.])
            .unwrap();
    let has = words[1] as u32 & HAS_SIDEBAND != 0;
    let sideband = crate::race_frame::take_sideband(world, 7, race).unwrap();
    assert_eq!(has, sideband.is_some());
    sideband
}

fn next_multiplayer_frame(
    world: &mut World,
    race: u32,
    request: &mut u32,
    now: &mut f64,
) -> Option<String> {
    *request += 1;
    *now += 16.666;
    multiplayer_frame(world, race, *request, *now)
}

#[test]
fn multiplayer_sideband_first_frame_and_unchanged_frames_are_gated() {
    let _guard = crate::race_frame::test_probe::exclusive();
    let (mut world, race, _entity) = multiplayer_fixture();
    crate::race_frame::test_probe::MULTIPLAYER_SERIALIZATIONS.store(0, Ordering::Relaxed);
    let mut request = 0u32;
    let mut now = 1000.;
    let first = next_multiplayer_frame(&mut world, race, &mut request, &mut now)
        .expect("first multiplayer frame emits sideband");
    let first_value: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(
        first_value.as_object().unwrap().len(),
        3,
        "multiplayer sideband schema stays mode/actions/result"
    );
    assert!(first_value["mode"].is_object());
    assert_eq!(first_value["actions"], json!([]));
    assert_eq!(
        crate::race_frame::test_probe::MULTIPLAYER_SERIALIZATIONS.load(Ordering::Relaxed),
        1
    );
    for _ in 0..8 {
        assert!(next_multiplayer_frame(&mut world, race, &mut request, &mut now).is_none());
        assert_eq!(
            crate::race_frame::test_probe::MULTIPLAYER_SERIALIZATIONS.load(Ordering::Relaxed),
            1
        );
    }
}

#[test]
fn multiplayer_sideband_emits_exact_payload_for_actions_result_mode_and_reset() {
    let _guard = crate::race_frame::test_probe::exclusive();
    let (mut world, race, _entity) = multiplayer_fixture();
    let frame: DriverFrame =
        crate::race_lifecycle::closed::with_driver(&mut world, 7, race, |driver| {
            driver.read_frame()
        })
        .unwrap();
    let reply = |mode: Value, actions: Vec<LifecycleAction>, result: Value| {
        crate::race_lifecycle::closed::MultiplayerReply {
            mode,
            actions,
            driver: frame.clone(),
            input: vec![0.; 24],
            result,
        }
    };
    let mode = |tag: &str| json!({"tag": tag, "lifecycle": {"phase": 2}, "warp": {"phase": 0}});
    crate::race_frame::test_probe::MULTIPLAYER_SERIALIZATIONS.store(0, Ordering::Relaxed);
    let observe = |world: &mut World, reply: crate::race_lifecycle::closed::MultiplayerReply| {
        crate::race_frame::initialize_observation(world);
        let mut state = SystemState::<crate::race_frame::ObservationParams>::new(world);
        let mut params = state.get_mut(world);
        let words = params
            .observe_multiplayer_binary(7, race, reply, 1000.)
            .unwrap();
        drop(params);
        state.apply(world);
        let has = words[1] as u32 & HAS_SIDEBAND != 0;
        let sideband = crate::race_frame::take_sideband(world, 7, race).unwrap();
        assert_eq!(has, sideband.is_some());
        sideband
    };

    let first = observe(&mut world, reply(mode("a"), vec![], Value::Null));
    let first = first.expect("first observation emits");
    assert_eq!(
        crate::race_frame::test_probe::MULTIPLAYER_SERIALIZATIONS.load(Ordering::Relaxed),
        1
    );
    assert!(observe(&mut world, reply(mode("a"), vec![], Value::Null)).is_none());
    assert_eq!(
        crate::race_frame::test_probe::MULTIPLAYER_SERIALIZATIONS.load(Ordering::Relaxed),
        1
    );

    // One-shot actions force emission without serializing a trailing empty list.
    let action = observe(
        &mut world,
        reply(mode("a"), vec![LifecycleAction::CountGo], Value::Null),
    )
    .expect("actions emit");
    let action: Value = serde_json::from_str(&action).unwrap();
    assert_eq!(action["actions"], json!([{"kind":"count-go"}]));
    assert_eq!(
        crate::race_frame::test_probe::MULTIPLAYER_SERIALIZATIONS.load(Ordering::Relaxed),
        2
    );
    assert!(observe(&mut world, reply(mode("a"), vec![], Value::Null)).is_none());
    assert_eq!(
        crate::race_frame::test_probe::MULTIPLAYER_SERIALIZATIONS.load(Ordering::Relaxed),
        2
    );

    // Result and mode changes emit exact payloads; repeats omit again.
    let result = observe(&mut world, reply(mode("a"), vec![], json!({"crashes": 1})))
        .expect("result change emits");
    let result: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(result["result"], json!({"crashes": 1}));
    assert!(observe(&mut world, reply(mode("a"), vec![], json!({"crashes": 1}))).is_none());
    let changed = observe(&mut world, reply(mode("b"), vec![], json!({"crashes": 1})))
        .expect("mode change emits");
    let changed: Value = serde_json::from_str(&changed).unwrap();
    assert_eq!(changed["mode"]["tag"], json!("b"));
    assert_eq!(changed["result"], json!({"crashes": 1}));
    assert!(observe(&mut world, reply(mode("b"), vec![], json!({"crashes": 1}))).is_none());
    assert_eq!(
        crate::race_frame::test_probe::MULTIPLAYER_SERIALIZATIONS.load(Ordering::Relaxed),
        4
    );

    // Reset invalidation emits fresh bytes even for identical mode/result.
    crate::race_frame::invalidate_sideband(&mut world, 7, race);
    let reset = observe(&mut world, reply(mode("b"), vec![], json!({"crashes": 1})))
        .expect("reset emits fresh sideband");
    let reset_value: Value = serde_json::from_str(&reset).unwrap();
    assert_eq!(reset_value["mode"]["tag"], json!("b"));
    assert_eq!(
        crate::race_frame::test_probe::MULTIPLAYER_SERIALIZATIONS.load(Ordering::Relaxed),
        5
    );
    assert!(observe(&mut world, reply(mode("b"), vec![], json!({"crashes": 1}))).is_none());

    // Generation discontinuity (restart/rewind) also invalidates.
    crate::engine_frame::discontinuity(&mut world, 7, race).unwrap();
    assert!(observe(&mut world, reply(mode("b"), vec![], json!({"crashes": 1}))).is_some());
    assert_eq!(
        crate::race_frame::test_probe::MULTIPLAYER_SERIALIZATIONS.load(Ordering::Relaxed),
        6
    );
    let _ = first;
}

#[cfg(feature = "desktop")]
#[test]
fn failed_view_preserves_committed_frame_and_single_delivery_ack() {
    use crate::{engine_frame, engine_schedule, race_frame};
    let _guard = race_frame::test_probe::exclusive();
    let (mut world, race, _) = solo_fixture();
    let words = engine_frame::advance_binary(&mut world, 7, race, 1, &[1016., 0., 0.]).unwrap();
    assert_eq!(words[1] as u32 & HAS_SIDEBAND, 0);
    assert!(race_frame::take_sideband(&mut world, 7, race)
        .unwrap()
        .is_none());
    let rev = engine_frame::revision(&world, 7, race).unwrap();
    world.init_resource::<crate::views::Handles>();
    assert!(engine_schedule::prepare_view(&mut world, 1, 0., &[]).is_err());
    assert!(engine_frame::advance_binary(&mut world, 7, race, 1, &[1016., 0., 0.]).is_err());
    assert_eq!(engine_frame::revision(&world, 7, race).unwrap(), rev);
    for expected in [true, false] {
        assert_eq!(
            race_frame::acknowledge(&mut world, 7, race, rev.generation, rev.simulation, true),
            expected
        );
    }
    engine_frame::present(&mut world, 7, race, rev).unwrap();
    assert!(engine_frame::present(&mut world, 7, race, rev).is_err());
    let stats: Value = serde_json::from_str(&engine_schedule::stats(&world)).unwrap();
    assert_eq!(stats["simulationRequests"], 1);
    assert_eq!(stats["completedSimulation"], 1);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn solo_clock_cannot_publish_a_finish_without_a_gate() {
    use crate::race_lifecycle::closed::grid::RaceField;
    let (mut world, race, entity) = solo_fixture();
    let mut life = world.get_mut::<Lifecycle>(entity).unwrap();
    life.clock.state[0] = 3.;
    life.clock.state[3] = 900.;
    life.clock.state[4] = 800.;
    drop(life);
    let err =
        crate::engine_frame::advance_binary(&mut world, 7, race, 1, &[1000., 0., 0.]).unwrap_err();
    assert_eq!(err.to_string(), "Finish without an accepted gate");
    assert_eq!(
        RaceField::snapshot(&world, 7, race).unwrap()[0].finish_ms,
        None
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn solo_restart_clears_the_published_race_field() {
    use crate::race_lifecycle::closed::grid::RaceField;
    let (mut world, race, _) = solo_fixture();
    crate::engine_frame::advance_binary(&mut world, 7, race, 1, &[1000., 0., 0.]).unwrap();
    let frames = RaceField::snapshot(&world, 7, race).unwrap();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].phase, 2);
    assert_eq!(frames[0].finish_ms, None);
    crate::engine_schedule::control_binary(&mut world, 7, race, &[3., 1001., 0., 1001., 0.])
        .unwrap();
    let frames = RaceField::snapshot(&world, 7, race).unwrap();
    assert_eq!(frames, [crate::RolloutFrame::default()]);
}
