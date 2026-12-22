use super::*;
use crate::race_lifecycle::Lifecycle;
use crate::race_modes::LifecycleAction;
use crate::scenario_ai::ScenarioObservation;
use bevy::ecs::system::SystemState;
use bevy::prelude::World;
use openkart_simulation::app_runtime as core;
use openkart_simulation::race_driver::{Driver, DriverFrame};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;

const HAS_SIDEBAND: u32 = 1 << 1;

fn bare_driver(world: &mut World) -> Driver {
    core::in_world(world, || {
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
        Driver::new(&packet, 0, None).unwrap()
    })
}

fn rule_fixture(kind: &str, source: &str) -> (World, u32, u32, Entity) {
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
        life.clock.state[0] = 5.;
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
    let handle = crate::race_modes::create(&mut world, kind, source).unwrap();
    crate::race_lifecycle::closed::configure_rule(
        &mut world,
        7,
        race,
        &json!({
            "handle": handle,
            "config": {},
            "surfaces": [""],
            "deferAdmission": false
        })
        .to_string(),
    )
    .unwrap();
    crate::race_modes::invoke(
        &mut world,
        handle,
        &json!({
            "op": "info",
            "patch": {
                "phase": 2.,
                "countdownSubstate": 4.,
                "startAtMs": 0.,
                "finishAtMs": 0.,
                "finishElapsedMs": 0.
            }
        }),
    )
    .unwrap();
    (world, race, handle, entity)
}

fn rule_frame(world: &mut World, race: u32, request: u32, now: f64) -> (Vec<f64>, Option<String>) {
    let words =
        crate::engine_frame::advance_binary(world, 7, race, request, &[now, 0., 0.]).unwrap();
    let has = words[1] as u32 & HAS_SIDEBAND != 0;
    let sideband = crate::race_frame::take_sideband(world, 7, race).unwrap();
    assert_eq!(
        has,
        sideband.is_some(),
        "HAS_SIDEBAND flag must match pending sideband bytes"
    );
    (words, sideband)
}

fn rule_control(world: &mut World, race: u32, op: f64, now: f64) -> Vec<f64> {
    crate::engine_schedule::control_binary(world, 7, race, &[op, now, 0., now, 0.]).unwrap()
}

fn next_rule_frame(
    world: &mut World,
    race: u32,
    request: &mut u32,
    now: &mut f64,
) -> (Vec<f64>, Option<String>) {
    *request += 1;
    *now += 16.666;
    rule_frame(world, race, *request, *now)
}

/// Independent wire expectation built from the resident typed fields.
fn rule_wire(world: &mut World, entity: Entity, service_events: Value) -> String {
    let life = world.get_mut::<Lifecycle>(entity).unwrap();
    let rule = life.rule.as_ref().unwrap();
    serde_json::to_string(&json!({
        "state": rule.state.as_ref().map(StorySnapshot::wire),
        "actions": &rule.actions,
        "ai": &rule.scenario,
        "serviceEvents": service_events,
    }))
    .unwrap()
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
    let multi = core::in_world(&mut world, || {
        crate::race_multiplayer::Driving::new(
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
fn rule_sideband_omits_unchanged_frames_and_emits_every_change_and_one_shot() {
    let _guard = crate::race_frame::test_probe::exclusive();
    let (mut world, race, handle, entity) =
        rule_fixture("license-lifecycle", r#"{"examId":"00","timeLimit":600000}"#);
    crate::race_frame::test_probe::RULE_SERIALIZATIONS.store(0, Ordering::Relaxed);
    crate::race_frame::test_probe::RULE_VALUE_BUILDS.store(0, Ordering::Relaxed);
    let mut request = 0u32;
    let mut now = 1000.;
    let (_, first) = next_rule_frame(&mut world, race, &mut request, &mut now);
    let first = first.expect("first frame emits the rule sideband");
    assert_eq!(first, rule_wire(&mut world, entity, json!([])));
    let first_value: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(
        first_value.as_object().unwrap().len(),
        4,
        "rule sideband schema stays state/actions/ai/serviceEvents"
    );
    assert!(first_value["state"].is_object());
    assert_eq!(first_value["actions"], json!([]));
    assert_eq!(first_value["ai"], Value::Null);
    assert_eq!(first_value["serviceEvents"], json!([]));
    assert_eq!(
        crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed),
        1
    );
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        1
    );

    for _ in 0..4 {
        let (_, sideband) = next_rule_frame(&mut world, race, &mut request, &mut now);
        assert!(sideband.is_none(), "unchanged frame omits sideband");
        assert_eq!(
            crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed),
            1,
            "unchanged frame performs zero JSON serialization"
        );
        assert_eq!(
            crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
            1,
            "unchanged frame rebuilds no observation Value"
        );
    }

    // State changes re-emit the exact schema; the following frame omits again.
    crate::race_modes::invoke(
        &mut world,
        handle,
        &json!({"op": "info", "patch": {"passed": true}}),
    )
    .unwrap();
    let (_, changed) = next_rule_frame(&mut world, race, &mut request, &mut now);
    let changed = changed.expect("state change emits");
    assert_eq!(changed, rule_wire(&mut world, entity, json!([])));
    let changed: Value = serde_json::from_str(&changed).unwrap();
    assert_eq!(changed["state"]["passed"], json!(true));
    assert_eq!(
        crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed),
        2
    );
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        2
    );
    assert!(next_rule_frame(&mut world, race, &mut request, &mut now)
        .1
        .is_none());
    assert_eq!(
        crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed),
        2
    );
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        2
    );

    // One-shot rule actions always emit once and never emit a trailing empty list.
    let mut action = None;
    for _ in 0..200 {
        let (_, sideband) = next_rule_frame(&mut world, race, &mut request, &mut now);
        if let Some(sideband) = sideband {
            assert_eq!(sideband, rule_wire(&mut world, entity, json!([])));
            let value: Value = serde_json::from_str(&sideband).unwrap();
            if value["actions"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
            {
                action = Some(value);
                break;
            }
            panic!("unexpected state sideband before action: {value}");
        }
    }
    let action = action.expect("driver reset action emits");
    assert_eq!(action["actions"], json!([{"kind": "reset-kart"}]));
    assert_eq!(
        crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed),
        3
    );
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        3
    );
    assert!(next_rule_frame(&mut world, race, &mut request, &mut now)
        .1
        .is_none());
    assert_eq!(
        crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed),
        3
    );
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        3
    );

    // One-shot service events force emission with their exact wire payload.
    let event_wire = json!([serde_json::to_value(
        openkart_rules::story_item_authority::NativeItemEvent::test_fixture()
    )
    .unwrap()]);
    world
        .get_mut::<Lifecycle>(entity)
        .unwrap()
        .rule
        .as_mut()
        .unwrap()
        .service_events
        .push(openkart_rules::story_item_authority::NativeItemEvent::test_fixture());
    let (_, service) = next_rule_frame(&mut world, race, &mut request, &mut now);
    let service = service.expect("service event emits");
    assert_eq!(service, rule_wire(&mut world, entity, event_wire));
    let service: Value = serde_json::from_str(&service).unwrap();
    assert_eq!(service["serviceEvents"].as_array().unwrap().len(), 1);
    assert_eq!(service["serviceEvents"][0]["type"], json!("p872-item"));
    assert_eq!(service["serviceEvents"][0]["slots"], json!([7]));
    assert_eq!(
        crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed),
        4
    );
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        4
    );
    assert!(next_rule_frame(&mut world, race, &mut request, &mut now)
        .1
        .is_none());
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        4
    );

    // Non-empty resident scenario observations emit on change and omit when stable.
    {
        let mut life = world.get_mut::<Lifecycle>(entity).unwrap();
        let mut scenario = ScenarioObservation::test_fixture();
        scenario.speed = 12.;
        life.rule.as_mut().unwrap().scenario = Some(vec![scenario]);
    }
    let (_, scenario) = next_rule_frame(&mut world, race, &mut request, &mut now);
    let scenario = scenario.expect("scenario emits");
    assert_eq!(scenario, rule_wire(&mut world, entity, json!([])));
    let scenario: Value = serde_json::from_str(&scenario).unwrap();
    assert_eq!(scenario["ai"].as_array().unwrap().len(), 1);
    assert_eq!(scenario["ai"][0]["speed"], json!(12.));
    assert_eq!(
        crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed),
        5
    );
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        5
    );
    assert!(next_rule_frame(&mut world, race, &mut request, &mut now)
        .1
        .is_none());
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        5
    );
    world
        .get_mut::<Lifecycle>(entity)
        .unwrap()
        .rule
        .as_mut()
        .unwrap()
        .scenario
        .as_mut()
        .unwrap()[0]
        .position
        .x = 9.;
    let (_, moved) = next_rule_frame(&mut world, race, &mut request, &mut now);
    let moved = moved.expect("scenario change emits");
    assert_eq!(moved, rule_wire(&mut world, entity, json!([])));
    let moved: Value = serde_json::from_str(&moved).unwrap();
    assert_eq!(moved["ai"][0]["position"]["x"], json!(9.));
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        6
    );
    assert!(next_rule_frame(&mut world, race, &mut request, &mut now)
        .1
        .is_none());
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        6
    );
}

#[test]
fn rule_sideband_reset_and_discontinuity_force_fresh_emission() {
    let _guard = crate::race_frame::test_probe::exclusive();
    let (mut world, race, _handle, entity) =
        rule_fixture("license-lifecycle", r#"{"examId":"00","timeLimit":600000}"#);
    crate::race_frame::test_probe::RULE_SERIALIZATIONS.store(0, Ordering::Relaxed);
    crate::race_frame::test_probe::RULE_VALUE_BUILDS.store(0, Ordering::Relaxed);
    let mut request = 0u32;
    let mut now = 1000.;
    let (_, first) = next_rule_frame(&mut world, race, &mut request, &mut now);
    let first = first.unwrap();
    assert_eq!(first, rule_wire(&mut world, entity, json!([])));
    assert!(next_rule_frame(&mut world, race, &mut request, &mut now)
        .1
        .is_none());
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        1
    );
    let before = crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed);
    let before_builds = crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed);

    // Explicit Reset control invalidates the cached payload even if its JSON
    // matches the previous emission byte for byte.
    let control_at = now;
    let control_words = rule_control(&mut world, race, 2., control_at);
    assert_ne!(control_words[1] as u32 & HAS_SIDEBAND, 0);
    let reset_sideband = crate::race_frame::take_sideband(&mut world, 7, race)
        .unwrap()
        .expect("reset control emits fresh sideband");
    assert_eq!(reset_sideband, rule_wire(&mut world, entity, json!([])));
    let reset_value: Value = serde_json::from_str(&reset_sideband).unwrap();
    let first_value: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(reset_value["state"]["phase"], first_value["state"]["phase"]);
    assert_eq!(
        crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed),
        before + 1
    );
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        before_builds + 1
    );
    let after_reset = crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed);
    let after_reset_builds =
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed);
    assert!(next_rule_frame(&mut world, race, &mut request, &mut now)
        .1
        .is_none());
    assert_eq!(
        crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed),
        after_reset
    );
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        after_reset_builds
    );

    // A discontinuity (restart/rewind generation) forces emission even when
    // the stored state is unchanged.
    crate::engine_frame::discontinuity(&mut world, 7, race).unwrap();
    let (_, rewound) = next_rule_frame(&mut world, race, &mut request, &mut now);
    let rewound = rewound.expect("generation change invalidates cached sideband");
    assert_eq!(rewound, rule_wire(&mut world, entity, json!([])));
    assert_eq!(
        crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed),
        after_reset + 1
    );
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        after_reset_builds + 1
    );
    assert!(next_rule_frame(&mut world, race, &mut request, &mut now)
        .1
        .is_none());
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        after_reset_builds + 1
    );

    // Restart control emits its own fresh snapshot and increments generation.
    let generation = crate::engine_frame::revision(&world, 7, race)
        .unwrap()
        .generation;
    let restart_at = now;
    let restart_words = rule_control(&mut world, race, 3., restart_at);
    assert_ne!(restart_words[1] as u32 & HAS_SIDEBAND, 0);
    assert!(crate::race_frame::take_sideband(&mut world, 7, race)
        .unwrap()
        .is_some());
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        after_reset_builds + 2
    );
    assert_eq!(
        crate::engine_frame::revision(&world, 7, race)
            .unwrap()
            .generation,
        generation + 1
    );
}

#[test]
fn rule_sideband_cache_matches_direct_observation_wire_without_rebuild() {
    let _guard = crate::race_frame::test_probe::exclusive();
    let (mut world, race, handle, entity) =
        rule_fixture("license-lifecycle", r#"{"examId":"00","timeLimit":600000}"#);
    crate::race_frame::test_probe::RULE_SERIALIZATIONS.store(0, Ordering::Relaxed);
    crate::race_frame::test_probe::RULE_VALUE_BUILDS.store(0, Ordering::Relaxed);
    let mut request = 0u32;
    let mut now = 1000.;
    let (_, first) = next_rule_frame(&mut world, race, &mut request, &mut now);
    let first = first.expect("first frame emits sideband");
    assert_eq!(first, rule_wire(&mut world, entity, json!([])));
    assert_eq!(
        crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed),
        1
    );
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        1
    );

    // The eager compatibility reader still produces byte-identical wire JSON.
    let direct = rule_observation(&mut world, 7, race).expect("rule observation remains available");
    assert_eq!(serde_json::to_string(&direct).unwrap(), first);

    // Steady frames neither rebuild the Value nor serialize it.
    for _ in 0..3 {
        assert!(next_rule_frame(&mut world, race, &mut request, &mut now)
            .1
            .is_none());
    }
    assert_eq!(
        crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed),
        1
    );
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        1
    );

    // A typed state change rebuilds once and emits the exact wire payload.
    crate::race_modes::invoke(
        &mut world,
        handle,
        &json!({"op": "info", "patch": {"passed": true}}),
    )
    .unwrap();
    let (_, changed) = next_rule_frame(&mut world, race, &mut request, &mut now);
    let changed = changed.expect("state change emits sideband");
    assert_eq!(changed, rule_wire(&mut world, entity, json!([])));
    assert_eq!(
        crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed),
        2
    );
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        2
    );

    // One-shot service events rebuild immediately and keep the exact schema.
    let event_wire = json!([serde_json::to_value(
        openkart_rules::story_item_authority::NativeItemEvent::test_fixture()
    )
    .unwrap()]);
    world
        .get_mut::<Lifecycle>(entity)
        .unwrap()
        .rule
        .as_mut()
        .unwrap()
        .service_events
        .push(openkart_rules::story_item_authority::NativeItemEvent::test_fixture());
    let (_, event) = next_rule_frame(&mut world, race, &mut request, &mut now);
    let event = event.expect("service event emits sideband");
    assert_eq!(event, rule_wire(&mut world, entity, event_wire));
    let event: Value = serde_json::from_str(&event).unwrap();
    assert_eq!(
        event["serviceEvents"][0]["type"],
        json!("p872-item"),
        "ABI46 service event wire stays unchanged"
    );
    assert_eq!(
        crate::race_frame::test_probe::RULE_SERIALIZATIONS.load(Ordering::Relaxed),
        3
    );
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        3
    );
    assert!(next_rule_frame(&mut world, race, &mut request, &mut now)
        .1
        .is_none());
    assert_eq!(
        crate::race_frame::test_probe::RULE_VALUE_BUILDS.load(Ordering::Relaxed),
        3
    );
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
    let (mut world, race, ..) =
        rule_fixture("license-lifecycle", r#"{"examId":"00","timeLimit":600000}"#);
    rule_frame(&mut world, race, 1, 1016.);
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
fn scripted_verdict_and_restart_are_published_on_the_race_field() {
    use super::super::grid::RaceField;
    let _guard = crate::race_frame::test_probe::exclusive();
    let (mut world, race, _, _) =
        rule_fixture("license-lifecycle", r#"{"examId":"00","timeLimit":1}"#);
    // The clock is already beyond the lesson deadline. No finish gate exists
    // in this fixture. A rule can end without inventing a crossing or rank.
    rule_frame(&mut world, race, 1, 1_000.);
    let frames = RaceField::snapshot(&world, 7, race).unwrap();
    assert_eq!(frames.len(), 1);
    assert!(frames[0].finish_ms.is_some(), "{:?}", frames[0]);
    rule_control(&mut world, race, 3., 1_001.);
    let frames = RaceField::snapshot(&world, 7, race).unwrap();
    assert_eq!(frames, [crate::RolloutFrame::default()]);
}
