//! Minimal f32-rounded 4x4 affine matrix math shared between actor metadata and actors.

pub fn f(x: f64) -> f64 {
    x as f32 as f64
}

pub type M = [f64; 12];

pub const ID: M = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.];

/// Multiply two affine matrices with every staged product and sum rounded to
/// f32. The fixed evaluation order keeps transform composition stable across
/// platforms and render paths.
pub fn mul(a: M, b: M) -> M {
    let mut o = ID;
    for r in 0..3 {
        for c in 0..3 {
            o[r * 4 + c] =
                f(f(f(a[r * 4] * b[c]) + f(a[r * 4 + 1] * b[4 + c])) + f(a[r * 4 + 2] * b[8 + c]));
        }
        o[r * 4 + 3] = f(f(
            f(f(a[r * 4] * b[3]) + f(a[r * 4 + 1] * b[7])) + f(a[r * 4 + 2] * b[11])
        ) + a[r * 4 + 3]);
    }
    o
}

pub fn affine(v: [f64; 16]) -> M {
    std::array::from_fn(|i| f(v[(i % 4) * 4 + i / 4]))
}

pub fn wide(m: M) -> [f64; 16] {
    let mut o = [0.; 16];
    for r in 0..3 {
        for c in 0..4 {
            o[c * 4 + r] = m[r * 4 + c];
        }
    }
    o[15] = 1.;
    o
}

/// Build an authored local transform, rounding each basis/scale product to f32.
pub fn authored_local(basis: [[f64; 3]; 3], translation: [f64; 3], scale: [f64; 3]) -> [f64; 16] {
    let mut matrix = [0.; 12];
    for r in 0..3 {
        for c in 0..3 {
            matrix[r * 4 + c] = f(basis[r][c] * scale[c]);
        }
        matrix[r * 4 + 3] = translation[r];
    }
    wide(matrix)
}
/// Dot product of two quaternions, accumulating each staged product and sum in
/// f32 order so signed-zero handling and composition remain deterministic.

pub fn quaternion_dot(a: [f64; 4], b: [f64; 4]) -> f64 {
    f(f(f(f(a[3] * b[3]) + f(a[0] * b[0])) + f(a[1] * b[1])) + f(a[2] * b[2]))
}
pub fn interpolate_quaternion(a: [f64; 4], b: [f64; 4], t: f64) -> [f64; 4] {
    let d = f(quaternion_dot(a, b));
    let mut c = f(1. - f(d * f(0.82279688)));
    c = f(f(c * c) * f(0.58549219));
    let reverse = t > 0.5;
    let p = if reverse { f(1. - t) } else { t };
    let w = f(f(f(f(f(p + p) - 3.) * f(c * p)) + 1.) + c);
    let weight = if reverse { f(1. - f(w * p)) } else { f(w * p) };
    let mut o = std::array::from_fn(|i| f(f(f(b[i] - a[i]) * weight) + a[i]));
    let len = quaternion_dot(o, o);
    let mut correction = f(f(f(len - f(0.95906597)) * f(-0.53251559)) + f(1.0214351));
    let refine =
        |c: f64| f(c * f(f(f(f(f(c * c) * len) - f(0.95906597)) * f(-0.53251559)) + f(1.0214351)));
    if len <= f(0.91521198) {
        correction = refine(correction);
        if len <= f(0.6521197) {
            correction = refine(correction);
        }
    }
    for v in &mut o {
        *v = f(*v * correction);
    }
    o
}
