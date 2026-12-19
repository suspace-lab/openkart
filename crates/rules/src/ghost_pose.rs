// Preserve quaternion branch ordering and identity parent products when
// converting a ghost rotation basis to a matrix. Alternative basis/glam
// constructions change ghost attachment matrices; validate all trace branches,
// signed zero, non-unit samples, rolling and pixel/CPU/GPU behavior first.

/// Convert a rotation basis to a quaternion, compose a transform matrix, and
/// apply the identity scene/model-mount parents used by ordinary ghost actors.
pub fn plain_ghost_matrix(position: [f64; 3], basis: [[f64; 3]; 3]) -> [f64; 16] {
    let n = basis[0][0];
    let r = basis[2][0];
    let s = -basis[1][0];
    let a = basis[0][2];
    let o = basis[2][2];
    let c = -basis[1][2];
    let l = -basis[0][1];
    let f = -basis[2][1];
    let h = basis[1][1];
    let trace = (n + o) + h;
    let (x, y, z, w) = if trace > 0. {
        let g = 0.5 / (trace + 1.).sqrt();
        ((f - c) * g, (s - l) * g, (a - r) * g, 0.25 / g)
    } else if n > o && n > h {
        let g = 2. * (((1. + n) - o) - h).sqrt();
        (0.25 * g, (r + a) / g, (s + l) / g, (f - c) / g)
    } else if o > h {
        let g = 2. * (((1. + o) - n) - h).sqrt();
        ((r + a) / g, 0.25 * g, (c + f) / g, (s - l) / g)
    } else {
        let g = 2. * (((1. + h) - n) - o).sqrt();
        ((s + l) / g, (c + f) / g, 0.25 * g, (a - r) / g)
    };
    let x2 = x + x;
    let y2 = y + y;
    let z2 = z + z;
    let xx = x * x2;
    let xy = x * y2;
    let xz = x * z2;
    let yy = y * y2;
    let yz = y * z2;
    let zz = z * z2;
    let wx = w * x2;
    let wy = w * y2;
    let wz = w * z2;
    let matrix = [
        1. - (yy + zz),
        xy + wz,
        xz - wy,
        0.,
        xy - wz,
        1. - (xx + zz),
        yz + wx,
        0.,
        xz + wy,
        yz - wx,
        1. - (xx + yy),
        0.,
        position[0],
        position[2],
        openkart_resources::affine_math::f(-position[1]),
        1.,
    ];
    let identity = [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];
    openkart_simulation::app_runtime::matrix_multiply(
        openkart_simulation::app_runtime::matrix_multiply(identity, matrix),
        identity,
    )
}
