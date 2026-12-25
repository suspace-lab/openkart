use super::*;

const FORWARD: Point = [1., 0., 0.];
const DRIVER: Follower = Follower {
    position: [0.; 3],
    velocity: [0., 0., 100. / 3.6],
    locked: false,
    duration_ms: 2000,
    multiplier: 1.1,
};
fn trail() -> Trail {
    let mut trail = Trail::default();
    trail.sample([0.; 3], FORWARD, false);
    trail.sample([10., 0., 0.], FORWARD, false);
    trail
}

#[test]
fn samples_use_distance_not_time_and_keep_only_the_last_five() {
    let mut t = Trail::default();
    t.sample([0.; 3], FORWARD, false);
    t.sample([6., 0., 0.], FORWARD, false);
    assert!(!t.contains([0.; 3]));
    t.sample([6.001, 0., 0.], FORWARD, false);
    assert!(t.contains([0.; 3]));
    for x in [14., 21., 28.] {
        t.sample([x, 0., 0.], FORWARD, false);
    }
    assert!(t.contains([0.; 3]));
    t.sample([35., 0., 0.], FORWARD, false);
    assert!(!t.contains([0.; 3]));
    assert!(t.contains([7., 0., 0.]));
}

#[test]
fn three_dimensional_radius_is_open_but_current_car_range_is_closed() {
    let mut t = trail();
    assert!(t.contains([0., 0., 5.999]));
    assert!(!t.contains([0., 0., 6.]));
    t.sample([30., 40., 0.], FORWARD, false);
    assert!(t.contains([0.; 3]));
    t.sample([30., 40.01, 0.], FORWARD, false);
    assert!(!t.contains([0.; 3]));
}

#[test]
fn first_hit_uses_current_pose_for_latest_point_only() {
    let mut t = trail();
    t.sample([8., 0., 0.], [-1., 0., 0.], false);
    assert!(t.contains([8., 1., 0.])); // perpendicular
    assert!(t.contains([9., 0., 0.])); // ahead relative to live pose
    assert!(!t.contains([5., 0., 0.])); // also near an older point
    assert!(t.contains([0.; 3])); // older hit ignores heading
}

#[test]
fn speed_both_locks_and_duration_gate_charging_but_not_sampling() {
    let mut s = Slipstream::default();
    let mut t = Trail::default();
    t.sample([0.; 3], FORWARD, true);
    t.sample([10., 0., 0.], FORWARD, true);
    assert_eq!(s.advance(4000, DRIVER, [&t]), Output::default());
    t.sample([10., 0., 0.], FORWARD, false);
    for d in [
        Follower {
            velocity: [99.99 / 3.6, 0., 0.],
            ..DRIVER
        },
        Follower {
            locked: true,
            ..DRIVER
        },
        Follower {
            duration_ms: 0,
            ..DRIVER
        },
        Follower {
            velocity: [f32::NAN, 0., 0.],
            ..DRIVER
        },
    ] {
        assert_eq!(s.advance(4000, d, [&t]), Output::default());
    }
    let neutral = Follower {
        multiplier: 1.,
        ..DRIVER
    };
    assert!(s.advance(4000, neutral, [&t]).charging);
    assert_eq!(s.advance(6501, neutral, [&t]).scale, 1.);
    assert!(s.advance(6502, neutral, []).hud_active);
}

#[test]
fn initial_cooldown_charge_expiry_and_hud_have_distinct_edges() {
    let mut s = Slipstream::default();
    let t = trail();
    let mut step = |now| s.advance(now, DRIVER, [&t]);
    let idle = Output::default();
    let charge = Output {
        charging: true,
        ..idle
    };
    assert_eq!(step(2999), idle);
    assert_eq!(step(3000), charge);
    assert_eq!(step(5500), charge);
    assert_eq!(
        step(5501),
        Output {
            scale: 1.1,
            ..charge
        }
    );
    assert_eq!(
        step(7501),
        Output {
            scale: 1.1,
            hud_active: true,
            ..idle
        }
    );
    assert_eq!(
        step(7502),
        Output {
            hud_active: true,
            ..idle
        }
    );
    assert_eq!(step(7503), idle);
    assert_eq!(step(10501), idle);
    assert_eq!(step(10502), charge);
    assert_eq!(step(13002), charge);
    assert_eq!(step(13003).scale, 1.1);
}

#[test]
fn continuous_hits_can_switch_cars_but_missing_a_step_cancels_charge() {
    let a = trail();
    let mut b = Trail::default();
    let mut s = Slipstream::default();
    assert!(s.advance(4000, DRIVER, [&a, &b]).charging);
    assert_eq!(s.advance(6500, DRIVER, []), Output::default());
    assert_eq!(s.advance(6501, DRIVER, [&a]).scale, 1.);
    b.sample([0.; 3], FORWARD, false);
    b.sample([0., 8., 0.], FORWARD, false);
    assert_eq!(s.advance(9002, DRIVER, [&b]).scale, 1.1);
    assert_eq!(
        s.advance(
            9050,
            Follower {
                locked: true,
                velocity: [0.; 3],
                ..DRIVER
            },
            []
        )
        .scale,
        1.1
    );
}

#[test]
fn skipped_expiry_starts_cooldown_on_observation_and_discards_old_charge() {
    let mut s = Slipstream::default();
    let t = trail();
    let mut step = |now| s.advance(now, DRIVER, [&t]);
    step(4000);
    assert_eq!(step(6501).scale, 1.1);
    assert_eq!(
        step(9000),
        Output {
            hud_active: true,
            ..Output::default()
        }
    );
    assert!(!step(11999).charging);
    assert!(step(12000).charging);
    assert_eq!(step(14500).scale, 1.);
    assert_eq!(step(14501).scale, 1.1);
}

#[test]
fn one_shared_trail_can_serve_multiple_cars_with_independent_timers() {
    let mut a = Slipstream::default();
    let mut b = Slipstream::default();
    let t = trail();
    let mut locked = trail();
    locked.sample([10., 0., 0.], FORWARD, true);
    let short = Follower {
        duration_ms: 500,
        multiplier: 1.15,
        ..DRIVER
    };
    assert!(a.advance(4000, short, [&locked, &t]).charging);
    assert!(b.advance(4500, DRIVER, [&t, &locked]).charging);
    assert_eq!(a.advance(6501, short, [&t]).scale, 1.15);
    assert_eq!(b.advance(6501, DRIVER, [&t]).scale, 1.);
    assert_eq!(a.advance(7001, short, []).scale, 1.15);
    assert_eq!(b.advance(7001, DRIVER, [&t]).scale, 1.1);
    assert_eq!(a.advance(7002, short, []).scale, 1.);
    assert_eq!(b.advance(7002, DRIVER, []).scale, 1.1);
}
