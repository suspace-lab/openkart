use super::*;

#[test]
fn multiplayer_lifecycle_applies_start_offset_authoritative_finish_and_reset() {
    let mut life = Lifecycle {
        last_announced_lap: 1,
        ..Default::default()
    };
    let start =
        LifecycleCommand::from_wire(&json!({"op":"timing","kind":1,"atMs":1000,"offset":20}))
            .unwrap();
    assert!(life.apply(start).unwrap().is_empty());
    assert_eq!((life.state, life.start_at_ms), (1, 980));

    // A short start time wraps the first countdown threshold.
    assert!(life
        .apply(LifecycleCommand::Update {
            time: 1080,
            progress: 1.,
            total: 2.,
            result_roster_ready: false,
        })
        .unwrap()
        .is_empty());
    assert_eq!((life.state, life.countdown_step), (1, 0));

    let actions = life
        .apply(LifecycleCommand::Authoritative { elapsed_ms: 520. })
        .unwrap();
    assert!(matches!(
        actions.as_slice(),
        [
            LifecycleAction::AuthoritativeFinish {
                elapsed_ms: 520.,
                ..
            },
            LifecycleAction::SwitchSurroundCamera,
        ]
    ));
    assert_eq!((life.state, life.finished_elapsed_ms), (3, 520));
    assert!(life.apply(LifecycleCommand::Reset).unwrap().is_empty());
    assert_eq!(
        (
            life.state,
            life.start_at_ms,
            life.finished_elapsed_ms,
            life.last_announced_lap
        ),
        (0, 0, 0, 1)
    );
}

#[test]
fn failed_coin_command_preserves_collection_and_owner() {
    let mut world = World::new();
    let coins = create(
        &mut world,
        "license-coins",
        r#"{"positions":[[0,0,0]],"radius":2,"eatenLifeMs":100}"#,
    )
    .unwrap();
    let stage = |stage| json!({"op":"diagnostic-hook","stage":stage,"phase":2,"position":[0,0,0]});
    invoke(&mut world, coins, &stage(4)).unwrap();
    invoke(&mut world, coins, &stage(3)).unwrap();
    assert_eq!(
        invoke(&mut world, coins, &stage(99))
            .unwrap_err()
            .to_string(),
        "Invalid coin coordinator phase"
    );
    let (_, flags) = invoke(&mut world, coins, &json!({"op":"flags"})).unwrap();
    assert_eq!(flags, json!({"used":[true]}));
    assert_eq!(world.resource::<ModeOwners>().states.len(), 1);
}

#[test]
fn multiplayer_lifecycle_keeps_deferred_action_order_and_host_clock() {
    let mut life = Lifecycle {
        state: 1,
        start_at_ms: 6000,
        countdown_step: 1,
        ..Default::default()
    };
    let update = |time| LifecycleCommand::Update {
        time,
        progress: 1.,
        total: 3.,
        result_roster_ready: false,
    };
    let mut actions = life.apply(update(3000)).unwrap();
    assert!(life
        .apply(LifecycleCommand::Timing {
            time: 6250,
            signal: TimingSignal::Finish,
            finish_window_active: true,
        })
        .unwrap()
        .is_empty());
    life.apply(update(4000)).unwrap();
    life.apply(update(5000)).unwrap();
    actions.extend(life.apply(update(6000)).unwrap());
    assert_eq!(
        json!(actions),
        json!([
            {"kind":"start-effect","atMs":3000},
            {"kind":"switch-drive-camera"},
            {"kind":"countdown","step":1},
            {"kind":"release-race","startAtMs":6000},
            {"kind":"count-go"},
            {"kind":"finish-effect","atMs":6250},
        ])
    );
    for action in &mut actions {
        action.use_host_clock(12500.);
    }
    assert_eq!(
        json!(actions),
        json!([
            {"kind":"start-effect","atMs":15500.},
            {"kind":"switch-drive-camera"},
            {"kind":"countdown","step":1},
            {"kind":"release-race","startAtMs":18500.},
            {"kind":"count-go"},
            {"kind":"finish-effect","atMs":18750.},
        ])
    );
}

#[test]
fn race_release_revokes_bound_consumers_but_preserves_unrelated_shared_modes() {
    let mut world = World::new();
    world.init_resource::<crate::race_lifecycle::Sessions>();
    world.insert_resource(crate::simulation::Owner {
        generation: 7,
        active: true,
        ..Default::default()
    });
    let race = crate::race_lifecycle::create(&mut world, 7, &[], true).unwrap();
    let bound = create(&mut world, "warp", "{}").unwrap();
    let shared = create(&mut world, "warp", "{}").unwrap();
    bind_driving_aliases(&mut world, 7, race, &json!({"warp": bound})).unwrap();
    let consumer = bound_entity(&world, bound);
    assert!(consumer_is_live(&world, consumer, 7, race));
    assert_eq!(world.query::<&BoundConsumer>().iter(&world).count(), 1);
    crate::race_lifecycle::command(&mut world, 7, race, 9, &[]).unwrap();
    assert!(!consumer_is_live(&world, consumer, 7, race));
    assert!(world.resource::<ModeOwners>().states.get(&bound).is_none());
    assert!(matches!(
        world.resource::<ModeOwners>().states.get(&shared),
        Some(Mode::Warp(_))
    ));
    assert_eq!(world.query::<&BoundConsumer>().iter(&world).count(), 0);
    drop_owner(&mut world, bound);
    drop_owner(&mut world, shared);
}

#[test]
fn consumer_records_the_exact_generational_owner_entity() {
    let mut world = World::new();
    world.init_resource::<crate::race_lifecycle::Sessions>();
    world.insert_resource(crate::simulation::Owner {
        generation: 7,
        active: true,
        ..Default::default()
    });
    let race = crate::race_lifecycle::create(&mut world, 7, &[], true).unwrap();
    let bound = create(&mut world, "warp", "{}").unwrap();
    bind_driving_aliases(&mut world, 7, race, &json!({"warp": bound})).unwrap();
    let consumer = bound_entity(&world, bound);
    let entity = crate::race_lifecycle::race_entity(&world, 7, race).unwrap();
    world.despawn(entity);
    assert!(!consumer_is_live(&world, consumer, 7, race));
    release_race(&mut world, 7, race);
    assert_eq!(world.query::<&BoundConsumer>().iter(&world).count(), 0);
}

fn bound_entity(world: &World, handle: u32) -> Entity {
    let Mode::Bound { consumer, .. } = world.resource::<ModeOwners>().states[&handle] else {
        panic!("expected bound consumer");
    };
    consumer
}

#[test]
fn race_release_revokes_handle_when_consumer_has_already_despawned() {
    let mut world = World::new();
    world.init_resource::<crate::race_lifecycle::Sessions>();
    world.insert_resource(crate::simulation::Owner {
        generation: 7,
        active: true,
        ..Default::default()
    });
    let race = crate::race_lifecycle::create(&mut world, 7, &[], true).unwrap();
    let bound = create(&mut world, "warp", "{}").unwrap();
    bind_driving_aliases(&mut world, 7, race, &json!({"warp": bound})).unwrap();
    let consumer = bound_entity(&world, bound);
    world.despawn(consumer);
    assert!(!consumer_is_live(&world, consumer, 7, race));
    release_race(&mut world, 7, race);
    assert!(!world.resource::<ModeOwners>().states.contains_key(&bound));
}
