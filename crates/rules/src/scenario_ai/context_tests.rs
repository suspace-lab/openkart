use super::test_fixtures::{license_trap_fixture, setup, setup_route};
use super::*;
use bevy_ecs::{prelude::World, system::SystemState};
use serde_json::json;

impl ScenarioFleet {
    fn send(&mut self, request: ScenarioRequest) -> ScenarioResponse {
        core::with_ecs_world(|world| self.apply_in_world(world, request)).unwrap()
    }

    fn tick(&mut self, time: u32, racing: bool, interaction: bool) -> Vec<ScenarioObservation> {
        self.send(ScenarioRequest::story_tick(time, racing, interaction))
            .into_observations()
            .unwrap()
    }
}

#[test]
fn typed_reactions_reject_invalid_inputs_without_cancelling_boost() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    fleet
        .apply_in_world(&mut app, ScenarioRequest::boost(0, 100, 3000))
        .unwrap();
    for (request, error) in [
        (
            ScenarioRequest::pull(0, [0., f64::NAN, 0.]),
            "Invalid magnet force",
        ),
        (
            ScenarioRequest::force_zone(0, 100, 0),
            "Invalid force-zone life",
        ),
        (
            ScenarioRequest::affect(
                0,
                Effect {
                    at: 100,
                    until: 99,
                    scene: 1,
                    node: 0,
                    banana: false,
                    fall: true,
                    anchor: [0.; 16],
                },
            ),
            "Invalid scenario affect clock",
        ),
    ] {
        assert_eq!(fleet.apply_in_world(&mut app, request).err(), Some(error));
    }
    let rows = fleet
        .apply_in_world(&mut app, ScenarioRequest::observe())
        .unwrap()
        .into_observations()
        .unwrap();
    assert!(rows[0].boosting());
}

fn set_position(fleet: &ScenarioFleet, index: usize, position: V) {
    let mut actors = fleet.actors.phase().unwrap();
    let actor = &mut actors[index];
    actor.shared.state.position = position.ai();
    actor.path_position = actor.shared.state.position;
}

fn first_route_tag(fleet: &ScenarioFleet) -> Result<&str> {
    core::with_ecs_world(|world| {
        with_scenario_kernel(world, |params, kernel| {
            let actor = params.actors.get(&fleet.actors, 0).unwrap();
            route_tag(
                &fleet.config,
                &actor.shared,
                &mut world_with(&fleet.config, kernel),
            )
        })
    })
}

// Isolate driving when the test needs a course clock or an explicit zero delta.
fn drive_only(fleet: &ScenarioFleet, now: u32, base: u32, stop: bool) {
    core::with_ecs_world(|world| {
        with_scenario_kernel(world, |params, kernel| {
            let mut actors = params.actors.phase(&fleet.actors)?;
            fleet.drive_all(
                &mut actors,
                &mut world_with(&fleet.config, kernel),
                now,
                base,
                stop,
            )
        })
    })
    .unwrap();
}

fn update_courses(fleet: &ScenarioFleet, now: u32) {
    core::with_ecs_world(|world| {
        with_scenario_kernel(world, |params, kernel| {
            let mut actors = params.actors.phase(&fleet.actors)?;
            fleet.update_courses(&mut actors, &mut world_with(&fleet.config, kernel), now)
        })
    })
    .unwrap();
}

#[test]
fn course_stop_requires_an_explicit_failure_in_the_result_phase() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        for (phase, passed, stop) in [
            (CoursePhase::Countdown, Some(false), false),
            (CoursePhase::Racing, Some(false), false),
            (CoursePhase::Result, None, false),
            (CoursePhase::Result, Some(true), false),
            (CoursePhase::Result, Some(false), true),
        ] {
            fleet.reset().unwrap();
            fleet.initialize().unwrap();
            fleet.tick(100, true, false);
            fleet.actors.phase().unwrap()[0].shared.state.speed = 5.;
            drive_only(&fleet, 125, 100, phase.requests_stop(passed));
            let row = &fleet.observe().unwrap()[0];
            assert_eq!(row.force_stop, stop, "{phase:?} {passed:?}");
            assert_eq!(row.speed, f(if stop { 4.8 } else { 5.05 }));
        }
    });
}

fn set_lap(actor: u32, lap: f64) {
    let mut route = core::route::state(actor).unwrap();
    route[1] = lap;
    core::route::replace_state(actor, route).unwrap();
}

fn record_finishes(fleet: &mut ScenarioFleet, now: u32, phase: CoursePhase) {
    core::with_ecs_world(|world| {
        with_scenario_kernel(world, |params, kernel| {
            fleet.record_course_finishes(params, kernel, now, phase)
        })
    })
    .unwrap();
}

fn course_result(fleet: &mut ScenarioFleet, now: u32) -> ScenarioInfo {
    record_finishes(fleet, now, CoursePhase::Racing);
    fleet.info().unwrap()
}

#[test]
fn license_33_requires_an_eligible_hit_on_the_first_rival() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        std::sync::Arc::make_mut(&mut fleet.config).exam = "33".into();
        fleet.record_hit(3, &["ai-0"]);
        fleet.record_hit(7, &["ai-1"]);
        set_lap(1, 3.);
        let missed = course_result(&mut fleet, 100);
        assert!(!missed.goals_met && missed.failed);
        for item in [0, 7, 13] {
            fleet.reset().unwrap();
            fleet.initialize().unwrap();
            assert!(fleet.info().unwrap().hits.is_empty());
            fleet.record_hit(item, &["ai-0", "ai-0"]);
            set_lap(1, 3.);
            let hit = course_result(&mut fleet, 200);
            assert!(hit.goals_met && !hit.failed);
            assert_eq!(hit.hits.len(), 1);
        }
    });
}

#[test]
fn license_34_requires_protection_and_ufo_clear_in_the_same_attempt() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        std::sync::Arc::make_mut(&mut fleet.config).exam = "34".into();
        fleet.record_block(7, &["ai-0"]);
        fleet.record_block(13, &["ai-1"]);
        fleet.record_ufo_clear();
        assert!(!fleet.info().unwrap().goals_met);
        fleet.record_block(13, &["ai-1", "ai-0"]);
        assert!(fleet.info().unwrap().goals_met);
        fleet.reset().unwrap();
        fleet.initialize().unwrap();
        let fresh = fleet.info().unwrap();
        assert!(!fresh.protected && !fresh.cleared_ufo);
        fleet.record_block(13, &["ai-0"]);
        assert!(!fleet.info().unwrap().goals_met);
        fleet.record_ufo_clear();
        set_lap(1, 3.);
        let late = course_result(&mut fleet, 100);
        assert!(late.goals_met && late.failed);
    });
}

#[test]
fn course_finishes_are_registered_only_while_racing() {
    let mut app = World::new();
    let mut fleet = license_trap_fixture(&mut app, "trap1");
    core::in_world(&mut app, || {
        set_lap(2, 3.);
        record_finishes(&mut fleet, 50, CoursePhase::Countdown);
        assert!(fleet.info().unwrap().finishes.is_empty());
        record_finishes(&mut fleet, 100, CoursePhase::Racing);
        assert_eq!(fleet.info().unwrap().finishes, [("ai-1".into(), 100)]);
        set_lap(0, 3.);
        record_finishes(&mut fleet, 150, CoursePhase::Result);
        assert_eq!(fleet.info().unwrap().finishes, [("ai-1".into(), 100)]);
    });
}

#[test]
fn license_42_latches_the_winning_team_and_orders_simultaneous_finishes() {
    let mut app = World::new();
    let mut fleet = license_trap_fixture(&mut app, "trap1");
    core::in_world(&mut app, || {
        set_lap(2, 3.);
        let lost = course_result(&mut fleet, 100);
        assert_eq!(lost.winner.as_deref(), Some("ai-1"));
        assert!(lost.failed && !lost.goals_met);
        set_lap(0, 3.);
        let later = course_result(&mut fleet, 200);
        assert_eq!(later.winner, lost.winner);
        assert_eq!(
            later.finishes,
            [("ai-1".into(), 100), ("local".into(), 200)]
        );
        for local in [false, true] {
            fleet.reset().unwrap();
            fleet.initialize().unwrap();
            set_lap(0, if local { 3. } else { 2. });
            set_lap(1, 3.);
            set_lap(2, 3.);
            let tie = course_result(&mut fleet, 300);
            assert_eq!(
                tie.winner.as_deref(),
                Some(if local { "local" } else { "ai-0" })
            );
            assert!(tie.goals_met && !tie.failed);
        }
    });
}

#[test]
fn team_school_only_accepts_the_teammate_first() {
    let mut app = World::new();
    let mut seed = license_trap_fixture(&mut app, "event:trap1");
    core::in_world(&mut app, || {
        let config = (*seed.config).clone();
        seed.reset().unwrap();
        for exam in ["school-15", "school-26"] {
            let mut config = config.clone();
            config.exam = exam.into();
            let mut fleet = ScenarioFleet::new(config).unwrap();
            for (local, winner, id) in [(false, 1, "ai-0"), (false, 2, "ai-1"), (true, 0, "local")]
            {
                fleet.initialize().unwrap();
                set_lap(0, if local { 3. } else { 1. });
                if !local {
                    set_lap(winner, 3.);
                }
                let result = course_result(&mut fleet, 9000);
                assert_eq!(result.winner.as_deref(), Some(id));
                assert_eq!(result.goals_met, winner == 1);
                assert_eq!(result.failed, winner != 1);
                fleet.reset().unwrap();
            }
        }
    });
}

#[test]
fn school_route_boost_applies_only_to_the_teammate_during_countdown() {
    let mut app = World::new();
    let mut seed = setup_route(&mut app, true);
    core::in_world(&mut app, || {
        let mut config = (*seed.config).clone();
        seed.reset().unwrap();
        config.exam = "school-15".into();
        let mut opponent = config.drivers[0].clone();
        opponent.team = 1;
        config.drivers.push(opponent);
        let mut fleet = ScenarioFleet::new(config).unwrap();
        fleet.initialize().unwrap();
        let move_across = |fleet: &mut ScenarioFleet, actor| {
            set_position(fleet, actor, V::new(0., 0., 150.));
            update_courses(fleet, 608);
        };
        move_across(&mut fleet, 1);
        move_across(&mut fleet, 0);
        assert!(fleet
            .actors
            .phase()
            .unwrap()
            .iter()
            .all(|actor| actor.boost.is_none()));

        fleet.reset().unwrap();
        std::sync::Arc::make_mut(&mut fleet.config).surfaces[1] = "event:boostAI2".into();
        fleet.initialize().unwrap();
        move_across(&mut fleet, 1);
        move_across(&mut fleet, 0);
        let actors = fleet.actors.phase().unwrap();
        assert_eq!(actors[0].boost.map(|b| b.started), Some(608));
        assert_eq!(actors[1].boost, None);
        assert!(actors[0].boosted(3608));
        assert!(!actors[0].boosted(3609));
        assert!(!actors[1].boosted(500));
        drop(actors);
        fleet.send(ScenarioRequest::boost(1, 1000, 4500));
        let actors = fleet.actors.phase().unwrap();
        assert!(actors[1].boosted(5500));
        assert!(!actors[1].boosted(5501));
    });
}

#[test]
fn school_rival_uses_authored_grid_and_first_finish() {
    let mut app = World::new();
    let mut seed = setup(&mut app);
    core::in_world(&mut app, || {
        let mut config = (*seed.config).clone();
        seed.reset().unwrap();
        config.exam = "school-22".into();
        config.drivers[0].start_slot = Some(1);
        config.drivers[0].start_tick = 7000;
        let mut fleet = ScenarioFleet::new(config).unwrap();
        fleet.initialize().unwrap();
        assert_eq!(fleet.observe().unwrap()[0].position.x.abs(), 2.);

        let before = fleet.info().unwrap();
        assert!(!before.goals_met && !before.failed);
        drive_only(&fleet, 999, 8000, false);
        assert_eq!(fleet.observe().unwrap()[0].speed, 0.);
        drive_only(&fleet, 1016, 8000, false);
        assert!(fleet.observe().unwrap()[0].speed > 0.);

        set_lap(0, 3.);
        let win = course_result(&mut fleet, 9000);
        assert_eq!(win.winner.as_deref(), Some("local"));
        assert!(win.goals_met && !win.failed);
        assert!(win.hits.is_empty());

        fleet.reset().unwrap();
        fleet.initialize().unwrap();
        set_lap(0, 1.);
        set_lap(1, 3.);
        fleet.record_hit(7, &["ai-0"]);
        let loss = course_result(&mut fleet, 9000);
        assert_eq!(loss.winner.as_deref(), Some("ai-0"));
        assert!(!loss.goals_met && loss.failed);
        assert_eq!(loss.hits, BTreeSet::from(["ai-0".into()]));
    });
}

fn trap(fleet: &mut ScenarioFleet, index: usize, phase: u32) -> Result<Option<TrapClaim>> {
    core::with_ecs_world(|world| {
        with_scenario_kernel(world, |params, kernel| {
            params.claim_trap(fleet, kernel, index, phase)
        })
    })
}

#[test]
fn trap_checks_actor_phase_tag_and_finish_before_consuming_a_slot() {
    let mut app = World::new();
    let mut fleet = license_trap_fixture(&mut app, "trap4");
    core::in_world(&mut app, || {
        assert_eq!(trap(&mut fleet, 3, 2), Err("Foreign trap actor"));
        assert_eq!(trap(&mut fleet, 1, 2).unwrap(), None);
        for slots in [[0, 1, 2, 1], [1, 1, 2, 3]] {
            assert_eq!(fleet.assign_traps(slots), Err("Invalid L1 trap actor"));
        }
        std::sync::Arc::make_mut(&mut fleet.config).drivers[1].team = 0;
        assert_eq!(
            fleet.assign_traps([1, 1, 2, 1]),
            Err("Invalid L1 trap actor")
        );
        std::sync::Arc::make_mut(&mut fleet.config).drivers[1].team = 1;
        fleet.assign_traps([1, 1, 2, 1]).unwrap();
        std::sync::Arc::make_mut(&mut fleet.config).surfaces[1] = "event:trap4".into();
        assert_eq!(trap(&mut fleet, 1, 2).unwrap(), None);
        std::sync::Arc::make_mut(&mut fleet.config).surfaces[1] = "trap4".into();
        assert_eq!(trap(&mut fleet, 1, 1).unwrap(), None);
        set_lap(2, 3.);
        assert_eq!(trap(&mut fleet, 1, 2).unwrap(), None);
        set_lap(2, 2.);
        assert_eq!(
            trap(&mut fleet, 1, 2).unwrap(),
            Some(TrapClaim { choices: 4 })
        );
        assert_eq!(trap(&mut fleet, 1, 2).unwrap(), None);
    });
}

#[test]
fn assigned_trap_only_fires_for_its_enemy_once_until_reset() {
    let mut app = World::new();
    let mut fleet = license_trap_fixture(&mut app, "trap1");
    core::in_world(&mut app, || {
        fleet.assign_traps([2, 1, 2, 1]).unwrap();
        fleet.assign_traps([1, 1, 2, 1]).unwrap();
        assert_eq!(trap(&mut fleet, 1, 2).unwrap(), None);
        assert_eq!(
            trap(&mut fleet, 2, 2).unwrap(),
            Some(TrapClaim { choices: 3 })
        );
        fleet.assign_traps([2, 1, 2, 1]).unwrap();
        assert_eq!(trap(&mut fleet, 2, 2).unwrap(), None);
        fleet.reset().unwrap();
        fleet.initialize().unwrap();
        fleet.assign_traps([1, 1, 2, 1]).unwrap();
        assert_eq!(trap(&mut fleet, 2, 2).unwrap(), None);
        assert_eq!(
            trap(&mut fleet, 1, 2).unwrap(),
            Some(TrapClaim { choices: 3 })
        );
    });
}

#[test]
fn fallback_stop_ends_at_deadline_and_yields_to_active_speed_effects() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        fleet.tick(100, false, false);
        fleet.actors.phase().unwrap()[0].shared.state.speed = 5.;
        fleet.send(ScenarioRequest::stop(0, 113, 100, 132));
        fleet.tick(116, false, false);
        assert_eq!(fleet.actors.phase().unwrap()[0].shared.state.speed, 0.);
        fleet.tick(132, false, false);
        assert!(fleet.actors.phase().unwrap()[0].shared.state.speed > 0.);
        fleet.send(ScenarioRequest::item(0, 3, 132, 164, false, 1));
        fleet.send(ScenarioRequest::stop(0, 113, 132, 212));
        for time in [148, 164] {
            fleet.tick(time, false, false);
            assert!(fleet.actors.phase().unwrap()[0].shared.state.speed > 0.);
        }
        fleet.tick(180, false, false);
        assert_eq!(fleet.actors.phase().unwrap()[0].shared.state.speed, 0.);
        fleet.send(ScenarioRequest::clear_item(0, 3));
        fleet.tick(196, false, false);
        assert!(fleet.actors.phase().unwrap()[0].shared.state.speed > 0.);
    });
}

#[test]
fn scenario_pose_and_actor_input_preserve_east_west_and_tilt() {
    use openkart_simulation::kart_basis::basis;

    let mut app = World::new();
    let fleet = setup(&mut app);
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let close = |actual: &[f64], expected: &[f64]| {
        assert_eq!(actual.len(), expected.len());
        for (&actual, &expected) in actual.iter().zip(expected) {
            assert!((actual - expected).abs() < 2e-6, "{actual} != {expected}");
        }
    };
    core::in_world(&mut app, || {
        for q in [
            [half, 0., 0., half],
            [half, 0., 0., -half],
            [0.5, 0.5, 0.5, 0.5],
            [0.8, 0.2, 0.4, 0.4],
        ] {
            let rows = basis(q);
            let right = [rows[0][0], rows[2][0], -rows[1][0]];
            let forward = [-rows[0][1], -rows[2][1], rows[1][1]];
            let up = [rows[0][2], rows[2][2], -rows[1][2]];
            let mut view = shared::RenderView::default();
            {
                let mut actors = fleet.actors.phase().unwrap();
                let state = &mut actors[0].shared.state;
                state.matrix = std::array::from_fn(|i| rows[i / 3][i % 3]);
                state.position = V::read(&[0., 0., 0.]);
                view.input_with_affect(state, 0, 0, None);
                state.position = V::read(&[forward[0], -forward[2], forward[1]]);
                let input = view.input_with_affect(state, 100, 0, None);
                assert!(input[0] > 9.999 && input[0] < 10.001);
                let world = [
                    right[0], right[1], right[2], 0., up[0], up[1], up[2], 0., forward[0],
                    forward[1], forward[2], 0., forward[0], forward[1], forward[2], 1.,
                ];
                close(&input[12..28], &world);
                let mut affect = [0.; 16];
                for i in [0, 5, 10, 15] {
                    affect[i] = 1.;
                }
                let input = view.input_with_affect(state, 100, 0, Some(affect));
                close(&input[12..28], &world);
            }
            core::with_ecs_world(|world| {
                let pose = fleet.pose(world, 1).unwrap();
                let mut access = SystemState::<ScenarioParams>::new(world);
                let mut params = access.get_mut(world);
                assert_eq!(params.pose(&fleet, 1), Some(pose));
                let input = params.actor_input(&fleet, 1, 100, None).unwrap();
                close(&input[12..15], &right);
                close(&input[16..19], &up);
                close(&input[20..23], &forward);
                close(&input[24..27], &forward);
            });
            let observed = fleet.observe().unwrap();
            for (column, actual) in [(0, observed[0].item_right), (2, observed[0].item_up)] {
                close(
                    &actual,
                    &[rows[0][column], rows[1][column], rows[2][column]],
                );
            }
            let actors = fleet.actors.phase().unwrap();
            let out = basis(actors[0].shared.state.presentation_quaternion());
            for (actual, expected) in out.iter().zip(rows) {
                close(actual, &expected);
            }
        }
    });
}

#[test]
fn force_zone_caches_entry_velocity_and_expires_at_the_affect_deadline() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        {
            let mut actors = fleet.actors.phase().unwrap();
            let actor = &mut actors[0];
            actor.shared.state.velocity = axis(&actor.shared.state.matrix, 1).scale(-10.);
        }
        fleet.send(ScenarioRequest::force_zone(0, 100, 500));
        let mut actors = fleet.actors.phase().unwrap();
        let actor = &mut actors[0];
        let (start, end, _) = actor.force_zone.unwrap();
        assert_eq!((start, end), (100., 600.));
        actor.shared.state.velocity = V::default();
        assert_eq!(actor.force_zone_speed_delta(0.125, 225), -10.);
        assert_eq!(actor.force_zone_speed_delta(0.25, 725), -10.);
        assert_eq!(actor.force_zone_speed_delta(0.125, 850), 0.);
        assert!(actor.force_zone.is_none());
    });
}
#[test]
fn item_route_samples_use_native_coordinates() {
    use crate::race_items::geometry;
    let mut world = World::new();
    let _fleet = setup(&mut world);
    core::with_kernel(&mut world, |kernel| {
        let expected = [0., -25., 0.];
        assert_eq!(geometry::route_ahead(kernel, 0, 25.)?, expected);
        assert_eq!(geometry::cloud_position(kernel, 0, 25.)?, Some(expected));
        assert_eq!(geometry::stage_route(kernel, [0.; 3], 25.)?, expected);
        Ok(())
    })
    .unwrap();
}

fn incoming_player() {
    let body = [
        -1., 0., 0., 10., 0., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 1., 0.,
    ];
    core::buffer(1, 0, 0, 0, body.len(), Some(&body)).unwrap();
    core::buffer(1, 0, 0, 256, 3, Some(&[100., 0.7, 1.4])).unwrap();
}

#[test]
fn story_tick_applies_player_impulse_once_and_starts_push_on_next_drive() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        incoming_player();
        let speed = || core::buffer(1, 0, 0, 3, 1, None).unwrap()[0];
        fleet.tick(0, false, true);
        fleet.tick(10, true, false);
        assert_eq!(speed(), 10.);
        let hit = fleet.tick(20, true, true);
        assert_eq!(fleet.contacts, 1);
        assert!((speed() - 3.).abs() < 1e-4);
        assert_eq!(hit[0].contact_at, Some(0));
        fleet.tick(20, true, true);
        assert_eq!(fleet.contacts, 1);
        let next = fleet.tick(30, true, true);
        assert_eq!(next[0].contact_at, Some(30));
        assert_eq!(fleet.contacts, 2);
        fleet.tick(40, false, true);
        assert_eq!(fleet.contacts, 2);
    });
}

#[test]
fn player_impulses_repeat_but_do_not_refresh_the_route_push() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        // A player one metre to the left, driving into an equal-mass stationary NPC.
        incoming_player();
        fleet.actors.phase().unwrap()[0].source.accel = 0.;
        for (tick, expected_speed, started) in [(100, 3., 0), (125, 0.9, 125), (150, 0.27, 125)] {
            let rows = fleet.tick(tick, true, true);
            assert_eq!(rows[0].contact_at, Some(started));
            let speed = core::buffer(1, 0, 0, 3, 1, None).unwrap()[0];
            assert!((speed - expected_speed).abs() < 1e-5, "{speed}");
            let c = fleet.actors.phase().unwrap()[0].contact.unwrap();
            assert_eq!(c.strength, 21.5);
        }
    });
}

#[test]
fn route_contact_halves_motion_but_not_cruising_speed_or_stop_distance() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        fleet.tick(100, true, false);
        {
            let mut actors = fleet.actors.phase().unwrap();
            let a = &mut actors[0];
            a.source.speed = 40.;
            a.shared.state.speed = 40.;
            a.begin_contact(0, V::new(-1., 0., 0.), V::new(20., 0., 0.));
            assert_eq!(a.contact.unwrap().started, 0);
        }
        fleet.tick(125, true, false);
        {
            let mut actors = fleet.actors.phase().unwrap();
            let a = &mut actors[0];
            let c = a.contact.unwrap();
            assert_eq!(c.started, 125);
            assert_eq!(a.shared.state.speed, 40.);
            assert_eq!(a.shared.state.velocity.length(), 20.);
            assert_eq!(a.shared.state.position.y, -0.5);
            assert_eq!(c.route_push(375).x, f(0.2));
            a.shared.state.force_stop = true;
        }
        fleet.tick(150, true, false);
        {
            let mut actors = fleet.actors.phase().unwrap();
            let a = &mut actors[0];
            assert_eq!(a.shared.state.speed, f(39.8));
            assert_eq!(a.shared.state.velocity.length(), f(19.9));
            assert!(
                (a.shared.state.position.y + 1.495).abs() < 1e-5,
                "{:?}",
                a.shared.state.position.values()
            );
            assert!((a.shared.state.position.x - 0.038).abs() < 1e-5);
            a.tick_contact(625);
            assert!(a.contact.unwrap().route_push(625).zero());
            a.tick_contact(626);
            assert!(a.contact.is_none());
        }
    });
}

#[test]
fn fleet_only_pairs_moving_ex_cars_and_does_not_restart_same_contact() {
    let mut app = World::new();
    let mut fleet = license_trap_fixture(&mut app, "event:trap1");
    core::in_world(&mut app, || {
        for (tick, ex, other_speed, expected) in [
            (100, false, 10., false),
            (101, true, 0., false),
            (102, true, 100., false),
            (103, true, 10., true),
            (104, true, 11., true),
        ] {
            {
                let mut actors = fleet.actors.phase().unwrap();
                for (i, a) in actors.iter_mut().take(2).enumerate() {
                    a.source.ex = ex;
                    a.ex_started_at = ex.then_some(100);
                    a.shared.state.position = V::new(i as f64, 0., 0.);
                    a.shared.state.velocity =
                        V::new(0., if i == 0 { 10. } else { other_speed }, 0.);
                }
            }
            // Driving would overwrite the velocity pair under test.
            let config = fleet.config.clone();
            core::with_ecs_world(|world| {
                with_scenario_kernel(world, |params, kernel| {
                    let mut actors = params.actors.phase(&fleet.actors)?;
                    fleet.finish_step(
                        &mut actors,
                        &mut world_with(&config, kernel),
                        tick,
                        100,
                        true,
                        false,
                    )
                })
            })
            .unwrap();
            let mut actors = fleet.actors.phase().unwrap();
            assert!(actors[2].contact.is_none());
            for a in actors.iter_mut().take(2) {
                assert_eq!(a.contact.is_some(), expected);
                if expected {
                    a.tick_contact(tick);
                    let c = a.contact.unwrap();
                    assert_eq!(c.strength, 15.);
                    assert_eq!(c.started, 103);
                }
            }
        }
        let mut actors = fleet.actors.phase().unwrap();
        let a = &mut actors[0];
        a.begin_contact(0, V::new(1., 0., 0.), V::default());
        assert_eq!(a.contact.unwrap().started, 0);
        assert_eq!(a.contact.unwrap().strength, 25.);
    });
}

#[test]
fn ex_contact_separates_route_multiplier_from_frame_push() {
    let mut app = World::new();
    let fleet = setup(&mut app);
    core::in_world(&mut app, || {
        let mut actors = fleet.actors.phase().unwrap();
        let a = &mut actors[0];
        a.source.ex = true;
        let forward = V::new(1., 0., 0.);
        a.shared.state.velocity = forward.scale(20.);
        a.begin_contact(0, forward, V::default());
        assert_eq!(a.ex_contact_factor(100), 1.);
        a.tick_contact(100);
        for (elapsed, factor) in [(0, 1.), (250, 0.75), (500, 0.5), (750, 0.75), (1000, 1.)] {
            a.tick_contact(100 + elapsed);
            assert_eq!(a.ex_contact_factor(100 + elapsed), factor);
            let c = a.contact.unwrap();
            assert!((c.ex_push(forward, 0.025).x + 0.075).abs() < 1e-6);
            assert!((c.ex_push(forward.scale(-1.), 0.025).x + 0.00075).abs() < 1e-6);
        }
        a.shared.state.velocity = forward.scale(-20.);
        assert_eq!(a.ex_contact_factor(600), 1.5);
        a.tick_contact(1101);
        assert!(a.contact.is_none());
    });
}

fn ex_path_fleet(seed: &mut ScenarioFleet, direction: V) -> ScenarioFleet {
    let mut config = (*seed.config).clone();
    seed.reset().unwrap();
    config.drivers[0].ex = true;
    config.paths = vec![Path {
        points: (0..40)
            .map(|i| shared::Point {
                position: direction.scale((i as f64 - 15.) * 5.),
                direction,
            })
            .collect(),
        lap_markers: vec![0, 39],
    }]
    .into();
    let mut fleet = ScenarioFleet::new(config).unwrap();
    fleet.initialize().unwrap();
    fleet
}

#[test]
fn ex_start_uses_the_first_eligible_tick_and_ends_before_the_two_second_step() {
    let mut app = World::new();
    let mut seed = setup(&mut app);
    core::in_world(&mut app, || {
        let mut fleet = ex_path_fleet(&mut seed, V::new(0., -1., 0.));
        for (base, start_tick) in [(1000, 100), (0, -900)] {
            fleet.reset().unwrap();
            fleet.initialize().unwrap();
            fleet.actors.phase().unwrap()[0].source.start_tick = start_tick;
            for (now, status, speed) in [
                (899, 0, 0.),
                (900, 1, 0.),
                (1900, 1, 4.),
                (2899, 1, 7.996),
                (2900, 0, 7.998),
                (2901, 0, 8.),
            ] {
                if base == 0 {
                    fleet.tick(now, true, false);
                } else {
                    drive_only(&fleet, now, base, false);
                }
                let actors = fleet.actors.phase().unwrap();
                let s = &actors[0].shared.state;
                assert_eq!(s.status, status, "{now}");
                assert!((s.speed - speed).abs() < 1e-5, "{now}: {}", s.speed);
                if now == 900 {
                    assert_eq!(s.path_index, 15);
                    assert!(s.velocity.zero());
                }
            }
        }
    });
}

#[test]
fn ex_boost_uses_the_incoming_turn_status_and_expires_after_motion() {
    let mut app = World::new();
    let mut seed = setup(&mut app);
    core::in_world(&mut app, || {
        let mut fleet = ex_path_fleet(&mut seed, V::new(0., -1., 0.));
        fleet.tick(100, true, false);
        {
            let mut actors = fleet.actors.phase().unwrap();
            let s = &mut actors[0].shared.state;
            s.speed = 17.;
            s.turning = true;
            s.turn_started_at = 0;
        }
        fleet.tick(1100, true, false);
        assert_eq!(fleet.actors.phase().unwrap()[0].shared.state.speed, 18.);
        fleet.tick(3000, true, false);
        {
            let actors = fleet.actors.phase().unwrap();
            let a = &actors[0];
            assert_eq!(a.shared.state.status, 2);
            assert_eq!(a.shared.state.speed, 10.);
        }
        fleet.send(ScenarioRequest::boost(0, 3000, 2000));
        for (now, speed, active) in [
            (4000, 12., true),
            (5000, 14.6, true),
            (5200, 15., false),
            (5300, 10., false),
        ] {
            fleet.tick(now, true, false);
            let actors = fleet.actors.phase().unwrap();
            let a = &actors[0];
            assert!(
                (a.shared.state.speed - speed).abs() < 1e-5,
                "{now}: {}",
                a.shared.state.speed
            );
            assert_eq!(a.boost.is_some(), active);
            assert_eq!(a.shared.state.status, if active { 3 } else { 0 });
        }
    });
}

#[test]
fn ex_boost_preserves_overspeed_until_normal_driving_resumes() {
    let mut app = World::new();
    let mut seed = setup(&mut app);
    core::in_world(&mut app, || {
        let mut fleet = ex_path_fleet(&mut seed, V::new(0., -1., 0.));
        fleet.tick(100, true, false);
        fleet.actors.phase().unwrap()[0].shared.state.speed = 16.;
        fleet.send(ScenarioRequest::boost(0, 100, 1000));
        for (now, speed) in [(200, 16.4), (1200, 16.4), (1300, 10.)] {
            fleet.tick(now, true, false);
            assert_eq!(
                fleet.actors.phase().unwrap()[0].shared.state.speed,
                f(speed)
            );
        }
    });
}

#[test]
fn ex_surface_cancels_boost_only_on_activation_before_accelerating() {
    let mut app = World::new();
    let mut seed = setup(&mut app);
    core::in_world(&mut app, || {
        for (tag, status, factor) in [("JM100", 14, 1.5), ("BS1.5", 13, 1.5), ("DJ", 15, 2.)] {
            let mut fleet = ex_path_fleet(&mut seed, V::new(0., -1., 0.));
            fleet.tick(100, true, false);
            std::sync::Arc::make_mut(&mut fleet.config).road_surfaces[0] = tag.into();
            fleet.send(ScenarioRequest::boost(0, 100, 3000));
            fleet.tick(200, true, false);
            {
                let actors = fleet.actors.phase().unwrap();
                let a = &actors[0];
                assert_eq!(a.boost, None);
                assert_eq!(a.shared.state.status, status);
                assert_eq!(a.shared.state.surface_factor, factor);
                assert_eq!(a.shared.state.speed, f(0.2));
            }
            fleet.send(ScenarioRequest::boost(0, 200, 3000));
            fleet.tick(300, true, false);
            let actors = fleet.actors.phase().unwrap();
            assert_eq!(actors[0].boost.map(|b| b.started), Some(200));
            assert_eq!(actors[0].shared.state.surface_factor, 1.);
            drop(actors);
            fleet.reset().unwrap();
        }
    });
}

#[test]
fn ex_coasting_at_zero_speed_still_advances_downhill_and_zero_dt_clears_velocity() {
    let mut app = World::new();
    let mut seed = setup(&mut app);
    core::in_world(&mut app, || {
        let downhill = V::new(0., -0.8, -0.6);
        let mut fleet = ex_path_fleet(&mut seed, downhill);
        fleet.tick(100, true, false);
        {
            let mut actors = fleet.actors.phase().unwrap();
            let a = &mut actors[0];
            a.shared.state.direction = downhill;
            a.apply_speed_effect(
                SpeedSource::PauseAcceleration {
                    item: 104,
                    event: 1,
                },
                100,
                500,
            );
        }
        let frame = fleet.tick(200, true, false);
        let position = {
            let actors = fleet.actors.phase().unwrap();
            let s = &actors[0].shared.state;
            assert_eq!(s.speed, 0.);
            assert!((s.position.length() - 0.36).abs() < 1e-5);
            assert!((s.velocity.length() - 3.6).abs() < 1e-5);
            s.position
        };
        assert!(fleet.tick(200, true, false) == frame);
        drive_only(&fleet, 200, 0, false);
        let actors = fleet.actors.phase().unwrap();
        assert_eq!(actors[0].shared.state.position, position);
        assert!(actors[0].shared.state.velocity.zero());
    });
}

#[test]
fn ex_uses_the_previous_route_slope_until_forced_to_stop() {
    let mut app = World::new();
    let mut seed = setup(&mut app);
    core::in_world(&mut app, || {
        let uphill = V::new(0., -0.8, 0.6);
        let mut fleet = ex_path_fleet(&mut seed, uphill);
        fleet.tick(100, true, false);
        {
            let mut actors = fleet.actors.phase().unwrap();
            let s = &mut actors[0].shared.state;
            s.status = 0; // Isolate the slope at cruising speed.
            s.speed = 10.;
        }
        fleet.tick(200, true, false);
        {
            let mut actors = fleet.actors.phase().unwrap();
            let s = &mut actors[0].shared.state;
            assert_eq!(s.direction, uphill);
            assert!((s.position.length() - 1.).abs() < 1e-5);
            s.corner_factor = 1.;
        }
        fleet.tick(300, true, false);
        let factor = {
            let mut actors = fleet.actors.phase().unwrap();
            let s = &mut actors[0].shared.state;
            assert_eq!(s.speed, 10.);
            assert!((s.position.length() - 1.64).abs() < 1e-5);
            assert!(s.slope_accumulator > 6.);
            s.force_stop = true;
            s.slope_accumulator
        };
        {
            let mut actors = fleet.actors.phase().unwrap();
            let a = &mut actors[0];
            a.apply_speed_effect(SpeedSource::Contact, 300, 800);
            a.update_speed_effects(0., 300);
            assert_eq!(a.shared.state.acceleration_eased_factor, 0.5);
        }
        fleet.tick(400, true, false);
        let actors = fleet.actors.phase().unwrap();
        let s = &actors[0].shared.state;
        assert_eq!(s.slope_accumulator, factor);
        assert_eq!(s.speed, f(9.8));
        assert!((s.position.length() - 2.62).abs() < 1e-5);
    });
}

#[test]
fn ex_path_observation_precedes_scenario_contact_offset() {
    let mut app = World::new();
    let mut seed = setup(&mut app);
    core::in_world(&mut app, || {
        let mut fleet = ex_path_fleet(&mut seed, V::new(0., -1., 0.));
        fleet.tick(100, true, false);
        fleet.send(ScenarioRequest::boost(0, 100, 3000));
        {
            let mut actors = fleet.actors.phase().unwrap();
            let actor = &mut actors[0];
            actor.begin_contact(0, V::new(-1., 0., 0.), V::new(260., 0., 0.));
            actor.tick_contact(100);
        }
        let row = &json!(fleet.tick(350, true, false))[0];
        assert_eq!(row["speed"], 1.);
        assert_eq!(row["boostAt"], 100);
        assert_eq!(row["contactAt"], 100);
        assert_eq!(row["position"], json!(V::new(3.75, -0.25, 0.)));
        let state = &row["state"];
        assert_eq!(state["position"], json!(V::new(0., -0.25, 0.)));
        assert_eq!(state["pathIndex"], 15);
        assert_eq!(state["cornerFactor"], f(0.7));
        assert_eq!(state["contacting"], true);
        assert_eq!(state["contactDirection"], json!(V::new(1., 0., 0.)));
        assert_eq!(state["contactDeadline"], 1100);
        assert_eq!(state["contactStrength"], 150.);
        assert_eq!(state["boosting"], true);
        for removed in ["suppressTurnStatus", "lateral", "easedFactor"] {
            assert!(state.get(removed).is_none());
        }
        assert_eq!(state["turnOffset"], 0.);
        assert_eq!(state["turning"], false);
        // A latched turn changes the facing direction without steering the route sample itself.
        {
            let mut actors = fleet.actors.phase().unwrap();
            let a = &mut actors[0];
            a.contact = None;
            a.shared.state.position = V::new(0., -0.25, 0.);
            a.shared.state.turning = true;
            a.shared.state.turn_started_at = 100;
            a.shared.state.left = true;
        }
        fleet.tick(1100, true, false);
        let actors = fleet.actors.phase().unwrap();
        let turned = &actors[0].shared.state;
        assert_eq!(turned.turn_offset, f(0.6));
        assert_eq!(turned.position.x, 0.);
        assert_eq!(turned.direction, V::new(0., -1., 0.));
        assert!(axis(&turned.matrix, 1).x.abs() > 0.1);
    });
}

fn placements(fleet: &ScenarioFleet, kind: PlacementKind) -> ItemPlacements {
    core::with_ecs_world(|world| {
        with_scenario_kernel(world, |params, kernel| {
            params.item_placements(fleet, kernel, 0, kind)
        })
    })
    .unwrap()
}

#[test]
fn items_and_drivers_prefer_the_lower_moving_road() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        // Static road at y = 0, moving road at y = -1.
        assert_eq!(core::batch(&[47, 46], &[2., 1., 0.]).unwrap(), [0.; 2]);
        core::buffer(2, 1, 0, 0, 8, Some(&[0., 0., 1., 0., 0., 0., 1., 0.])).unwrap();
        core::buffer(2, 0, 0, 40, 1, Some(&[1.])).unwrap();
        core::buffer(7, 0, 0, 0, 1, Some(&[1.])).unwrap();
        assert_eq!(core::batch(&[6], &[1.]).unwrap(), [0.]);
        let road = [
            -100., -1., -100., 0., -1., 100., 100., -1., -100., 0., 1., 0., 0., 0., 0., 0., 0., 0.,
        ];
        core::buffer(5, 1, 0, 0, road.len(), Some(&road)).unwrap();
        std::sync::Arc::make_mut(&mut fleet.config).moving_roads = vec![0];
        let ItemPlacements::Ground(Some(point)) = placements(&fleet, PlacementKind::Ground) else {
            panic!("Missing ground placement");
        };
        // Ground placements are returned in AI coordinates (Z up).
        assert!((point[2] + 1.).abs() < 1e-5, "{point:?}");
        fleet.reset().unwrap();
        fleet.initialize().unwrap();
        fleet.tick(100, true, false);
        {
            let mut actors = fleet.actors.phase().unwrap();
            assert!((actors[0].shared.state.position.z + 1.).abs() < 1e-5);
            actors[0].shared.state.position.z = 0.;
        }
        fleet.tick(125, true, false);
        let actors = fleet.actors.phase().unwrap();
        // The fall limiter takes one step toward the lower moving surface.
        assert!((actors[0].shared.state.position.z + 0.025).abs() < 1e-5);
    });
    core::with_kernel(&mut app, |kernel| {
        let mut world = world_with(&fleet.config, kernel);
        let hit = world
            .course_ray(V::new(0., 1., 0.), V::new(0., -4., 0.))?
            .unwrap();
        assert_eq!(hit.fraction, 0.5);
        Ok(())
    })
    .unwrap();
}

#[test]
fn scenario_mines_project_three_lateral_points_onto_the_road() {
    let mut app = World::new();
    let fleet = setup(&mut app);
    core::in_world(&mut app, || {
        let read = || {
            let ItemPlacements::Mines(points) = placements(&fleet, PlacementKind::Mines) else {
                panic!("Missing mine placements");
            };
            points
        };
        let assert_points = |actual: [Option<[f64; 3]>; 3], expected: [Option<f64>; 3]| {
            for (point, x) in actual.into_iter().zip(expected) {
                assert_eq!(point.map(|p| p[0]), x);
                if let Some([_, y, z]) = point {
                    assert!(y.abs() < 1e-6 && z.abs() < 1e-6);
                }
            }
        };
        assert_points(read(), [Some(6.), Some(0.), Some(-6.)]);
        let ItemPlacements::Ground(Some(point)) = placements(&fleet, PlacementKind::Ground) else {
            panic!("Missing ground placement");
        };
        assert!(point.iter().all(|value| value.abs() < 1e-5));
        set_position(&fleet, 0, V::new(50., 0., 0.));
        assert_points(read(), [None, Some(50.), Some(44.)]);
        set_position(&fleet, 0, V::new(70., 0., 0.));
        assert_eq!(
            placements(&fleet, PlacementKind::Ground),
            ItemPlacements::Ground(None)
        );
        assert_points(read(), [None; 3]);
    });
}
#[test]
fn npc_route_crossing_does_not_dispatch_or_reject_local_rider_item_callbacks() {
    let mut app = World::new();
    let fleet = setup_route(&mut app, true);
    core::in_world(&mut app, || {
        // Driving would replace the previous position needed for this crossing.
        set_position(&fleet, 0, V::new(0., 0., 150.));
        update_courses(&fleet, 100);
        assert_eq!(first_route_tag(&fleet).unwrap(), "event:swaterbomb");
        assert!(!fleet.observe().unwrap()[0].boosting());
        assert_eq!(
            json!(fleet.observe().unwrap())[0]["route"]["section"],
            json!(1.)
        );
    });
}
#[test]
fn missing_route_bindings_reject_admission_and_never_become_an_empty_surface() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        let mut config = (*fleet.config).clone();
        config.surfaces.clear();
        let mut unbound = ScenarioFleet::new(config).unwrap();
        assert_eq!(
            unbound.initialize(),
            Err("Invalid native route surface bindings")
        );
        assert!(!unbound.ready);
        // Exercise the defensive consumer check even if a caller violates
        // the immutable-after-admission configuration contract.
        std::sync::Arc::make_mut(&mut fleet.config).surfaces.clear();
        assert_eq!(
            first_route_tag(&fleet),
            Err("Scenario route surface binding missing")
        );
    });
}
#[test]
fn missing_road_tags_reject_scenario_admission_before_actor_creation() {
    let mut app = World::new();
    let fleet = setup(&mut app);
    core::in_world(&mut app, || {
        let mut config = (*fleet.config).clone();
        config.road_surfaces.clear();
        let mut unbound = ScenarioFleet::new(config).unwrap();
        assert_eq!(
            unbound.initialize(),
            Err("Native road surface bindings do not cover uploaded descriptors")
        );
        assert!(!unbound.ready);
    });
}
#[test]
fn late_hits_sample_shared_motion_at_each_actor_age_and_return_to_ground() {
    let mut app = World::new();
    let mut fleet = license_trap_fixture(&mut app, "trap1");
    core::in_world(&mut app, || {
        let anchor = [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 4., 5., 2., 1.,
        ];
        for (index, at) in [(0, 10000), (1, 10400)] {
            fleet.send(ScenarioRequest::affect(
                index,
                Effect {
                    at,
                    until: at + 2500,
                    scene: 9,
                    node: 4,
                    banana: false,
                    anchor,
                    fall: false,
                },
            ));
        }
        let mut actors = fleet.actors.phase().unwrap();
        for (actor, age) in actors.iter_mut().zip([600., 200.]).take(2) {
            assert!(actor
                .update_affect(10600, |scene, node, elapsed| {
                    assert_eq!((scene, node, elapsed), (9, 4, age));
                    let mut motion = anchor;
                    motion[12..15].copy_from_slice(&[0., 0., elapsed / 100.]);
                    Ok(motion)
                })
                .unwrap());
            assert_eq!(actor.shared.state.position.z, 2. + age / 100.);
            assert!(!actor
                .update_affect(13000, |_, _, _| panic!("expired effect sampled"))
                .unwrap());
            assert_eq!(actor.shared.state.position.values(), [4., 5., 2.]);
            assert!(actor.affect_basis.is_none());
        }
    });
}

#[test]
fn magnet_pulls_for_one_tick_and_never_starts_a_booster() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        fleet.tick(100, false, false);
        let (before, force, mass, accel) = {
            let actors = fleet.actors.phase().unwrap();
            let a = &actors[0];
            (
                a.shared.state.speed,
                axis(&a.shared.state.matrix, 1).scale(-4000.).course(),
                a.source.mass,
                a.source.accel,
            )
        };
        fleet.send(ScenarioRequest::pull(0, force.values()));
        fleet.tick(116, false, false);
        let actors = fleet.actors.phase().unwrap();
        let actor = &actors[0];
        assert!(actor.pull.is_none() && actor.boost.is_none());
        assert!((actor.shared.state.speed - before - (accel + 4000. / mass) * 0.016).abs() < 0.001);
    });
}

#[test]
fn route_slowdowns_limit_cruise_without_scaling_low_speed_or_recovery() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        let mut now = 100;
        fleet.tick(now, false, false);
        for item in [3, 99, 108, 112, 131, 132, 136] {
            let hit = || ScenarioRequest::item(0, item, now, now + 48, false, 7);
            fleet.send(hit());
            fleet.send(hit());
            for (speed, expected) in [(2., 2.032), (9., 5.), (5., 5.032)] {
                fleet.actors.phase().unwrap()[0].shared.state.speed = speed;
                now += 16;
                fleet.tick(now, false, false);
                let actors = fleet.actors.phase().unwrap();
                let a = &actors[0];
                assert!(
                    (a.shared.state.speed - expected).abs() < 0.001,
                    "{item} at {now}"
                );
                assert_eq!(a.shared.state.acceleration_eased_factor, 1., "{item}");
            }
        }
    });
}

#[test]
fn route_ufo_clamps_once_when_boost_crosses_the_limit_then_emp_releases_it() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        fleet.tick(100, false, false);
        fleet.send(ScenarioRequest::boost(0, 100, 500));
        fleet.actors.phase().unwrap()[0].shared.state.speed = 5.;
        for until in [132, 500] {
            fleet.send(ScenarioRequest::item(0, 3, 100, until, false, 1));
        }
        for (time, expected) in [(116, 5.032), (132, 5.), (148, 5.032)] {
            fleet.tick(time, false, false);
            let actors = fleet.actors.phase().unwrap();
            assert!((actors[0].shared.state.speed - expected).abs() < 0.001);
            assert!(actors[0].boosted(time));
        }
        fleet.send(ScenarioRequest::clear_item(0, 3));
        fleet.tick(164, false, false);
        let actors = fleet.actors.phase().unwrap();
        assert!(actors[0]
            .speed_effects
            .iter()
            .all(|(source, _)| source.item() != Some(3)));
        assert_eq!(actors[0].route_limit, None);
        assert!((actors[0].shared.state.speed - 5.064).abs() < 0.001);
    });
}

#[test]
fn route_area_ufo_and_lockdown_do_not_change_ordinary_driving() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        fleet.tick(100, false, false);
        fleet.actors.phase().unwrap()[0].shared.state.speed = 5.;
        for (item, phase) in [
            (26, "hit"),
            (26, "bonus"),
            (26, "area"),
            (104, "sub"),
            (117, "sub"),
        ] {
            fleet.send(ScenarioRequest::item(
                0,
                item,
                100,
                3100,
                phase == "area",
                1,
            ));
        }
        fleet.tick(116, false, false);
        let actors = fleet.actors.phase().unwrap();
        let a = &actors[0];
        assert!(a.speed_effects.is_empty());
        assert_eq!(a.route_limit, None);
        assert!((a.shared.state.speed - 5.032).abs() < 0.001);
    });
}

#[test]
fn ex_lockdown_clear_waits_for_the_other_rocket() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        fleet.actors.phase().unwrap()[0].source.ex = true;
        for item in [104, 117] {
            fleet.send(ScenarioRequest::item(0, item, 0, 3000, false, 7));
        }
        assert_eq!(
            fleet.actors.phase().unwrap()[0]
                .shared
                .state
                .acceleration_eased_factor,
            1.
        );
        for (item, remaining) in [(117, 1), (117, 1), (104, 0)] {
            fleet.send(ScenarioRequest::clear_item(0, item));
            let mut actors = fleet.actors.phase().unwrap();
            let a = &mut actors[0];
            assert_eq!(a.speed_effects.len(), remaining);
            let accel = a.update_speed_effects(0.016, 16);
            assert_eq!(accel, if remaining > 0 { 0. } else { 2. });
        }
    });
}

#[test]
fn ex_lockdown_waits_for_the_last_cast_before_resuming_drag_recovery() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        fleet.actors.phase().unwrap()[0].source.ex = true;
        let hit = |item, id, until| ScenarioRequest::item(0, item, 0, until, false, id);
        for cmd in [
            hit(104, 1, 200),
            hit(104, 2, 300),
            hit(117, 1, 400),
            hit(117, 1, 400),
        ] {
            fleet.send(cmd);
        }
        {
            let actors = fleet.actors.phase().unwrap();
            let a = &actors[0];
            assert_eq!(a.speed_effects.len(), 3);
            assert_eq!(a.shared.state.acceleration_eased_factor, 1.);
        }
        fleet.send(hit(112, 3, 100));
        let mut actors = fleet.actors.phase().unwrap();
        let a = &mut actors[0];
        for now in [99, 100, 200, 300, 399] {
            assert_eq!(a.update_speed_effects(0.1, now), 0.);
            assert_eq!(a.shared.state.acceleration_eased_factor, 0.5);
        }
        assert_eq!(a.update_speed_effects(0.1, 400), 2.);
        assert!((a.shared.state.acceleration_eased_factor - 0.5025).abs() < 0.00001);
    });
}

#[test]
fn route_each_expiry_resets_the_current_limit_and_emp_only_removes_ufo() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        let hit = |item, at, until| ScenarioRequest::item(0, item, at, until, false, 1);
        let emp = || ScenarioRequest::clear_item(0, 3);
        let limit = |fleet: &ScenarioFleet| fleet.actors.phase().unwrap()[0].route_limit;
        fleet.tick(100, false, false);
        fleet.send(hit(112, 100, 132));
        fleet.send(hit(3, 100, 164));
        assert_eq!(limit(&fleet), Some(2.5));
        fleet.tick(132, false, false);
        assert_eq!(limit(&fleet), None);
        // The UFO is still active, so its expiry restores even a newer limit.
        fleet.send(hit(99, 132, 196));
        assert_eq!(limit(&fleet), Some(5.));
        fleet.tick(164, false, false);
        assert_eq!(limit(&fleet), None);
        fleet.send(hit(131, 164, 220));
        fleet.send(emp());
        assert_eq!(limit(&fleet), Some(5.));
        fleet.send(hit(26, 164, 300));
        fleet.send(hit(3, 164, 250));
        assert_eq!(limit(&fleet), Some(2.5));
        fleet.send(emp());
        assert_eq!(limit(&fleet), None);
        let actors = fleet.actors.phase().unwrap();
        assert!(actors[0]
            .speed_effects
            .iter()
            .all(|(source, _)| source.item() != Some(3)));
        assert_eq!(actors[0].shared.state.acceleration_eased_factor, 1.);
    });
}

#[test]
fn ex_ufo_and_rockets_keep_independent_drag_and_eased_recovery() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        fleet.actors.phase().unwrap()[0].source.ex = true;
        for (item, until) in [(3, 100), (131, 200), (132, 300)] {
            fleet.send(ScenarioRequest::item(0, item, 0, until, false, 1));
        }
        let mut actors = fleet.actors.phase().unwrap();
        let a = &mut actors[0];
        assert_eq!(a.route_limit, None);
        assert_eq!(a.shared.state.acceleration_eased_factor, 0.125);
        a.source.accel = 80.;
        a.update_speed_effects(1., 100);
        assert_eq!(a.shared.state.acceleration_eased_factor, 0.25);
        a.update_speed_effects(1., 200);
        assert_eq!(a.shared.state.acceleration_eased_factor, 0.5);
        a.update_speed_effects(0.125, 300);
        assert_eq!(a.shared.state.acceleration_eased_factor, 0.625);
    });
}

#[test]
fn route_snowmen_limit_boost_then_restore_the_base_cap_on_first_expiry() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        fleet.tick(100, false, false);
        fleet.send(ScenarioRequest::boost(0, 100, 500));
        fleet.actors.phase().unwrap()[0].shared.state.speed = 12.;
        fleet.send(ScenarioRequest::contact_drag(0, 500));
        let hit = |id, at, until| ScenarioRequest::item(0, 112, at, until, false, id);
        for _ in 0..2 {
            fleet.send(hit(1, 100, 164));
        }
        for (time, expected) in [(116, 5.), (132, 5.032), (148, 2.5), (164, 2.532)] {
            if time == 148 {
                fleet.send(hit(2, 132, 300));
            }
            fleet.tick(time, false, false);
            let actors = fleet.actors.phase().unwrap();
            let a = &actors[0];
            assert!(
                (a.shared.state.speed - expected).abs() < 0.001,
                "{time}: {}",
                a.shared.state.speed
            );
            assert_eq!(a.shared.state.acceleration_eased_factor, 1.);
            assert!(a.boosted(time));
        }
        // The second shrink is still visible but no longer limits speed.
        fleet.actors.phase().unwrap()[0].shared.state.speed = 9.;
        fleet.tick(180, false, false);
        let actors = fleet.actors.phase().unwrap();
        assert!(actors[0].shared.state.speed > 9.);
        assert_eq!(actors[0].item_basis(180, None).unwrap()[0], 0.5);
    });
}

#[test]
fn ex_snowmen_stack_by_cast_and_recover_independently_of_contact_drag() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        fleet.actors.phase().unwrap()[0].source.ex = true;
        let hit = |item, id, at, until| ScenarioRequest::item(0, item, at, until, false, id);
        let contact = |until| ScenarioRequest::contact_drag(0, until);
        fleet.send(contact(100));
        {
            let mut actors = fleet.actors.phase().unwrap();
            let a = &mut actors[0];
            assert_eq!(a.shared.state.acceleration_eased_factor, 0.5);
            a.source.accel = 80.;
            a.update_speed_effects(0.125, 100);
            assert_eq!(a.shared.state.acceleration_eased_factor, 0.625);
        }
        for cmd in [
            contact(200),
            hit(112, 5, 100, 300),
            hit(112, 5, 100, 300),
            hit(112, 6, 100, 400),
        ] {
            fleet.send(cmd);
        }
        let mut actors = fleet.actors.phase().unwrap();
        let a = &mut actors[0];
        assert_eq!(a.shared.state.acceleration_eased_factor, 0.125);
        a.update_speed_effects(1., 199);
        assert_eq!(a.shared.state.acceleration_eased_factor, 0.125);
        a.update_speed_effects(1., 200);
        assert_eq!(a.shared.state.acceleration_eased_factor, 0.25);
        a.update_speed_effects(1., 300);
        assert_eq!(a.shared.state.acceleration_eased_factor, 0.5);
        a.source.accel = 40.;
        a.update_speed_effects(0.25, 400);
        assert_eq!(a.shared.state.acceleration_eased_factor, 0.625);
        a.update_speed_effects(1., 1400);
        assert_eq!(a.shared.state.acceleration_eased_factor, 1.);
    });
}

#[test]
fn item_hits_use_route_gravity_and_independent_shrink_and_stun_timers() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        let anchor = [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 4., 5., 2., 1.,
        ];
        fleet.send(ScenarioRequest::affect(
            0,
            Effect {
                at: 100,
                until: 1100,
                scene: 9,
                node: 4,
                banana: false,
                anchor,
                fall: true,
            },
        ));
        {
            let mut actors = fleet.actors.phase().unwrap();
            let actor = &mut actors[0];
            actor
                .update_affect(1096, |_, _, _| {
                    let mut sample = anchor;
                    sample[12..15].copy_from_slice(&[0., 0., 3.]);
                    Ok(sample)
                })
                .unwrap();
            actor
                .update_affect(1112, |_, _, _| panic!("expired motion sampled"))
                .unwrap();
            assert_eq!(actor.shared.state.position.values(), [4., 5., 5.]);
            assert!(actor.affect_basis.is_none());
        }
        for (id, until) in [(3, 4200), (112, 2500)] {
            fleet.send(ScenarioRequest::item(0, id, 1200, until, false, 1));
        }
        for (id, until) in [(111, 1800), (137, 2000)] {
            fleet.send(ScenarioRequest::stop(0, id, 1200, until));
            assert_eq!(fleet.actors.phase().unwrap()[0].stun_until, until);
        }
        let observation = fleet.tick(1300, false, false);
        assert!(!observation[0].item_active);
        let actors = fleet.actors.phase().unwrap();
        let actor = &actors[0];
        assert_eq!(actor.shared.state.speed, 0.);
        assert_eq!(actor.item_basis(2499, None).unwrap()[0], 0.5);
        assert!(actor.item_basis(2500, None).is_none());
        assert!(actor
            .speed_effects
            .iter()
            .any(|(source, end)| source.item() == Some(3) && *end == 4200));
    });
}

#[test]
fn affect_is_inactive_before_first_animation_sample() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        fleet.send(ScenarioRequest::affect(
            0,
            Effect {
                at: 0,
                until: 1000,
                scene: 1,
                node: 0,
                banana: false,
                fall: false,
                anchor: [
                    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
                ],
            },
        ));
        let observation = fleet.observe().unwrap();
        assert!(!observation[0].item_active);
    });
}
#[test]
fn resident_affect_uses_ai_presentation_once_and_preserves_motion_history() {
    let mut app = World::new();
    let fleet = setup(&mut app);
    let mut access = SystemState::<ScenarioParams>::new(&mut app);
    let mut scaled = openkart_resources::affine_math::wide(openkart_resources::affine_math::ID);
    for diagonal in [0, 5, 10] {
        scaled[diagonal] = 2.;
    }
    // Store a different cached sample: the current resident sample must win.
    let (mut expected_view, state) = {
        let mut params = access.get_mut(&mut app);
        let mut rows = params.actors.phase(&fleet.actors).unwrap();
        let row = &mut **rows.get_mut(0).unwrap();
        row.affect_basis = Some(openkart_resources::affine_math::wide(
            openkart_resources::affine_math::ID,
        ));
        (shared::RenderView::default(), row.shared.state.clone())
    };
    let base = expected_view.input_with_affect(&state, 100, 0, None);
    let actual = access
        .get_mut(&mut app)
        .actor_input(&fleet, 1, 100, Some(scaled))
        .unwrap();
    // Identity actor basis, uniform scale: only the 3x3 model basis changes.
    for i in 0..64 {
        if [12, 13, 14, 16, 17, 18, 20, 21, 22].contains(&i) {
            assert_eq!(actual[i], base[i] * 2., "basis {i}");
        } else {
            assert_eq!(actual[i], base[i], "presentation {i}");
        }
    }
    {
        let mut params = access.get_mut(&mut app);
        let mut rows = params.actors.phase(&fleet.actors).unwrap();
        rows.get_mut(0).unwrap().shared.state.position.x += 1.;
    }
    let mut next = state.clone();
    next.position.x += 1.;
    let expected = expected_view.input_with_affect(
        &next,
        200,
        0,
        Some(openkart_resources::affine_math::wide(
            openkart_resources::affine_math::ID,
        )),
    );
    let actual = access
        .get_mut(&mut app)
        .actor_input(&fleet, 1, 200, None)
        .unwrap();
    assert_eq!(actual.map(f64::to_bits), expected.map(f64::to_bits));
    assert!(access
        .get_mut(&mut app)
        .actor_input(&fleet, 999, 200, Some(scaled))
        .is_none());
}
type Results = Vec<(Vec<ScenarioObservation>, ScenarioInfo, [u64; 64])>;
fn run_fixture(native: bool) -> Results {
    // Compare persistent scheduled queries with freshly acquired World access.
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    let mut access = SystemState::<(ScenarioParams, core::KernelParams)>::new(&mut app);
    let mut observations = Vec::new();
    fleet.record_hit(0, &["ai-0"]);
    for request in [
        ScenarioRequest::boost(0, 100, 3000),
        ScenarioRequest::stop(0, 113, 100, 300),
        ScenarioRequest::pull(0, [1., 0., 0.]),
    ] {
        let result = if native {
            let (mut params, mut kernel) = access.get_mut(&mut app);
            params.apply(&mut fleet, &mut kernel, request)
        } else {
            fleet.apply_in_world(&mut app, request)
        };
        assert!(matches!(result.unwrap(), ScenarioResponse::Empty));
    }
    for now in [100, 200, 200, 199, 400] {
        let request = ScenarioRequest::story_tick(now, true, false);
        let row = if native {
            let (mut params, mut kernel) = access.get_mut(&mut app);
            (
                params
                    .apply(&mut fleet, &mut kernel, request)
                    .unwrap()
                    .into_observations()
                    .unwrap(),
                params.info(&fleet, &mut kernel).unwrap(),
                params
                    .actor_input(&fleet, 1, now, None)
                    .unwrap()
                    .map(f64::to_bits),
            )
        } else {
            (
                fleet
                    .apply_in_world(&mut app, request)
                    .unwrap()
                    .into_observations()
                    .unwrap(),
                fleet.info_in_world(&mut app).unwrap(),
                SystemState::<ScenarioParams>::new(&mut app)
                    .get_mut(&mut app)
                    .actor_input(&fleet, 1, now, None)
                    .unwrap()
                    .map(f64::to_bits),
            )
        };
        observations.push(row);
    }
    observations
}
#[test]
fn scheduled_scenario_queries_match_cold_actor_route_and_input_bits() {
    let expected = std::thread::spawn(|| run_fixture(false));
    let actual = std::thread::spawn(|| run_fixture(true));
    let (actual, expected) = (actual.join().unwrap(), expected.join().unwrap());
    assert_eq!(actual.len(), expected.len());
    for (i, (a, b)) in actual.iter().zip(&expected).enumerate() {
        assert!(a.0 == b.0, "vehicle observations at frame {i}");
        assert!(a.1 == b.1, "course info at frame {i}");
        assert_eq!(a.2, b.2, "actor input at frame {i}");
    }
}

#[test]
fn restart_restores_vehicles_and_course_state_without_leaking_actors() {
    let mut world = World::new();
    let mut fleet = license_trap_fixture(&mut world, "trap1");
    let baseline = world.entities().len();
    let initial = fleet
        .apply_in_world(&mut world, ScenarioRequest::story_tick(0, false, false))
        .unwrap()
        .into_observations()
        .unwrap();
    let info = fleet.info_in_world(&mut world).unwrap();
    fleet.record_hit(7, &["ai-0"]);
    fleet.assign_traps([1, 2, 1, 2]).unwrap();
    fleet
        .apply_in_world(&mut world, ScenarioRequest::boost(0, 100, 3000))
        .unwrap();
    assert!(fleet.info_in_world(&mut world).unwrap() != info);
    fleet.reset_in_world(&mut world).unwrap();
    let restarted = fleet
        .apply_in_world(&mut world, ScenarioRequest::story_tick(0, false, false))
        .unwrap()
        .into_observations()
        .unwrap();
    assert!(restarted == initial);
    assert!(fleet.info_in_world(&mut world).unwrap() == info);
    assert_eq!(fleet.trap_actors, None);
    assert_eq!(world.entities().len(), baseline);
}

#[test]
fn cold_admission_matches_fixture_and_releases_only_the_owning_world() {
    let mut reference = World::new();
    let mut fixture = setup_route(&mut reference, false);
    let config = (*fixture.config).clone();
    let (initial, boosted) = core::in_world(&mut reference, || {
        fixture.reset().unwrap();
        fixture.initialize().unwrap();
        let initial = fixture.observe().unwrap();
        fixture.send(ScenarioRequest::boost(0, 200, 3000));
        (initial, fixture.observe().unwrap())
    });

    let prepare = |world: &mut World| {
        core::prepare_world(world);
        assert_eq!(
            core::batch_in_world(
                world,
                &[1, 46, 51],
                &[1., 4., 1., 1., 0., 1., 2., 0., 0., 0., 0.]
            )
            .unwrap(),
            [0.; 3],
        );
        for (domain, kind, values) in [
            (
                0,
                0,
                &[-100., 0., -100., 0., 0., 100., 100., 0., -100., 0., 1., 0.][..],
            ),
            (2, 1, &[0., 0., 1., 0.][..]),
            (3, 0, &[100., 0., 2., 0., 0., 0., 0., 0.][..]),
            (
                3,
                1,
                &[
                    0., 0., 0., 0., 0., 1., 0., 1., 0., 0., 0., 100., 0., 0., 1., 0., 1., 0.,
                ][..],
            ),
        ] {
            core::buffer_in_world(world, domain, kind, 0, 0, values.len(), Some(values)).unwrap();
        }
        core::buffer_in_world(world, 2, 0, 0, 40, 1, Some(&[1.])).unwrap();
        core::buffer_in_world(
            world,
            2,
            2,
            0,
            0,
            12,
            Some(&[0., 0., 0., 0., 0., 0., 0., 0., 0., 1., 0., 0.]),
        )
        .unwrap();
        core::with_kernel(world, |kernel| {
            core::Kernel::route(kernel, |track| track.initialize(0, [0., 1., 0.]))
        })
        .unwrap();
        assert_eq!(core::batch_in_world(world, &[43], &[]).unwrap(), [0.]);
    };
    let (mut app, mut second) = (World::new(), World::new());
    prepare(&mut app);
    prepare(&mut second);
    let first_baseline = app.entities().len();
    let second_baseline = second.entities().len();
    let mut fleet = ScenarioFleet::new(config.clone()).unwrap();
    let mut other = ScenarioFleet::new(config).unwrap();
    other.initialize_in_world(&mut second).unwrap();

    let observe = |fleet: &mut ScenarioFleet, world: &mut World| {
        fleet
            .apply_in_world(world, ScenarioRequest::observe())
            .unwrap()
            .into_observations()
            .unwrap()
    };
    assert!(observe(&mut fleet, &mut app).is_empty());
    assert_eq!(
        fleet
            .apply_in_world(&mut app, ScenarioRequest::force_zone(0, 100, 500))
            .err(),
        Some("Foreign force-zone actor")
    );
    assert_eq!(app.entities().len(), first_baseline);
    fleet.initialize_in_world(&mut app).unwrap();
    assert!(observe(&mut fleet, &mut app) == initial);
    fleet
        .apply_in_world(&mut app, ScenarioRequest::boost(0, 200, 3000))
        .unwrap();
    assert_eq!(
        fleet
            .apply_in_world(&mut app, ScenarioRequest::boost(1, 200, 3000))
            .err(),
        Some("Foreign scenario actor")
    );
    assert!(observe(&mut fleet, &mut app) == boosted);
    fleet.reset_in_world(&mut app).unwrap();
    assert_eq!(app.entities().len(), first_baseline);
    assert!(observe(&mut fleet, &mut app).is_empty());
    fleet.initialize_in_world(&mut app).unwrap();
    assert!(observe(&mut fleet, &mut app) == initial);
    assert_eq!(app.entities().len(), first_baseline + 1);
    assert_eq!(second.entities().len(), second_baseline + 1);
    assert_eq!(
        fleet.reset_in_world(&mut second),
        Err("Foreign AI actor World")
    );
    drop(fleet);
    core::flush_entity_retirements(&mut second);
    assert_eq!(app.entities().len(), first_baseline + 1);
    assert_eq!(second.entities().len(), second_baseline + 1);
    core::flush_entity_retirements(&mut app);
    assert_eq!(app.entities().len(), first_baseline);
    other.reset_in_world(&mut second).unwrap();
    assert_eq!(second.entities().len(), second_baseline);
}

#[test]
fn story_tick_pairs_only_moving_ex_cars_while_player_is_protected() {
    let mut app = World::new();
    let mut seed = license_trap_fixture(&mut app, "event:trap1");
    core::in_world(&mut app, || {
        let mut fleet = ex_path_fleet(&mut seed, V::new(0., -1., 0.));
        let mut config = (*fleet.config).clone();
        fleet.reset().unwrap();
        config.exam.clear();
        config.drivers[1].ex = true;
        let mut fleet = ScenarioFleet::new(config).unwrap();
        fleet.initialize().unwrap();
        for i in 0..3 {
            set_position(&fleet, i, V::new(i as f64 * 0.25, 0., 0.));
        }

        let launch = fleet.tick(100, true, false);
        assert!(launch.iter().all(|a| a.contact_at.is_none()));
        let moving = fleet.tick(200, true, false);
        assert_eq!(moving[0].contact_at, Some(0));
        assert_eq!(moving[1].contact_at, Some(0));
        assert!(moving[2].contact_at.is_none());
        assert_eq!(fleet.contacts, 0);
        let pushed = fleet.tick(216, true, false);
        assert_eq!(pushed[0].contact_at, Some(216));
        assert_eq!(pushed[1].contact_at, Some(216));
    });
}

#[test]
fn ex_recovery_relocates_then_resumes_driving_before_contact() {
    let mut app = World::new();
    let mut seed = setup(&mut app);
    core::in_world(&mut app, || {
        let mut fleet = ex_path_fleet(&mut seed, V::new(0., -1., 0.));

        fleet.tick(100, true, false);
        fleet.actors.phase().unwrap()[0].recovery = Some(Recovery::Pending);
        for elapsed in [0, 500, 501, 1000, 1001, 3000, 3001] {
            let now = 116 + elapsed;
            fleet.tick(now, true, false);
            let actors = fleet.actors.phase().unwrap();
            let a = &actors[0];
            assert_eq!(
                matches!(a.recovery, Some(Recovery::Waiting(_))),
                elapsed <= 500
            );
            assert_eq!(a.shared.state.speed > 0., elapsed > 1000, "{elapsed}");
            let allowed = core::with_ecs_world(|world| {
                core::with_kernel(world, |kernel| {
                    a.can_contact(now, 0, 2, &mut world_with(&fleet.config, kernel))
                })
            })
            .unwrap();
            assert_eq!(allowed, elapsed > 3000, "{elapsed}");
        }
    });
}

#[test]
fn story_tick_respects_start_stun_and_finish_before_contact() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    core::in_world(&mut app, || {
        incoming_player();
        fleet.actors.phase().unwrap()[0].source.start_tick = -100;

        fleet.tick(99, true, true);
        assert_eq!(fleet.contacts, 0);
        fleet.send(ScenarioRequest::stop(0, 111, 99, 120));
        fleet.tick(100, true, true);
        assert_eq!(fleet.contacts, 0);
        fleet.tick(120, true, true);
        assert_eq!(fleet.contacts, 1);
        let mut route = core::route::state(1).unwrap();
        route[1] = 3.;
        core::route::replace_state(1, route).unwrap();
        fleet.tick(136, true, true);
        assert_eq!(fleet.contacts, 1);
    });
}

#[test]
fn ex_observation_tracks_stun_and_boost_cancellation_without_another_drive() {
    let mut app = World::new();
    let mut seed = setup(&mut app);
    core::in_world(&mut app, || {
        let mut fleet = ex_path_fleet(&mut seed, V::new(0., -1., 0.));

        fleet.tick(100, true, false);
        fleet.send(ScenarioRequest::boost(0, 100, 3000));
        let moving = fleet.tick(350, true, false);
        assert!(moving[0].speed > 0.);
        assert_eq!(moving[0].state.extended.as_ref().unwrap().status, 3);
        fleet.send(ScenarioRequest::stop(0, 111, 350, 500));
        let cancelled = fleet.observe().unwrap();
        assert!(!cancelled[0].boosting());
        assert_eq!(cancelled[0].state.extended.as_ref().unwrap().status, 0);
        let stopped = fleet.tick(366, true, false);
        let row = &stopped[0];
        let state = row.state.extended.as_ref().unwrap();
        assert_eq!(row.speed, 0.);
        assert_eq!(state.speed, row.speed);
        assert_eq!(state.velocity, row.velocity);
        assert_eq!(state.position, row.position);
        assert_eq!(moving[0].state.extended.as_ref().unwrap().status, 3);
    });
}

#[test]
fn actor_input_exposes_boost_through_the_inclusive_deadline() {
    let mut app = World::new();
    let mut fleet = setup(&mut app);
    let mut access = SystemState::<(ScenarioParams, core::KernelParams)>::new(&mut app);
    fleet
        .apply_in_world(&mut app, ScenarioRequest::boost(0, 1000, 3000))
        .unwrap();
    let (mut params, _) = access.get_mut(&mut app);
    for (time, expected) in [(4000, 3.), (4001, 0.)] {
        let input = params.actor_input(&fleet, 1, time, None).unwrap();
        assert_eq!((input[3], input[43]), (expected, expected));
    }
}

#[test]
fn typed_fleet_checks_route_bounds_and_finite_vectors_before_starting() {
    let mut config = test_fixtures::route_config();
    config.drivers[0].ex = true;
    assert!(ScenarioFleet::new(config.clone()).is_err());
    let route = |n| Path {
        points: vec![
            shared::Point {
                position: V::default(),
                direction: V::default(),
            };
            n
        ],
        lap_markers: vec![0, n - 1],
    };
    for n in [18, 19, 65536, 65537] {
        config.paths = [route(n)].into();
        assert_eq!(
            ScenarioFleet::new(config.clone()).is_ok(),
            matches!(n, 19 | 65536)
        );
    }
    for count in [32, 33] {
        config.paths = vec![route(19); count].into();
        assert_eq!(ScenarioFleet::new(config.clone()).is_ok(), count == 32);
    }
    config.paths = [route(19)].into();
    std::sync::Arc::make_mut(&mut config.paths)[0].points[0]
        .position
        .x = f64::NAN;
    assert!(ScenarioFleet::new(config.clone()).is_err());
    config.paths = [route(19)].into();
    std::sync::Arc::make_mut(&mut config.paths)[0].points[18]
        .direction
        .z = f64::INFINITY;
    assert!(ScenarioFleet::new(config.clone()).is_err());
    config.paths = [route(19)].into();
    config.start.forward.y = f64::NAN;
    assert!(ScenarioFleet::new(config).is_err());
}

#[test]
fn stage_path_selection_survives_fleet_restart() {
    let mut app = World::new();
    let mut seed = setup(&mut app);
    core::in_world(&mut app, || {
        let mut fleet = ex_path_fleet(&mut seed, V::new(0., -1., 0.));
        let mut config = (*fleet.config).clone();
        fleet.reset().unwrap();
        config.paths = vec![config.paths[0].clone(); 2].into();
        config.drivers[0].path_override = Some(2);
        assert!(ScenarioFleet::new(config.clone()).is_err());
        config.drivers[0].path_override = Some(1);
        let mut fleet = ScenarioFleet::new(config).unwrap();
        for _ in 0..2 {
            fleet.initialize().unwrap();
            assert_eq!(fleet.actors.phase().unwrap()[0].shared.path, 1);
            fleet.reset().unwrap();
        }
    });
}
