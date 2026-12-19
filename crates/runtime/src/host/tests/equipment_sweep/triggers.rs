//! Fixed input to the same presentation handlers used by the desktop host.
use crate::{AudioDirector, AudioEvent, AudioFrame};
use openkart_race_hud::gauge::BoostGaugeController;
use openkart_resources::parameters::{
    FlyingPetMotion, RacePetClock, RacePetCommand, RacePetCountdown,
};
use openkart_simulation::boost_blur::BoostBlurTransition;

#[test]
fn equipment_trigger_handlers() -> Result<(), String> {
    let mut audio = AudioDirector::default();
    let countdown = AudioFrame {
        phase: 1,
        countdown_step: 3,
        time_ms: 2_996,
        ..Default::default()
    };
    assert_eq!(audio.frame(&countdown), [AudioEvent::CountdownBeep]);
    let race = AudioFrame {
        phase: 2,
        countdown_step: 4,
        time_ms: 4_000,
        ..countdown
    };
    assert_eq!(audio.frame(&race), [AudioEvent::CountdownGo]);
    let drift = AudioFrame {
        drifting: true,
        time_ms: 4_120,
        ..race
    };
    assert_eq!(audio.frame(&drift), [AudioEvent::DriftStart]);
    assert!(audio.frame(&drift).is_empty());
    let bounce = AudioFrame {
        collision: 0.75,
        time_ms: 4_240,
        ..drift
    };
    assert_eq!(
        audio.frame(&bounce),
        [AudioEvent::Collision {
            strength: 0.75,
            time_ms: 4_240
        }]
    );

    let mut boost = BoostBlurTransition::default();
    boost.advance(4_332, 3, 165., true);
    assert_eq!(boost.opacity(4_332), None);
    boost.advance(4_348, 3, 168., true);
    assert_eq!(boost.opacity(4_598), Some(0.5));

    let mut gauge = BoostGaugeController::default();
    assert!(!gauge.main_frame(4_600, 0.9)?.full_visible);
    gauge.request_main_full();
    assert!(gauge.main_frame(4_616, 1.)?.full_visible);
    assert!(gauge.main_frame(4_866, 1.)?.full_alpha > 0);
    assert!(!gauge.main_frame(5_616, 0.)?.full_visible);

    let mut pet = RacePetCountdown::default();
    let jump = RacePetClock {
        generation: 1,
        phase: 1,
        countdown_step: 3,
        countdown_start_ms: Some(2_000),
    };
    assert_eq!(
        pet.step(1, jump)?,
        [RacePetCommand::Jump {
            generation: 1,
            at: 3_000
        }]
    );
    assert!(pet.step(1, jump)?.is_empty());
    let go = RacePetClock {
        phase: 2,
        countdown_step: 4,
        ..jump
    };
    assert_eq!(pet.step(1, go)?, [RacePetCommand::Land { generation: 1 }]);

    let mut follower = FlyingPetMotion::default();
    let mut anchor = [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];
    let first = follower.step(anchor, 4_000, false)?;
    anchor[12] = 10.;
    let following = follower.step(anchor, 4_016, false)?;
    assert!(following.position[0] > first.position[0]);
    assert!(following.position[0] < first.position[0] + 10.);
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn equipment_start_boost_reaches_the_headless_kart() -> Result<(), String> {
    use crate::{action, InputEdge, Race, RaceOptions, Region};
    let path = std::path::PathBuf::from(
        std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("set OPENKART_TEST_P3563_DATA")?,
    );
    let mut race = Race::load_with_equipment(
        &path,
        "village_R01",
        "dragonSaberX",
        "bazzi",
        RaceOptions::new(3),
        Region::Auto,
        None,
    )?
    .into_headless_session()?;
    let mut forward = false;
    let mut start_boost = 0.0_f64;
    for tick in 1..=230 {
        let want_forward = tick > 210 || (tick >= 110 && tick % 2 == 0);
        let edge = (forward != want_forward).then_some(InputEdge {
            action: action::FORWARD,
            down: want_forward,
        });
        forward = want_forward;
        race.advance(tick as f64 * (1000. / 60.), edge.as_slice())?;
        let active = race
            .engine
            .simulation_read(race.session, 1, 0, 0, 225, 1)
            .map_err(|error| error.to_string())?[0];
        start_boost = start_boost.max(active);
    }
    assert!(
        start_boost > 0.5,
        "start-boost handler never set a live timer"
    );
    race.end();
    Ok(())
}
