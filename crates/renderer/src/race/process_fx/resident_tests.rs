//! Actual FxOwners resource versus the existing standalone numerical reducers.
use super::*;
fn identity() -> [f64; 16] {
    [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ]
}
fn address(world: &World, id: u32) -> usize {
    world.resource::<FxOwners>().owners.get(&id).unwrap() as *const Owner as usize
}
fn draw_bits(draws: &[WeatherDraw]) -> Vec<(usize, bool, Vec<u32>)> {
    draws
        .iter()
        .map(|d| {
            (
                d.count,
                d.visible,
                d.vertices.iter().map(|v| v.to_bits()).collect(),
            )
        })
        .collect()
}
fn lamp_bits(draws: &[crate::lamp_fx::LampSprite]) -> Vec<([u64; 3], [u64; 2], bool)> {
    draws
        .iter()
        .map(|d| {
            (
                d.center.map(f64::to_bits),
                d.scale.map(f64::to_bits),
                d.visible,
            )
        })
        .collect()
}

#[test]
fn retry_resets_camera_weather_and_sample_owners() {
    let mut world = World::new();
    let random = create(&mut world, "random", &[17.], "").unwrap();
    let light = create(&mut world, "light", &[random as f64], "").unwrap();
    let anchor = create(&mut world, "anchor", &[0.], "").unwrap();
    let shake = create(&mut world, "shake", &[random as f64, anchor as f64], "").unwrap();
    let wave = create(&mut world, "wave", &[anchor as f64], "").unwrap();
    let rain = create(&mut world, "rain", &[random as f64, 1.], "").unwrap();
    let snow = create(&mut world, "snow", &[random as f64, 1.], "").unwrap();
    let lens = create(&mut world, "lens", &[0., 0., 0.], "").unwrap();
    let sample = create(&mut world, "sample", &[1., 2., 3.], "").unwrap();
    command(&mut world, shake, 0, &[], "").unwrap();
    command(&mut world, shake, 5, &[1., 500.], "").unwrap();
    command(&mut world, shake, 5, &[2., 12.], "").unwrap();
    command(&mut world, shake, 5, &[3., -24.], "").unwrap();
    command(&mut world, wave, 0, &[], "").unwrap();
    command(&mut world, anchor, 1, &[500.], "").unwrap();
    command(&mut world, sample, 1, &[8., 9., 10.], "").unwrap();

    world
        .resource_mut::<FxOwners>()
        .reset_race(
            [random, light, shake, wave, rain, snow, lens, sample],
            23,
            false,
            Default::default(),
        )
        .unwrap();

    assert_eq!(world.resource::<FxOwners>().random_state(random).unwrap(), 23);
    assert_eq!(command(&mut world, shake, 4, &[], "").unwrap(), vec![0., 0., 0., 0., 0., 0., 0., 0.]);
    assert_eq!(command(&mut world, wave, 3, &[], "").unwrap(), vec![0., 0.]);
    assert_eq!(command(&mut world, anchor, 0, &[], "").unwrap(), vec![0.]);
    assert_eq!(command(&mut world, sample, 0, &[], "").unwrap(), vec![0., 0., 0.]);
    assert_eq!(command(&mut world, rain, 4, &[], "").unwrap()[2], 0.);
    assert_eq!(command(&mut world, snow, 4, &[], "").unwrap()[2], 1.);
}

#[test]
fn resident_factor_lamp_keeps_blink_frozen_output_and_owner_address() {
    let text = r#"{"config":{"slots":[{"blink":true,"onTickMs":10,"offTickMs":7}]},"bindings":[{"slot":0,"normals":[[0,-1,0]]}]}"#;
    let mut world = World::new();
    let id = create(&mut world, "lamp-flare", &[], text).unwrap();
    let mut oracle = crate::lamp_fx::Lamp::new(text).unwrap();
    let before = address(&world, id);
    for (time, enabled) in [
        (0., true),
        (7., true),
        (8., true),
        (18., true),
        (19., false),
        (19., true),
        (1., true),
        (0., true),
    ] {
        let camera = [0., -10., 1.];
        let matrix = identity();
        let expected = oracle
            .frame(time, camera, &[matrix], enabled, true, false)
            .unwrap();
        let actual = world
            .resource_mut::<FxOwners>()
            .lamp_frame(id, time, camera, &[matrix], enabled, true, false)
            .unwrap();
        assert_eq!(lamp_bits(&actual), lamp_bits(&expected));
        assert_eq!(
            lamp_bits(
                &world
                    .resource_mut::<FxOwners>()
                    .lamp_frozen(id, camera)
                    .unwrap()
            ),
            lamp_bits(&oracle.frozen(camera))
        );
        assert_eq!(address(&world, id), before);
    }
}
#[test]
fn resident_tail_snapshot_keeps_inactive_strips_before_first_frame_and_after_reset() {
    let text = r#"{"config":{"tailLampSize":0.2},"mode":"live"}"#;
    let mut world = World::new();
    let id = create(&mut world, "tail-lamp", &[], text).unwrap();
    let mut owners = world.resource_mut::<FxOwners>();
    let inactive_strips = vec![(0, false, vec![]); 2];

    assert_eq!(
        draw_bits(&owners.tail_snapshot(id).unwrap()),
        inactive_strips
    );
    owners.tail_reset(id).unwrap();
    assert_eq!(
        draw_bits(&owners.tail_snapshot(id).unwrap()),
        inactive_strips
    );
}
#[test]
fn resident_factor_tail_keeps_empty_projection_snapshot_reset_and_owner_address() {
    // Nonempty projections retain the exact host Math.hypot Number port; this
    // host-only check covers the real empty-projection reducer and lifetime.
    let text = r##"{"config":{},"mode":"shadow","presentation":"garage-preview"}"##;
    let mut world = World::new();
    let id = create(&mut world, "tail-lamp", &[], text).unwrap();
    let mut oracle = crate::lamp_fx::Tail::new(text).unwrap();
    let before = address(&world, id);
    for (time, state) in [
        (0., 3.),
        (99., 3.),
        (100., 3.),
        (101., 3.),
        (200., 3.),
        (201., 0.),
        (1., 3.),
    ] {
        let root = identity();
        let mut attachment = identity();
        attachment[12] = time * 0.01;
        let expected = oracle
            .frame(time, state, &root, &[attachment], [0., -10., 1.])
            .unwrap();
        let actual = world
            .resource_mut::<FxOwners>()
            .tail_frame(id, time, state, &root, &[attachment], [0., -10., 1.])
            .unwrap();
        assert_eq!(draw_bits(&actual), draw_bits(&expected));
        assert_eq!(
            draw_bits(&world.resource_mut::<FxOwners>().tail_snapshot(id).unwrap()),
            draw_bits(&oracle.snapshot())
        );
        assert_eq!(address(&world, id), before);
    }
    world.resource_mut::<FxOwners>().tail_reset(id).unwrap();
    oracle.reset();
    assert_eq!(
        draw_bits(&world.resource_mut::<FxOwners>().tail_snapshot(id).unwrap()),
        draw_bits(&oracle.snapshot())
    );
    assert_eq!(address(&world, id), before);
}
fn atlas(clock: &mut coating::Clock) -> u32 {
    let manager = clock.command(11, &[]).unwrap()[0];
    let mut values = vec![1., 256., 128., manager];
    values.extend((0..256 * 128 * 4).map(|i| (i % 251) as f64));
    clock.command(2, &values).unwrap()[0] as u32
}
#[test]
fn resident_factor_coating_keeps_atlas_bytes_revision_leases_and_owner_address() {
    let mut world = World::new();
    let id = create(&mut world, "coating-clock", &[0., 1., 0.], "").unwrap();
    let lease = {
        let mut owners = world.resource_mut::<FxOwners>();
        let Owner::Coating(clock) = owners.owners.get_mut(&id).unwrap() else {
            unreachable!()
        };
        atlas(clock)
    };
    let mut oracle = coating::Clock::new(&[0., 1., 0.]);
    assert_eq!(atlas(&mut oracle), lease);
    let before = address(&world, id);
    world
        .resource_mut::<FxOwners>()
        .bind_coating_draw(id)
        .unwrap();
    oracle.bind().unwrap();
    for time in [0., 1., 31., 31., 60., 30., 4000.] {
        let expected = oracle.frame(time, &[lease, lease]).unwrap();
        let actual = world
            .resource_mut::<FxOwners>()
            .coating_frame(id, time, &[lease, lease])
            .unwrap();
        assert_eq!(actual.len(), expected.len());
        for (a, b) in actual.iter().zip(&expected) {
            assert_eq!(
                (a.index, a.source_index, a.width, a.height, a.revision),
                (b.index, b.source_index, b.width, b.height, b.revision)
            );
            assert_eq!(a.bytes, b.bytes);
        }
        assert_eq!(address(&world, id), before);
    }
    world
        .resource_mut::<FxOwners>()
        .unbind_coating_draw(id)
        .unwrap();
    oracle.unbind().unwrap();
    let actual = {
        let mut owners = world.resource_mut::<FxOwners>();
        let Owner::Coating(clock) = owners.owners.get_mut(&id).unwrap() else {
            unreachable!()
        };
        clock.command(0, &[]).unwrap()
    };
    assert_eq!(actual, oracle.command(0, &[]).unwrap());
    assert_eq!(address(&world, id), before);
}
#[test]
fn resident_factor_coating_frame_normalizes_fractional_host_time() {
    let mut integer = coating::Clock::new(&[0., 1., 0.]);
    let integer_lease = atlas(&mut integer);
    let mut fractional = coating::Clock::new(&[0., 1., 0.]);
    let fractional_lease = atlas(&mut fractional);
    assert_eq!(fractional_lease, integer_lease);

    // At deadline == 0, a sub-millisecond timestamp must truncate to 0 and not advance.
    let sub_zero = fractional.frame(0.75, &[fractional_lease]).unwrap();
    assert_eq!(sub_zero[0].revision, 0);
    assert_eq!(fractional.command(0, &[]).unwrap(), vec![0., 1., 0., 0.]);

    let expected = integer.frame(30., &[integer_lease]).unwrap();
    let actual = fractional.frame(30.25, &[fractional_lease]).unwrap();
    assert_eq!(actual[0].revision, 1);
    assert_eq!(fractional.command(0, &[]).unwrap(), vec![1., 1., 60., 0.]);
    assert_eq!(actual.len(), expected.len());
    for (a, b) in actual.iter().zip(&expected) {
        assert_eq!(
            (a.index, a.source_index, a.width, a.height, a.revision),
            (b.index, b.source_index, b.width, b.height, b.revision)
        );
        assert_eq!(a.bytes, b.bytes);
    }

    // At deadline == 60, 60.75 truncates to 60 (<= deadline) and must not advance,
    // whereas 61.01 truncates to 61 (> deadline) and advances to deadline 91.
    let at_deadline = fractional.frame(60.75, &[fractional_lease]).unwrap();
    assert_eq!(at_deadline[0].revision, 1);
    assert_eq!(at_deadline[0].bytes, actual[0].bytes);
    assert_eq!(fractional.command(0, &[]).unwrap(), vec![1., 1., 60., 0.]);

    let expected_next = integer.frame(61., &[integer_lease]).unwrap();
    let actual_next = fractional.frame(61.01, &[fractional_lease]).unwrap();
    assert_eq!(actual_next[0].revision, 2);
    assert_eq!(actual_next[0].bytes, expected_next[0].bytes);
    assert_eq!(fractional.command(0, &[]).unwrap(), vec![2., 1., 91., 0.]);

    // Mirror preview first-frame handoff: beginFrame (op 6 + op 10) while unbound,
    // then resident draw binds and calls frame on the same fractional timestamp.
    let mut handoff = coating::Clock::new(&[0., 1., 0.]);
    let handoff_lease = atlas(&mut handoff);
    assert_eq!(handoff.command(6, &[30.25]).unwrap(), vec![1.]);
    handoff.command(10, &[handoff_lease as f64]).unwrap();
    handoff.bind().unwrap();
    let first_bound = handoff.frame(30.25, &[handoff_lease]).unwrap();
    assert_eq!(first_bound[0].revision, 1);
    assert_eq!(handoff.command(0, &[]).unwrap(), vec![1., 1., 60., 1.]);
    assert_eq!(handoff.command(6, &[60.75]).unwrap(), vec![0.]);
    let held_bound = handoff.frame(60.75, &[handoff_lease]).unwrap();
    assert_eq!(held_bound[0].revision, 1);
    assert_eq!(held_bound[0].bytes, first_bound[0].bytes);
    assert_eq!(handoff.command(6, &[61.25]).unwrap(), vec![0.]);
    let next_bound = handoff.frame(61.25, &[handoff_lease]).unwrap();
    assert_eq!(next_bound[0].revision, 2);
    assert_eq!(handoff.command(0, &[]).unwrap(), vec![2., 1., 91., 1.]);
    handoff.unbind().unwrap();

    let mut command_integer = coating::Clock::new(&[0., 1., 0.]);
    let command_integer_lease = atlas(&mut command_integer);
    let mut command_fractional = coating::Clock::new(&[0., 1., 0.]);
    let command_fractional_lease = atlas(&mut command_fractional);
    assert_eq!(command_fractional_lease, command_integer_lease);
    let command_integer_values = [
        30.,
        command_integer_lease as f64,
        command_integer_lease as f64,
    ];
    let command_fractional_values = [
        30.25,
        command_fractional_lease as f64,
        command_fractional_lease as f64,
    ];
    assert_eq!(
        command_fractional
            .command(13, &command_fractional_values)
            .unwrap(),
        command_integer
            .command(13, &command_integer_values)
            .unwrap()
    );
    let held_command = command_fractional
        .command(13, &[60.75, command_fractional_lease as f64])
        .unwrap();
    assert_eq!(held_command[4], 1.);
    let next_command = command_fractional
        .command(13, &[61.25, command_fractional_lease as f64])
        .unwrap();
    assert_eq!(next_command[4], 2.);

    let mut world = World::new();
    let id = create(&mut world, "coating-clock", &[0., 1., 0.], "").unwrap();
    let world_lease = {
        let mut owners = world.resource_mut::<FxOwners>();
        let Owner::Coating(clock) = owners.owners.get_mut(&id).unwrap() else {
            unreachable!()
        };
        atlas(clock)
    };
    let frames = world
        .resource_mut::<FxOwners>()
        .coating_frame(id, 30.25, &[world_lease])
        .unwrap();
    assert_eq!(frames[0].revision, 1);
    let world_state = {
        let mut owners = world.resource_mut::<FxOwners>();
        let Owner::Coating(clock) = owners.owners.get_mut(&id).unwrap() else {
            unreachable!()
        };
        clock.command(0, &[]).unwrap()
    };
    assert_eq!(world_state, vec![1., 1., 60., 0.]);
    let repeated = world
        .resource_mut::<FxOwners>()
        .coating_frame(id, 60.75, &[world_lease])
        .unwrap();
    assert_eq!(repeated[0].revision, 1);
    assert_eq!(repeated[0].bytes, frames[0].bytes);
    let advanced = world
        .resource_mut::<FxOwners>()
        .coating_frame(id, 61.25, &[world_lease])
        .unwrap();
    assert_eq!(advanced[0].revision, 2);

    // op 6 (advanceTime) preserves host ToUint32 wrap; op 1 stays strict uint32.
    assert_eq!(coating::clock_time(30.25, true), Ok(30));
    assert_eq!(coating::clock_time(-1., true), Ok(u32::MAX));
    assert_eq!(coating::clock_time(f64::NAN, true), Ok(0));
    for value in [30.25, -1., f64::NAN, f64::INFINITY, u32::MAX as f64 + 1.] {
        assert!(coating::clock_time(value, false).is_err(), "{value}");
    }
    assert_eq!(coating::clock_time(30., false), Ok(30));
    assert_eq!(coating::clock_time(u32::MAX as f64, false), Ok(u32::MAX));

    // frame_time matches validate_view_frame: finite [0, u32::MAX] truncated to u32.
    assert_eq!(coating::frame_time(-0.0), Ok(0));
    assert_eq!(coating::frame_time(0.75), Ok(0));
    assert_eq!(coating::frame_time(30.25), Ok(30));
    assert_eq!(coating::frame_time(4_294_967_294.99), Ok(4_294_967_294));
    assert_eq!(coating::frame_time(u32::MAX as f64), Ok(u32::MAX));
    for value in [
        -0.001,
        -1.,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        u32::MAX as f64 + 0.25,
        u32::MAX as f64 + 1.,
    ] {
        assert_eq!(
            coating::frame_time(value),
            Err("Coating clock must be a uint32"),
            "{value}"
        );
    }

    let mut strict = coating::Clock::new(&[0., 1., 0.]);
    let lease = atlas(&mut strict);
    for error in [
        strict.command(1, &[30.25]).unwrap_err(),
        strict
            .frame(-1., &[lease])
            .err()
            .expect("invalid frame time"),
        strict.command(13, &[f64::NAN, lease as f64]).unwrap_err(),
    ] {
        assert_eq!(error.into_message(), "Coating clock must be a uint32");
    }
    assert_eq!(strict.command(1, &[30.]).unwrap(), vec![1.]);
}

#[test]
fn track_sweep_rain_route_transitions_reach_the_weather_owner() {
    use openkart_simulation::race_driver::RoutePresentation;

    let mut world = World::new();
    let random = create(&mut world, "random", &[1.], "").unwrap();
    let rain = create(&mut world, "rain", &[random.into(), 1.], "").unwrap();
    let ids = [0, rain, 0, 0];
    let mut owners = world.resource_mut::<FxOwners>();
    let mut route = RoutePresentation::default();
    for (transition, enabled) in [("norain:in:next", 0.), ("norain:out:prev", 1.)] {
        route.accept_tag(transition);
        owners.route_environment(ids, route, true, false).unwrap();
        let Some(Owner::Weather(owner)) = owners.owners.get(&rain) else {
            panic!("missing rain owner");
        };
        assert_eq!(owner.state()[2], enabled, "{transition}");
    }
    assert_eq!(route.rain_stops, 1);
}

#[test]
fn route_environment_enables_real_draws_then_drains_snow_and_hides_lens() {
    use openkart_simulation::race_driver::RoutePresentation;

    let mut world = World::new();
    let random = create(&mut world, "random", &[1.], "").unwrap();
    let light = create(&mut world, "light", &[random.into()], "").unwrap();
    let snow = create(&mut world, "snow", &[random.into()], "").unwrap();
    let lens = create(&mut world, "lens", &[0., 0., 0.], "").unwrap();
    let ids = [light, 0, snow, lens];
    let mut owners = world.resource_mut::<FxOwners>();
    let input = |time| WeatherInput {
        time, width: 800., height: 600., camera_view: identity(), camera_position: [0.; 3],
        body: Body::default(), mirror: false,
    };
    assert_eq!(owners.lens_frame(lens, identity(), identity(), 800., 600.).unwrap().count, 0);
    let mut route = RoutePresentation { lens: true, ..Default::default() };
    owners.route_environment(ids, route, false, true).unwrap();
    assert!(matches!(owners.owners.get(&light), Some(Owner::Light(value)) if value.active));
    assert_eq!(owners.lens_frame(lens, identity(), identity(), 800., 600.).unwrap().count, 60);
    assert!((16..4000).step_by(16).any(|time| owners.weather_frame(snow, input(time)).unwrap().count > 0));

    route.snow = Some(false);
    route.lens = false;
    owners.route_environment(ids, route, false, false).unwrap();
    assert_eq!(owners.lens_frame(lens, identity(), identity(), 800., 600.).unwrap().count, 0);
    for time in (4000..15000).step_by(16) {
        owners.weather_frame(snow, input(time)).unwrap();
    }
    assert_eq!(owners.weather_frame(snow, input(15000)).unwrap().count, 0);
    route.snow = Some(true);
    owners.route_environment(ids, route, false, false).unwrap();
    assert!((15016..19000).step_by(16).any(|time| owners.weather_frame(snow, input(time)).unwrap().count > 0));
}
