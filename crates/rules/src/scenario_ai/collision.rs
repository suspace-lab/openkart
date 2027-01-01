//! Scenario racer body overlap and pair response.
use super::*;

// Preserve the historical f32 cap used by P3563 multiplayer collisions.
const P3563_SPIN_LIMIT: f32 = f32::from_bits(0x3fc9_0fd8);

pub struct PairBody {
    pub position: V,
    pub matrix: [f64; 9],
    pub velocity: V,
    pub angular: V,
    pub mass: f64,
    pub half: [f64; 3],
}
fn overlap_with_bounds(a: &PairBody, b: &PairBody, b_half: [f64; 3]) -> bool {
    shared::boxes_overlap(
        a.position.add(axis(&a.matrix, 2)),
        &[axis(&a.matrix, 0), axis(&a.matrix, 1), axis(&a.matrix, 2)],
        a.half,
        b.position.add(axis(&b.matrix, 2)),
        &[axis(&b.matrix, 0), axis(&b.matrix, 1), axis(&b.matrix, 2)],
        b_half,
    )
}
fn transform(m: &[f64; 9], v: V) -> V {
    V::new(
        V::read(m).dot(v),
        V::read(&m[3..]).dot(v),
        V::read(&m[6..]).dot(v),
    )
}
fn inertia(b: &PairBody, v: V) -> V {
    let inv = f(12. / f(b.mass));
    // Both transforms use the same orientation, including for rotated contacts.
    let diagonal = [inv, 0., 0., 0., inv, 0., 0., 0., inv];
    let mut scaled = [0.; 9];
    for r in 0..3 {
        for c in 0..3 {
            scaled[r * 3 + c] = V::read(&b.matrix[r * 3..]).dot(axis(&diagonal, c));
        }
    }
    let mut matrix = [0.; 9];
    for r in 0..3 {
        for c in 0..3 {
            matrix[r * 3 + c] = V::read(&scaled[r * 3..]).dot(axis(&b.matrix, c));
        }
    }
    transform(&matrix, v)
}
#[derive(Clone, Copy)]
enum Policy {
    Route,
    Ex,
    Multiplayer,
}

/// P3563 tests the current OBB once. Contact arms use the
/// unscaled radii, even when the boxes have grown. Only closing pairs hit.
pub fn p3563_pair_response(
    a: &PairBody,
    b: &PairBody,
    a_half: [f64; 2],
    b_half: [f64; 2],
) -> Option<(V, V, f64)> {
    solve(a, b, a_half, b_half, Policy::Multiplayer)
}

pub(super) fn story_response(player: &PairBody, npc: &PairBody, ex: bool) -> Option<(V, V, f64)> {
    let radii = |body: &PairBody| [body.half[0], body.half[1]];
    solve(
        player,
        npc,
        radii(player),
        radii(npc),
        if ex { Policy::Ex } else { Policy::Route },
    )
}

pub fn overlap(a: &PairBody, b: &PairBody) -> bool {
    overlap_with_bounds(a, b, b.half)
}

fn solve(
    a: &PairBody,
    b: &PairBody,
    a_half: [f64; 2],
    b_half: [f64; 2],
    policy: Policy,
) -> Option<(V, V, f64)> {
    let mut bounds = b.half;
    if matches!(policy, Policy::Ex) {
        for half in &mut bounds[..2] {
            *half = f(f(*half) * f(1.1));
        }
    }
    if !overlap_with_bounds(a, b, bounds) {
        return None;
    }
    let (aa, ba, normal, relative) = pair_contact(a, b, a_half, b_half);
    let closing = relative.dot(normal);
    if !matches!(policy, Policy::Route) && closing <= 0. {
        return None;
    }
    let direction = if relative.dot(relative) >= 6.25 {
        relative.unit_copy()
    } else {
        normal
    };
    let rotational = f(direction.dot(inertia(a, aa.cross(direction)).cross(aa))
        + direction.dot(inertia(b, ba.cross(direction)).cross(ba)));
    let rotational = match policy {
        Policy::Multiplayer => rotational.abs(),
        Policy::Route | Policy::Ex => rotational,
    };
    let inverse = f(f(1. / f(a.mass)) + f(1. / f(b.mass)));
    let normal_impulse = -f(f(closing * f(1.4)) / inverse);
    let angular_impulse = -f(f(relative.dot(direction) * f(1.4)) / f(inverse + rotational));
    let spin = inertia(a, aa.cross(direction.scale(angular_impulse)));
    let angular = match policy {
        Policy::Route => spin.scale(f(0.02)),
        Policy::Ex => spin.scale(f(0.05)),
        Policy::Multiplayer => {
            // Limit the vector length before balance and FPS scaling.
            let angular = spin.scale(f(0.05));
            let limit = f64::from(P3563_SPIN_LIMIT);
            if angular.length() > limit {
                angular.unit_copy().scale(limit)
            } else {
                angular
            }
        }
    };
    let linear = normal.scale(normal_impulse);
    let linear = V::new(
        f(linear.x / f(a.mass)),
        f(linear.y / f(a.mass)),
        f(linear.z / f(a.mass)),
    );
    Some((linear, angular, f(normal_impulse / f(a.mass)).abs()))
}

fn pair_contact(a: &PairBody, b: &PairBody, a_half: [f64; 2], b_half: [f64; 2]) -> (V, V, V, V) {
    let radius = |p: [f64; 2]| f(f(f(p[0] * p[0]) + f(p[1] * p[1])).sqrt());
    let ar = radius(a_half);
    let br = radius(b_half);
    let sum = f(ar + br);
    let contact = b.position.scale(ar).add(a.position.scale(br));
    let contact = V::new(f(contact.x / sum), f(contact.y / sum), f(contact.z / sum));
    let aa = contact.sub(a.position);
    let ba = contact.sub(b.position);
    let normal = aa.sub(ba).unit_copy();
    let relative = a
        .velocity
        .add(transform(&a.matrix, a.angular).cross(aa))
        .sub(b.velocity.add(transform(&b.matrix, b.angular).cross(ba)));
    (aa, ba, normal, relative)
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: [f64; 9] = [1., 0., 0., 0., 1., 0., 0., 0., 1.];
    const QUARTER_TURN: [f64; 9] = [0., -1., 0., 1., 0., 0., 0., 0., 1.];
    const EXPECTED_SPIN_LIMIT: f64 = 1.570796012878418_f64;

    fn body(half: [f64; 2]) -> PairBody {
        PairBody {
            position: V::default(),
            matrix: IDENTITY,
            velocity: V::default(),
            angular: V::default(),
            mass: 100.,
            half: [half[0], half[1], 1.],
        }
    }

    #[test]
    fn dragon_saber_x_obb_has_no_margin_on_any_axis() {
        // Same P3563 model bounds as the pack-backed driving verification.
        let half = [0.7826187610626221, 1.2764452695846558];
        let a = body(half);
        let mut b = body(half);
        for (rotation, extents) in [(IDENTITY, a.half), (QUARTER_TURN, [half[1], half[0], 1.])] {
            b.matrix = rotation;
            for i in 0..3 {
                let n = axis(&a.matrix, i);
                let end = (a.half[i] + extents[i]) as f32;
                b.velocity = n.scale(-1.);
                for (distance, hit) in
                    [(end.next_down(), true), (end, true), (end.next_up(), false)]
                {
                    b.position = n.scale(distance.into());
                    assert_eq!(
                        p3563_pair_response(&a, &b, half, half).is_some(),
                        hit,
                        "axis {i} at {distance}"
                    );
                }
            }
        }
    }

    #[test]
    fn p3563_separating_and_tangential_pairs_skip_response() {
        let mut a = body([1.; 2]);
        let mut b = body([1.; 2]);
        b.position.x = 0.5;
        for velocity in [V::default(), V::new(-1., 0., 0.), V::new(0., 8., 0.)] {
            a.velocity = velocity;
            assert!(overlap(&a, &b));
            assert!(story_response(&a, &b, false).is_some());
            assert!(story_response(&a, &b, true).is_none());
            assert!(p3563_pair_response(&a, &b, [1.; 2], [1.; 2]).is_none());
        }
        a.velocity.x = -1.;
        assert_eq!(story_response(&a, &b, false).unwrap().0.x, f(0.7));
    }

    #[test]
    fn multiplayer_direction_switch_includes_exact_threshold() {
        let half = [1.; 2];
        let mut a = body(half);
        let mut b = body(half);
        b.position.x = 0.5;
        // 1.5² + 2² = 6.25 exactly. Crossing this boundary changes the
        // angular response, while the closing speed stays at 1.5.
        for side in [2_f32.next_down(), 2., 2_f32.next_up()] {
            a.velocity = V::new(1.5, side.into(), 0.);
            let (linear, spin, _) = p3563_pair_response(&a, &b, half, half).unwrap();
            assert_eq!(linear, V::new(f(-1.05), 0., 0.));
            assert_eq!(spin.z < 0., side >= 2.);
            if side < 2. {
                assert_eq!(spin, V::default());
            }
        }
    }

    #[test]
    fn ex_inflates_only_the_remote_horizontal_overlap_test() {
        let mut a = body([0.5; 2]);
        let mut b = body([1.; 2]);
        a.velocity = V::new(2., 2., 0.);
        b.position.x = f(1.58);
        assert!(!overlap(&a, &b));
        assert!(story_response(&a, &b, false).is_none());
        let response = story_response(&a, &b, true).unwrap();
        b.half[0] = f(1.1);
        assert_eq!(
            Some(response),
            p3563_pair_response(&a, &b, [0.5; 2], [1.; 2])
        );
        b.position.z = 2.05;
        assert!(story_response(&a, &b, true).is_none());
    }

    #[test]
    fn story_angular_response_uses_rotated_inertia_without_multiplayer_cap() {
        let mut a = body([1.; 2]);
        let mut b = body([1.; 2]);
        a.matrix = QUARTER_TURN;
        assert_eq!(inertia(&a, V::new(1., 0., 0.)).x, -f(0.12));
        a.velocity = V::new(1., 0., 100.);
        b.position.x = 1.;
        b.matrix = QUARTER_TURN;
        let normal = story_response(&a, &b, false).unwrap().1;
        let ex = story_response(&a, &b, true).unwrap().1;
        let multi = p3563_pair_response(&a, &b, [1.; 2], [1.; 2]).unwrap().1;
        assert!(ex.length() > EXPECTED_SPIN_LIMIT);
        assert!((ex.y / normal.y - 2.5).abs() < 1e-5);
        assert!(multi.length() <= EXPECTED_SPIN_LIMIT);
        assert!(ex.y * multi.y < 0.);
    }

    #[test]
    fn p3563_native_impulses_before_balance() {
        // P3563 whiteKnightXUN against a synthetic peer, before network scaling.
        let half = [f(0.7504), f(0.9518)];
        let mut a = body(half);
        let mut b = body([1.; 2]);
        b.position.x = 0.5;
        for (mass, side, linear, spin) in [
            (100., 0., -0.7, 0.),
            (100., 16., -0.7, -0.8853311538696289),
            (100., 240., -0.7, -EXPECTED_SPIN_LIMIT),
            (150., 16., -0.84, -1.0765372514724731),
        ] {
            b.mass = mass;
            a.velocity = V::new(1., side, 0.);
            for scale in [[1., 1.], [2., 3.]] {
                a.half = [f(half[0] * scale[0]), f(half[1] * scale[1]), 1.];
                let (dv, dw, strength) = p3563_pair_response(&a, &b, half, [1.; 2]).unwrap();
                assert_eq!(dv, V::new(f(linear), 0., 0.));
                assert_eq!(dw, V::new(0., 0., f(spin)));
                if side == 240. {
                    assert_eq!((dw.z as f32).to_bits(), 0xbfc9_0fd8);
                }
                assert_eq!(strength, -f(linear));
            }
        }
        // R * I^-1 * R changes the sign for a rotated body.
        a.velocity = V::new(1., 0., 16.);
        a.matrix = QUARTER_TURN;
        let dw = p3563_pair_response(&a, &b, half, [1.; 2]).unwrap().1;
        assert_eq!(dw, V::new(0., -EXPECTED_SPIN_LIMIT, 0.));
        assert_eq!((dw.y as f32).to_bits(), 0xbfc9_0fd8);
    }
}
