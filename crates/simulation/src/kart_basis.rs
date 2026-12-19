//! Ordered quaternion/basis operations from physics/{orientation,angular-motion}.
use super::{f, kart::layout::kart_word, v, V};
pub type Basis = [V; 3];
pub type Quaternion = [f64; 4]; // w,x,y,z
pub fn body_basis(a: &[f64]) -> Basis {
    let [rx, ry, rz] = v(a, kart_word::RIGHT);
    let [fx, fy, fz] = v(a, kart_word::FORWARD);
    let [ux, uy, uz] = v(a, kart_word::UP);
    [[rx, f(-fx), ux], [f(-rz), fz, f(-uz)], [ry, f(-fy), uy]]
}
pub fn put_body(a: &mut [f64], b: Basis) {
    a[kart_word::RIGHT..kart_word::FORWARD].copy_from_slice(&[b[0][0], b[2][0], f(-b[1][0])]);
    a[kart_word::FORWARD..kart_word::UP].copy_from_slice(&[f(-b[0][1]), f(-b[2][1]), b[1][1]]);
    a[kart_word::UP..kart_word::UP + 3].copy_from_slice(&[b[0][2], b[2][2], f(-b[1][2])]);
}
pub fn quaternion(b: Basis) -> Quaternion {
    let trace = f(f(b[0][0] + b[1][1]) + b[2][2]);
    if trace > 0.0 {
        let root = f(f(trace + 1.0).sqrt());
        let factor = f(0.5 / root);
        return [
            f(root * 0.5),
            f(f(b[2][1] - b[1][2]) * factor),
            f(f(b[0][2] - b[2][0]) * factor),
            f(f(b[1][0] - b[0][1]) * factor),
        ];
    }
    let diagonal = [b[0][0], b[1][1], b[2][2]];
    let mut index = 0;
    if diagonal[1] > diagonal[index] {
        index = 1;
    }
    if diagonal[2] > diagonal[index] {
        index = 2;
    }
    let next = (index + 1) % 3;
    let last = (next + 1) % 3;
    let root = f(f(f(f(diagonal[index] - diagonal[next]) - diagonal[last]) + 1.0).sqrt());
    let factor = f(0.5 / root);
    let mut result = [0.0; 4];
    result[index + 1] = f(root * 0.5);
    result[next + 1] = f(f(b[next][index] + b[index][next]) * factor);
    result[last + 1] = f(f(b[last][index] + b[index][last]) * factor);
    result[0] = f(f(b[last][next] - b[next][last]) * factor);
    result
}
pub fn basis(q: Quaternion) -> Basis {
    let [w, x, y, z] = q;
    let xx = f(x * x);
    let yy = f(y * y);
    let zz = f(z * z);
    let xy = f(x * y);
    let xz = f(x * z);
    let yz = f(y * z);
    let wx = f(w * x);
    let wy = f(w * y);
    let wz = f(w * z);
    [
        [
            f(1.0 - f(2.0 * f(yy + zz))),
            f(2.0 * f(xy - wz)),
            f(2.0 * f(xz + wy)),
        ],
        [
            f(2.0 * f(xy + wz)),
            f(1.0 - f(2.0 * f(xx + zz))),
            f(2.0 * f(yz - wx)),
        ],
        [
            f(2.0 * f(xz - wy)),
            f(2.0 * f(yz + wx)),
            f(1.0 - f(2.0 * f(xx + yy))),
        ],
    ]
}
pub fn integrate(q: Quaternion, velocity: V, dt: f64) -> Quaternion {
    let [qw, qx, qy, qz] = q;
    let [vx, vy, vz] = velocity;
    let w = f(f(f(0.0 - f(qx * vx)) - f(qy * vy)) - f(qz * vz));
    let x = f(f(f(qw * vx) + f(qy * vz)) - f(qz * vy));
    let y = f(f(f(qw * vy) + f(qz * vx)) - f(qx * vz));
    let z = f(f(f(qw * vz) + f(qx * vy)) - f(qy * vx));
    let half = f(dt * 0.5);
    let n = [
        f(qw + f(w * half)),
        f(qx + f(x * half)),
        f(qy + f(y * half)),
        f(qz + f(z * half)),
    ];
    let length =
        f(f(f(f(f(n[0] * n[0]) + f(n[1] * n[1])) + f(n[2] * n[2])) + f(n[3] * n[3])).sqrt());
    [
        f(n[0] / length),
        f(n[1] / length),
        f(n[2] / length),
        f(n[3] / length),
    ]
}
pub fn multiply(a: Basis, b: Basis) -> Basis {
    let mut result = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            result[i][j] = f(f(f(a[i][0] * b[0][j]) + f(a[i][1] * b[1][j])) + f(a[i][2] * b[2][j]));
        }
    }
    result
}
pub fn transpose(a: Basis) -> Basis {
    [
        [a[0][0], a[1][0], a[2][0]],
        [a[0][1], a[1][1], a[2][1]],
        [a[0][2], a[1][2], a[2][2]],
    ]
}
fn quaternion_dot(a: Quaternion, b: Quaternion) -> f64 {
    f(f(f(f(a[1] * b[1]) + f(a[0] * b[0])) + f(a[2] * b[2])) + f(a[3] * b[3]))
}
fn scaled(q: Quaternion, s: f64) -> Quaternion {
    [f(q[0] * s), f(q[1] * s), f(q[2] * s), f(q[3] * s)]
}
pub fn relax(current: Basis, t: f64) -> Basis {
    let mut a = quaternion(current);
    let identity = [1.0, 0.0, 0.0, 0.0];
    if quaternion_dot(identity, a) < 0.0 {
        a = scaled(a, -1.0);
    }
    let constant = |bits: u32| f32::from_bits(bits) as f64;
    let dot = quaternion_dot(identity, a);
    let distance = f(1.0 - f(dot * constant(0x3f52a2d1)));
    let curve = f(f(distance * distance) * constant(0x3f15e2d1));
    let polynomial = |x: f64| f(f(f(f(f(f(x + x) - 3.0) * f(curve * x)) + 1.0) + curve) * x);
    let weight = if t > 0.5 {
        f(1.0 - polynomial(f(1.0 - t)))
    } else {
        f(polynomial(t))
    };
    let mut result = [0.0; 4];
    for i in 0..4 {
        result[i] = f(f(f(identity[i] - a[i]) * weight) + a[i]);
    }
    let length = f(f(
        f(f(result[0] * result[0]) + f(result[1] * result[1])) + f(result[2] * result[2])
    ) + f(result[3] * result[3]));
    let correction = |value: f64| {
        f(
            f(f(f(f(value * value) * length) - constant(0x3f758559)) * constant(0xbf0852f1))
                + constant(0x3f82be63),
        )
    };
    let mut scale =
        f(f(f(length - constant(0x3f758559)) * constant(0xbf0852f1)) + constant(0x3f82be63));
    if length <= constant(0x3f6a4b55) {
        scale = f(scale * correction(scale));
        if length <= constant(0x3f26f151) {
            scale = f(scale * correction(scale));
        }
    }
    basis(scaled(result, scale))
}
