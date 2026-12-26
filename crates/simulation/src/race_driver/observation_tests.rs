use super::*;
use crate::app_runtime as core;
use crate::app_runtime::buffer;
use bevy_ecs::{system::SystemState, world::World};
use core::{Kernel, KernelParams};
fn bits(values: &[f64]) -> Vec<u64> {
    values.iter().map(|v| v.to_bits()).collect()
}
fn route_fixture(world: &mut World, encoded: f64) -> Driver {
    core::in_world(world, || {
        core::prepare();
        crate::track::track_dispose();
        assert_eq!(crate::track::track_configure(1, 2, 0, 0, 0, 0), 0);
        buffer(3, 0, 0, 0, 8, Some(&[10., 0., 2., 0., 0., 0., 0., encoded])).unwrap();
    });
    core::with_kernel(world, |k| Driver::new_with(k, &[0.; 38], 0, None)).unwrap()
}
fn bindings(surfaces: &[&str]) -> serde_json::Value {
    serde_json::json!({"surfaces":surfaces,"events":[],"movingRoadId":null,"railCaptureDistance":null})
}

#[test]
fn ksv_sample_serializes_native_rider_motion_requests() {
    let mut world = World::new();
    let mut owner = route_fixture(&mut world, 0.);
    core::with_kernel(&mut world, |kernel| {
        let mut driver = owner.with_kernel(kernel);
        driver.put(RuntimeField::PhysicsState.word(), &[3.])?;
        for (request, status) in [
            (0, 0x0001),
            (12, 0x0049),
            (13, 0x0051),
            (14, 0x0059),
            (0, 0x0001),
        ] {
            driver.finish_motion = request;
            let stamp = driver.recording_sample(7000.)?;
            assert_eq!(stamp[8], f64::from(status));
            assert_eq!(driver.finish_motion, request);
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn driving_edges_preserve_grip_drift_direction_and_protected_release_states() {
    let mut world = World::new();
    let mut raw = route_fixture(&mut world, 0.);
    core::with_kernel(&mut world, |kernel| {
        let mut driver = raw.with_kernel(kernel);
        let input = [0.; 8];
        driver.driving_command(0, -0.75, &input, false, false)?;
        assert!(driver.flag(Flag::ActiveDrift)?);
        assert_eq!(driver.values(kart_word::DRIFT_DIRECTION, 1)?, [-0.75]);
        driver.put(kart_word::GRIP_MODE, &[1.])?;
        driver.driving_command(1, 0., &input, false, false)?;
        driver.driving_command(0, 0.5, &input, false, false)?;
        assert!(driver.flag(Flag::ActiveDrift)?);
        assert_eq!(driver.values(kart_word::DRIFT_DIRECTION, 1)?, [-0.75]);
        driver.put(kart_word::GRIP_MODE, &[0.])?;
        driver.driving_command(1, 0., &input, false, false)?;
        assert!(!driver.flag(Flag::ActiveDrift)?);
        for state in [12., 13., 16., 17.] {
            driver.put(RuntimeField::PhysicsState.word(), &[state, 450.])?;
            driver.driving_command(3, 0., &input, false, false)?;
            let expected = if (13. ..=16.).contains(&state) {
                [state, 450.]
            } else {
                [0.; 2]
            };
            assert_eq!(
                driver.values(RuntimeField::PhysicsState.word(), 2)?,
                expected
            );
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn instant_acceleration_uses_its_own_key_and_inclusive_gauge_threshold() {
    let mut world = World::new();
    let mut raw = route_fixture(&mut world, 0.);
    core::with_kernel(&mut world, |kernel| {
        let mut driver = raw.with_kernel(kernel);
        driver.put(kart_word::INST_ACCEL_GAUGE_LENGTH, &[1000.])?;
        driver.put(kart_word::INST_ACCEL_GAUGE_MIN_USABLE, &[500.])?;
        for (code, gauge, active) in [(9, 499., false), (4, 500., false), (9, 500., true)] {
            driver.put(RuntimeField::InstantGauge.word(), &[gauge])?;
            driver.driving_command(code, 0., &[0.; 8], false, false)?;
            assert_eq!(driver.flag(Flag::InstantAccelerationActive)?, active);
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn start_booster_preserves_remaining_time_on_a_second_forward_press() {
    let mut world = World::new();

    let mut raw_driver = route_fixture(&mut world, 0.);
    let mut state = SystemState::<KernelParams>::new(&mut world);
    let mut kernel = state.get_mut(&mut world);
    let mut driver = raw_driver.with_kernel(&mut kernel);

    let held = [1., 0., 0., 0., 0., 0., 0., 169.];
    let released = [0., 0., 0., 0., 0., 0., 0., 170.];
    driver
        .put(kart_word::START_BOOSTER_TIME_SPEED, &[1000.])
        .unwrap();
    driver.driving_command(2, 0., &held, true, false).unwrap();
    assert_eq!(
        driver.values(RuntimeField::PhysicsState.word(), 2).unwrap(),
        [1., 1000.]
    );
    driver
        .put(RuntimeField::StateRemainingMs.word(), &[980.])
        .unwrap();
    driver
        .driving_command(3, 0., &released, true, false)
        .unwrap();
    assert_eq!(
        driver.values(RuntimeField::PhysicsState.word(), 2).unwrap(),
        [1., 1000.]
    );
    driver
        .put(RuntimeField::StateRemainingMs.word(), &[967.])
        .unwrap();
    driver.driving_command(2, 0., &held, true, false).unwrap();
    assert_eq!(
        driver.values(RuntimeField::PhysicsState.word(), 2).unwrap(),
        [1., 967.]
    );
}
#[test]
fn reverse_press_consumes_small_boost_only_when_swapped() {
    let mut world = World::new();

    let mut raw_driver = route_fixture(&mut world, 0.);
    let mut state = SystemState::<KernelParams>::new(&mut world);
    let mut kernel = state.get_mut(&mut world);
    let mut driver = raw_driver.with_kernel(&mut kernel);

    let reverse = [0., 1., 0., 0., 0., 0., 0., 166.];
    let swapped_reverse = [1., 0., 0., 0., 0., 0., 0., 166.];
    driver
        .put(RuntimeField::DriftLifecycleB44.word(), &[0., 0.25, 0.])
        .unwrap();
    driver
        .driving_command(4, 0., &reverse, false, false)
        .unwrap();
    assert_eq!(
        driver
            .values(RuntimeField::DriftLifecycleB44.word(), 3)
            .unwrap(),
        [0., 0.25, 0.]
    );
    driver
        .driving_command(4, 0., &swapped_reverse, true, true)
        .unwrap();
    assert_eq!(
        driver
            .values(RuntimeField::DriftLifecycleB44.word(), 3)
            .unwrap(),
        [0.5, 0., 2.]
    );
    assert!(!driver.flag(Flag::ForwardOneShot).unwrap());
}
#[test]
fn tacho1_booster_hud_events_require_success_and_preserve_input_order() {
    use core::physics::{BoosterHudEvent, ReadContext};
    let mut world = World::new();
    let mut raw_driver = route_fixture(&mut world, 0.);
    let mut state = SystemState::<KernelParams>::new(&mut world);
    let mut read = ReadContext::new(&mut world);
    let held = [1., 0., 0., 0., 0., 0., 0., 0.];
    let released = [0.; 8];
    let reverse = [0., 1., 0., 0., 0., 0., 0., 0.];
    let mut command = |world: &mut World, code, input: &[f64], item| {
        let mut kernel = state.get_mut(world);
        let mut driver = raw_driver.with_kernel(&mut kernel);
        driver.put(kart_word::SPEED_SLOT_COUNT, &[1.]).unwrap();
        driver.put(kart_word::SPEED_SLOTS, &[item]).unwrap();
        driver
            .put(kart_word::NORMAL_BOOSTER_TIME, &[2400.])
            .unwrap();
        driver
            .put(RuntimeField::CurrentUpdateMs.word(), &[1234.])
            .unwrap();
        if let Some(code) = code {
            driver
                .driving_command(code, 0., input, false, false)
                .unwrap();
        } else {
            driver.touch_forward_command(false, input).unwrap();
        }
        // Clearing the outer-frame seamless receipt must not erase the event.
        driver
            .kernel()
            .physics(|phase| {
                phase.io_mut()[21] = 0.;
                Ok(())
            })
            .unwrap();
    };
    for (code, input, item, expected) in [
        (Some(2), &held, 6., None),
        (Some(6), &held, 0., None),
        (Some(6), &released, 6., None),
        (Some(6), &held, 6., Some((1, Some(2400)))),
        (Some(6), &held, 6., Some((1, Some(2400)))),
        (None, &released, 6., Some((1, Some(2400)))),
        (Some(3), &released, 6., Some((2, None))),
        (Some(6), &held, 6., Some((3, Some(2400)))),
        (Some(4), &reverse, 6., Some((4, None))),
    ] {
        command(&mut world, code, input, item);
        read.read(&world, |physics| {
            let expected = expected.map(|(sequence, duration_ms)| BoosterHudEvent {
                sequence,
                at_ms: 1234,
                duration_ms,
            });
            assert_eq!(physics.booster_hud_event(), expected);
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn checkpoint_reset_restarts_rail_capture_only_on_rail_surfaces() {
    let mut world = World::new();

    for (surface, mode) in [("", 0.), ("rail", 0.), ("rail", 2.), ("rail, norain", 3.)] {
        let rail = !surface.is_empty();
        let mut raw_driver = route_fixture(&mut world, if rail { 3. } else { 0. });
        let mut state = SystemState::<KernelParams>::new(&mut world);
        let mut kernel = state.get_mut(&mut world);
        let mut driver = raw_driver.with_kernel(&mut kernel);
        driver
            .kernel()
            .buffer(
                3,
                1,
                0,
                0,
                18,
                Some(&[
                    0., 0., 0., 0., 0., 1., 0., 1., 0., 0., 0., 10., 0., 0., 1., 0., 1., 0.,
                ]),
            )
            .unwrap();
        let surfaces = ["", surface];
        driver
            .configure_capabilities(&bindings(&surfaces[..if rail { 2 } else { 1 }]).to_string())
            .unwrap();

        driver
            .put(RuntimeField::MotionMode.word(), &[mode, 0., 0.])
            .unwrap();
        driver
            .kernel
            .physics(|p| {
                p.io_mut()[38] = 1.;
                Ok(())
            })
            .unwrap();
        assert!(driver.request_reset(true).unwrap());
        driver.reset_tick(1000.).unwrap();
        driver.reset_tick(1500.).unwrap();
        assert_eq!(driver.driver.reset_phase, 1.);
        driver.reset_tick(1501.).unwrap();
        assert_eq!(driver.driver.reset_phase, 2.);
        assert_eq!(driver.position().unwrap(), [0., 0., crate::f(0.1)]);
        assert_eq!(
            driver.values(RuntimeField::MotionMode.word(), 3).unwrap(),
            if rail {
                [1., crate::f(11.618), crate::f(0.01)]
            } else {
                [0.; 3]
            }
        );
        assert_eq!(
            driver.kernel.physics(|p| Ok(p.io()[38])).unwrap(),
            if rail { 0. } else { 1. }
        );
        driver.reset_tick(2001.).unwrap();
        assert_eq!(driver.driver.reset_phase, 3.);
    }
}

#[test]
fn retry_reinitializes_track_events_and_route_presentation_from_the_start_surface() {
    let mut world = World::new();

    let mut raw_driver = route_fixture(&mut world, 0.);
    let mut state = SystemState::<KernelParams>::new(&mut world);
    let mut kernel = state.get_mut(&mut world);
    let mut driver = raw_driver.with_kernel(&mut kernel);
    driver
        .configure_capabilities(&bindings(&[""]).to_string())
        .unwrap();
    driver.route_presentation.accept_tag("norain:in:next");
    driver.route_presentation.accept_tag("nosnow:in:next");
    driver.route_presentation.accept_tag("lensflare:in:next");
    assert_ne!(driver.route_presentation, RoutePresentation::default());

    driver.restart().unwrap();
    assert_eq!(driver.route_presentation, RoutePresentation::default());
}

#[test]
fn track_binding_manifest_is_complete_validated_and_preserves_previous_configuration_on_error() {
    let mut world = World::new();

    let mut raw_driver = route_fixture(&mut world, 0.);
    let mut state = SystemState::<KernelParams>::new(&mut world);
    let mut kernel = state.get_mut(&mut world);
    let mut driver = raw_driver.with_kernel(&mut kernel);
    assert_eq!(
        driver.coordinator(10., &[0.; 5]),
        Err("Missing native track bindings")
    );
    let valid = bindings(&[""]);
    driver.configure_capabilities(&valid.to_string()).unwrap();
    for key in ["surfaces", "events", "movingRoadId", "railCaptureDistance"] {
        let mut missing = valid.clone();
        missing.as_object_mut().unwrap().remove(key);
        assert!(
            driver.configure_capabilities(&missing.to_string()).is_err(),
            "missing {key}"
        );
        assert_eq!(driver.surfaces, vec![String::new()]);
    }
    for (key, value) in [
        ("movingRoadId", serde_json::json!(-1)),
        ("movingRoadId", serde_json::json!(0.5)),
        ("railCaptureDistance", serde_json::json!("4")),
        ("railCaptureDistance", serde_json::json!(-1)),
        ("surfaces", serde_json::json!(["", ""])),
        ("surfaces", serde_json::json!(["rail"])),
    ] {
        let mut invalid = valid.clone();
        invalid[key] = value;
        assert!(driver.configure_capabilities(&invalid.to_string()).is_err());
        assert_eq!(driver.route_surface().unwrap(), "");
    }
    for encoded in [-1., 0.5, f64::NAN, 2.] {
        driver
            .kernel()
            .buffer(3, 0, 0, 7, 1, Some(&[encoded]))
            .unwrap();
        assert!(driver.configure_capabilities(&valid.to_string()).is_err());
    }
    driver.kernel().buffer(3, 0, 0, 7, 1, Some(&[0.])).unwrap();
    driver.packet.set_fixture_rows(1., 0.);
    assert_eq!(
        driver.configure_capabilities(&valid.to_string()),
        Err("Native event bindings disagree with physics definitions")
    );
    driver.packet.set_fixture_rows(0., 1.);
    assert_eq!(
        driver.configure_capabilities(&valid.to_string()),
        Err("Native rail roads require capture distance")
    );
    driver.packet.set_fixture_rows(0., 0.);
    core::in_world(&mut world, || {
        crate::track::track_dispose();
        assert_eq!(crate::track::track_configure(1, 2, 0, 0, 1, 0), 0);
    });
    let mut kernel = state.get_mut(&mut world);
    let mut driver = raw_driver.with_kernel(&mut kernel);
    assert_eq!(
        driver.configure_capabilities(&valid.to_string()),
        Err("Native event bindings do not cover uploaded owners")
    );
}
#[test]
fn route_bindings_cover_all_tags_and_keep_rule_admission_separate_and_immutable() {
    let mut world = World::new();

    for tag in [
        "rail",
        "rail, norain",
        "norain",
        "lensflare",
        "warpnext",
        "eventUnknown",
    ] {
        let encoded = if tag.contains("rail") { 3. } else { 2. };
        let mut raw_driver = route_fixture(&mut world, encoded);
        let mut state = SystemState::<KernelParams>::new(&mut world);
        let mut kernel = state.get_mut(&mut world);
        let mut driver = raw_driver.with_kernel(&mut kernel);
        let manifest = bindings(&["", tag]);
        // Route-only rail tags are valid without rail road descriptors.
        driver
            .configure_capabilities(&manifest.to_string())
            .unwrap();
        assert_eq!(driver.route_surface().unwrap(), tag);
        assert!(driver
            .configure_surfaces(vec!["".into(), "other".into()])
            .is_err());
        if tag == "eventUnknown" {
            let before = driver.packet.clone();
            assert_eq!(
                driver.coordinator(10., &[0.; 5]),
                Err("Unregistered native route listener")
            );
            assert_eq!(driver.packet, before);
            driver
                .configure_registered_surfaces(vec!["".into(), tag.into()], &[tag.into()])
                .unwrap();
            driver.require_route_listeners().unwrap();
            driver
                .configure_capabilities(&manifest.to_string())
                .unwrap();
            driver.require_route_listeners().unwrap();
        } else {
            driver.require_route_listeners().unwrap();
        }
        driver
            .kernel()
            .buffer(3, 0, 0, 7, 1, Some(&[if encoded == 3. { 2. } else { 3. }]))
            .unwrap();
        assert_eq!(
            driver.configure_capabilities(&manifest.to_string()),
            Err("Native route rail bit disagrees with surface binding")
        );
    }
}
#[test]
fn contact_without_a_rail_exit_needs_no_rail_configuration() {
    let mut world = World::new();

    let mut raw_driver = route_fixture(&mut world, 0.);
    let mut state = SystemState::<KernelParams>::new(&mut world);
    let mut kernel = state.get_mut(&mut world);
    let mut driver = raw_driver.with_kernel(&mut kernel);
    driver
        .configure_capabilities(&bindings(&[""]).to_string())
        .unwrap();
    driver.kernel().buffer(2, 0, 0, 43, 1, Some(&[0.])).unwrap();
    let before = driver.route().unwrap();
    assert!(driver.complete_contact_rail().unwrap().is_empty());
    assert_eq!(driver.route().unwrap(), before);
}
#[test]
fn observation_and_replay_bindings_validate_section_ids_in_the_same_track_owner() {
    let mut world = World::new();

    route_fixture(&mut world, 2.);
    let mut state = SystemState::<KernelParams>::new(&mut world);
    let mut kernel = state.get_mut(&mut world);
    kernel
        .route(|phase| {
            let sections = vec!["norain".into()];
            phase.validate_section_surface_bindings(&sections)?;
            phase.replay_validate(8, &sections)?;
            for bad in [
                vec![],
                vec![String::new()],
                vec!["rail".into()],
                vec!["norain".into(), "norain".into()],
            ] {
                assert!(phase.validate_section_surface_bindings(&bad).is_err());
                assert!(phase.replay_validate(8, &bad).is_err());
            }
            assert_eq!(phase.state(0)?[0], 0.);
            Ok(())
        })
        .unwrap();
}
#[test]
fn ordinary_race_capabilities_register_rail_contact_listeners_without_warp_or_rule() {
    let mut world = World::new();
    let frames = core::in_world(&mut world, || {
        core::prepare();
        assert_eq!(crate::track::track_configure(2, 4, 1, 2, 0, 0), 0);
        buffer(
            3,
            0,
            0,
            0,
            16,
            Some(&[
                10., 0., 2., 0., 1., 1., 0., 0., 10., 2., 2., 1., 0., 1., 1., 3.,
            ]),
        )
        .unwrap();
        let frames = [
            0., 0., 0., 0., 0., 1., 0., 1., 0., 0., 0., 10., 0., 0., 1., 0., 1., 0., 1., 0., 0.,
            0., 0., 1., 0., 1., 0., 1., 0., 10., 0., 0., 1., 0., 1., 0.,
        ];
        buffer(3, 1, 0, 0, 36, Some(&frames)).unwrap();
        buffer(3, 3, 0, 0, 4, Some(&[1., 0., 0., 0.])).unwrap();
        buffer(1, 0, 0, 0, 3, Some(&[1., 0., 5.])).unwrap();
        buffer(2, 0, 0, 43, 1, Some(&[0.])).unwrap();
        frames
    });
    let mut state = SystemState::<KernelParams>::new(&mut world);
    let mut kernel = state.get_mut(&mut world);
    let mut raw_driver = Driver::new_with(&mut kernel, &[0.; 38], 0, None).unwrap();
    let mut driver = raw_driver.with_kernel(&mut kernel);
    driver.rail_capture = Some(2.);

    // Reproduce the old initialization: only the empty tag is registered.
    assert_eq!(
        driver.complete_contact_rail().unwrap_err(),
        "Native rail listener missing"
    );
    driver
        .kernel()
        .buffer(3, 6, 0, 0, 9, Some(&[0.; 9]))
        .unwrap();
    driver
        .configure_capabilities(
            r#"{"railCaptureDistance":2,"movingRoadId":null,"events":[],"surfaces":["","rail"]}"#,
        )
        .unwrap();
    let events = driver.complete_contact_rail().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].tag, "rail:in:next");
    assert_eq!(events[0].section, 1);
    assert_eq!(events[0].frame, frames[18..27]);
    assert_eq!(driver.route_surface().unwrap(), "rail");
    assert!(driver.complete_contact_rail().unwrap().is_empty());
    assert_eq!(
        driver.configure_surfaces(vec![String::new(), "eventUnknown".into()]),
        Err("Native route binding table cannot be replaced by a listener owner")
    );
    assert_eq!(driver.route_surface().unwrap(), "rail");
}
/// Independent reference observation encoder. Keep its numeric ranges/append
/// order outside the typed encoder.
fn original_snapshot(driver: &mut DriverKernel<'_, impl Kernel>) -> Result<Vec<f64>> {
    if let Some(basis) = driver.affect_basis {
        for column in 0..4 {
            let at = column * 4;
            driver.events.extend([
                9.,
                0.,
                column as f64,
                basis[at],
                basis[at + 1],
                basis[at + 2],
            ]);
        }
    }
    let numbers = driver.kernel().buffer(1, 0, 0, 0, 512, None)?;
    let mut out = vec![1.];
    for (offset, count) in [(0, 18), (32, 94), (140, 18), (192, 56), (424, 5), (439, 9)] {
        out.extend_from_slice(&numbers[offset..offset + count]);
    }
    out.extend(driver.kernel().buffer(1, 1, 0, 0, 35, None)?);
    out.extend(driver.kernel().buffer(2, 0, 0, 0, 64, None)?);
    out.extend(&driver.packet.as_wire()[..frame_word::HEADER_WORDS]);
    out.extend(driver.route()?);
    out.extend([
        driver.reset_phase,
        driver.reset_start,
        driver.interaction as u8 as f64,
        driver.pose_revision as f64,
        driver.elapsed,
        driver.gauge_full as u8 as f64,
        driver.events.len() as f64 / 6.,
    ]);
    out.append(&mut driver.events);
    Ok(out)
}
#[test]
fn typed_observation_matches_original_wire_bits_events_and_partial_failure_order() {
    let mut world = World::new();
    core::in_world(&mut world, || {
        core::prepare();
        assert_eq!(crate::track::track_configure(1, 2, 0, 0, 0, 0), 0);
        let values: Vec<f64> = (0..512).map(|i| i as f64 * 0.125).collect();
        buffer(1, 0, 0, 0, 512, Some(&values)).unwrap();
        buffer(
            1,
            0,
            0,
            0,
            2,
            Some(&[-0., f64::from_bits(0x7ff8_0000_0000_0042)]),
        )
        .unwrap();
        buffer(
            1,
            1,
            0,
            0,
            35,
            Some(&(0..35).map(|i| (i % 3) as f64).collect::<Vec<_>>()),
        )
        .unwrap();
        buffer(
            2,
            0,
            0,
            0,
            64,
            Some(&(0..64).map(|i| i as f64 * -0.25).collect::<Vec<_>>()),
        )
        .unwrap();
    });
    let mut state = SystemState::<KernelParams>::new(&mut world);
    let mut driver = Driver::new_with(&mut state.get_mut(&mut world), &[0.; 38], 0, None).unwrap();
    driver.affect_basis = Some(std::array::from_fn(|i| i as f64 * 0.25));
    driver.events.extend([5., 10., 3., -0., 1., 2.]);
    driver.reset_phase = 2.;
    driver.reset_start = 300.;
    driver.interaction = false;
    driver.pose_revision = u32::MAX;
    driver.elapsed = -0.;
    driver.gauge_full = true;
    let mut reference = driver.clone();
    let mut hot = driver.clone();
    for _ in 0..2 {
        let expected =
            original_snapshot(&mut reference.with_kernel(&mut state.get_mut(&mut world))).unwrap();
        let mut kernel = state.get_mut(&mut world);
        let actual = driver.with_kernel(&mut kernel).observe().unwrap();
        let hot_frame = hot.with_kernel(&mut kernel).observe_frame().unwrap();
        let hot_full = kernel
            .physics(|physics| Ok(hot_frame.complete(physics.values(), physics.flags())))
            .unwrap();
        assert_eq!(bits(&hot_full.into_wire()), bits(&expected));
        assert_eq!(actual.pose_revision, u32::MAX);
        assert_eq!(actual.body[0].to_bits(), (-0f64).to_bits());
        assert_eq!(actual.flags[2], 2);
        assert_eq!(bits(&actual.into_wire()), bits(&expected));
        assert!(driver.events.is_empty());
        assert!(reference.events.is_empty());
    }
    core::in_world(&mut world, || {
        crate::track::track_dispose();
    });
    assert!(original_snapshot(&mut reference.with_kernel(&mut state.get_mut(&mut world))).is_err());
    let mut kernel = state.get_mut(&mut world);
    assert!(driver.with_kernel(&mut kernel).observe().is_err());
    assert!(hot.with_kernel(&mut kernel).observe_frame().is_err());
    assert_eq!(bits(&hot.events), bits(&reference.events));
    assert_eq!(bits(&driver.events), bits(&reference.events));
    assert_eq!(driver.events.len(), 24);
    core::in_world(&mut world, || {
        assert_eq!(crate::track::track_configure(1, 2, 0, 0, 0, 0), 0)
    });
    assert_eq!(
        bits(
            &driver
                .with_kernel(&mut state.get_mut(&mut world))
                .snapshot()
                .unwrap()
        ),
        bits(
            &original_snapshot(&mut reference.with_kernel(&mut state.get_mut(&mut world))).unwrap()
        )
    );
}
#[test]
fn shared_acknowledgement_kernel_matches_original_flags_and_scalar_writes() {
    let mut world = World::new();
    core::in_world(&mut world, || {
        core::prepare();
        assert_eq!(crate::track::track_configure(1, 2, 0, 0, 0, 0), 0);
    });
    let mut state = SystemState::<KernelParams>::new(&mut world);
    let mut kernel = state.get_mut(&mut world);
    let mut raw_driver = Driver::new_with(&mut kernel, &[0.; 38], 0, None).unwrap();
    let mut driver = raw_driver.with_kernel(&mut kernel);
    let numbers: Vec<f64> = (0..512).map(|i| i as f64 + 0.25).collect();
    let flags = [1.; 35];
    for mask in [0, 1, 2, 3, 4, 8, 16, 32, 63, u32::MAX] {
        driver
            .kernel()
            .buffer(1, 0, 0, 0, 512, Some(&numbers))
            .unwrap();
        driver
            .kernel()
            .buffer(1, 1, 0, 0, 35, Some(&flags))
            .unwrap();
        let mut expected_numbers = numbers.clone();
        let mut expected_flags = flags;
        if mask & 1 != 0 {
            expected_numbers[92] = 0.;
        }
        if mask & 2 != 0 {
            expected_numbers[93] = 0.;
        }
        if mask & 4 != 0 {
            expected_flags[26] = 0.;
            expected_flags[34] = 0.;
        }
        for (bit, flag) in [(3, 32), (4, 23), (5, 8)] {
            if mask & (1 << bit) != 0 {
                expected_flags[flag] = 0.;
            }
        }
        driver.acknowledge(mask).unwrap();
        assert_eq!(
            bits(&driver.kernel().buffer(1, 0, 0, 0, 512, None).unwrap()),
            bits(&expected_numbers)
        );
        assert_eq!(
            driver.kernel().buffer(1, 1, 0, 0, 35, None).unwrap(),
            expected_flags
        );
    }
}
