use super::*;

fn world() -> World {
    let mut world = World::new();
    world.init_resource::<Sessions>();
    world.insert_resource(crate::simulation::Owner {
        generation: 7,
        active: true,
        ..Default::default()
    });
    world
}
#[test]
fn driving_claim_precedes_bootstrap_and_releases_with_its_race() {
    let mut world = world();
    let first = create(&mut world, 7, &[], true).unwrap();
    let second = create(&mut world, 7, &[], true).unwrap();
    let preview = world.spawn_empty().id();
    claim_driving(&mut world, 7, first).unwrap();
    claim_driving(&mut world, 7, first).unwrap(); // Retry before configure.
    assert_eq!(
        claim_driving(&mut world, 7, second),
        Err("Simulation already has a driving owner")
    );
    assert_eq!(
        claim_driving(&mut world, 8, second),
        Err("Stale simulation session")
    );
    command(&mut world, 7, first, 9, &[]).unwrap();
    claim_driving(&mut world, 7, second).unwrap();
    assert!(world.get_entity(preview).is_ok());
}

#[test]
fn configured_driver_cannot_be_replaced_or_shared_by_another_race() {
    let mut world = world();
    core::in_world(&mut world, || {
        core::prepare();
        core::batch(&[51], &[1., 2., 0., 0., 0., 0.]).unwrap();
    });
    let first = create(&mut world, 7, &[], true).unwrap();
    let second = create(&mut world, 7, &[], true).unwrap();
    closed::configure(&mut world, 7, first, &[0.; 43]).unwrap();
    let before = crate::physics_observation::snapshot(&mut world).unwrap();
    assert_eq!(
        claim_driving(&mut world, 7, first),
        Err("Native race already configured")
    );
    assert_eq!(
        claim_driving(&mut world, 7, second),
        Err("Simulation already has a driving owner")
    );
    assert_eq!(
        crate::physics_observation::snapshot(&mut world).unwrap(),
        before
    );
    command(&mut world, 7, first, 9, &[]).unwrap();
    closed::configure(&mut world, 7, second, &[0.; 43]).unwrap();
    command(&mut world, 7, second, 9, &[]).unwrap();
    core::in_world(&mut world, core::reset);
}
#[test]
fn lifecycle_is_one_authoritative_component_and_abi_handles_do_not_recycle() {
    let mut world = world();
    let race = create(&mut world, 7, &[], true).unwrap();
    let entity = race_entity(&world, 7, race).unwrap();
    assert_eq!(
        world
            .query::<(&RaceIdentity, &Lifecycle)>()
            .iter(&world)
            .count(),
        1
    );
    command(&mut world, 7, race, 2, &[0., 0., 1., 2., 2.]).unwrap();
    assert_eq!(read(&world, 7, race).unwrap().state[0], 1.);
    assert!(read(&world, 8, race).is_none());
    command(&mut world, 7, race, 9, &[]).unwrap();
    assert!(world.get::<RaceIdentity>(entity).is_none());
    assert!(read(&world, 7, race).is_none());
    let newer = create(&mut world, 7, &[], true).unwrap();
    assert!(newer > race);
    assert_ne!(race_entity(&world, 7, newer), Some(entity));
    clear(&mut world);
    assert_eq!(world.query::<&Lifecycle>().iter(&world).count(), 0);
}
#[test]
fn exclusive_core_scope_preserves_identity_and_restores_component_after_error() {
    let mut world = world();
    let race = create(&mut world, 7, &[], true).unwrap();
    let entity = race_entity(&world, 7, race).unwrap();
    let result: Result<(), RuntimeError> =
        with_lifecycle(&mut world, 7, race, "stale", "foreign", |world, life| {
            assert_eq!(race_entity(world, 7, race), Some(entity));
            assert!(read(world, 7, race).is_none());
            assert_eq!(
                world
                    .resource::<Sessions>()
                    .entries
                    .get(&race)
                    .unwrap()
                    .entity,
                entity
            );
            life.state[5] = 123.;
            Err(RuntimeError::message("Test callback failed"))
        });
    assert!(result.is_err());
    assert_eq!(read(&world, 7, race).unwrap().state[5], 123.);
}
#[test]
fn ecs_slot_reuse_cannot_resurrect_an_external_race_handle() {
    let mut world = world();
    let race = create(&mut world, 7, &[], true).unwrap();
    let old = race_entity(&world, 7, race).unwrap();
    world.despawn(old);
    let replacement = world
        .spawn((
            RaceIdentity {
                session: 7,
                handle: race,
            },
            Lifecycle::new(None, true),
        ))
        .id();
    assert_ne!(old, replacement);
    assert!(race_entity(&world, 7, race).is_none());
    assert!(read(&world, 7, race).is_none());
}
