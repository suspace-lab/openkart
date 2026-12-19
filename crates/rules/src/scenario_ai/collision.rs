//! Scenario racer body overlap and pair response.
use super::*;

pub struct PairBody {
    pub position: V,
    pub matrix: [f64; 9],
    pub velocity: V,
    pub angular: V,
    pub mass: f64,
    pub half: [f64; 3],
}
pub fn overlap(a: &PairBody, b: &PairBody) -> bool {
    shared::boxes_overlap(
        a.position.add(axis(&a.matrix, 2)),
        &[axis(&a.matrix, 0), axis(&a.matrix, 1), axis(&a.matrix, 2)],
        a.half,
        b.position.add(axis(&b.matrix, 2)),
        &[axis(&b.matrix, 0), axis(&b.matrix, 1), axis(&b.matrix, 2)],
        b.half,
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
    let transpose = [
        b.matrix[0],
        b.matrix[3],
        b.matrix[6],
        b.matrix[1],
        b.matrix[4],
        b.matrix[7],
        b.matrix[2],
        b.matrix[5],
        b.matrix[8],
    ];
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
            matrix[r * 3 + c] = V::read(&scaled[r * 3..]).dot(axis(&transpose, c));
        }
    }
    transform(&matrix, v)
}
// Pair impulse includes separating contacts and uncapped 0.02 angular
// adaptation. Keep scalar f32 operation order; SIMD or diagonal-inertia
// simplification risks rotated inertia rounding. Validate rotated unequal-mass
// pairs and isolated CPU tails before changing this code.
pub fn pair_response(a: &PairBody, b: &PairBody) -> (V, V, f64) {
    pair_response_with_radii(a, b, [a.half[0], a.half[1]], [b.half[0], b.half[1]])
}
pub fn pair_response_with_radii(
    a: &PairBody,
    b: &PairBody,
    a_half: [f64; 2],
    b_half: [f64; 2],
) -> (V, V, f64) {
    pair_response_with_normal(a, b, a_half, b_half, None)
}
pub fn pair_response_with_normal(
    a: &PairBody,
    b: &PairBody,
    a_half: [f64; 2],
    b_half: [f64; 2],
    normal: Option<V>,
) -> (V, V, f64) {
    let (aa, ba, center_normal, relative) = pair_contact(a, b, a_half, b_half);
    let normal = normal.unwrap_or(center_normal);
    let closing = relative.dot(normal);
    let direction = if relative.dot(relative) >= 6.25 {
        relative.unit_copy()
    } else {
        normal
    };
    let rotational = f(direction.dot(inertia(a, aa.cross(direction)).cross(aa))
        + direction.dot(inertia(b, ba.cross(direction)).cross(ba)))
    .abs();
    let inverse = f(f(1. / f(a.mass)) + f(1. / f(b.mass)));
    let normal_impulse = -f(f(closing * f(1.4)) / inverse);
    let angular_impulse = -f(f(relative.dot(direction) * f(1.4)) / f(inverse + rotational));
    let angular = inertia(a, aa.cross(direction.scale(angular_impulse))).scale(f(0.02));
    let linear = normal.scale(normal_impulse);
    let linear = V::new(
        f(linear.x / f(a.mass)),
        f(linear.y / f(a.mass)),
        f(linear.z / f(a.mass)),
    );
    (linear, angular, f(normal_impulse / f(a.mass)).abs())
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
pub fn pair_is_closing(
    a: &PairBody,
    b: &PairBody,
    a_half: [f64; 2],
    b_half: [f64; 2],
    normal: Option<V>,
) -> bool {
    let (_, _, center_normal, relative) = pair_contact(a, b, a_half, b_half);
    let normal = normal.unwrap_or(center_normal);
    relative.dot(normal) > 0.
}
