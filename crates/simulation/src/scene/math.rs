//! Column-major f64 matrices; preserve the renderer's expression order.
use crate::{f, V};
pub type M = [f64; 16];
pub const IDENTITY: M = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];
#[inline]
pub fn multiply(a: M, b: M) -> M {
    // Multiply and accumulate in column-major order with this exact grouping.
    // Reassociation or fused multiply-add changes matrices, inverses, obstacle
    // trajectories and rendered pixels.
    let mut out = [0.; 16];
    let dst_columns = out.as_chunks_mut::<4>().0;
    let columns = b.as_chunks::<4>().0;
    for (dst, column) in dst_columns.iter_mut().zip(columns.iter()) {
        for row in 0..4 {
            dst[row] = a[row] * column[0]
                + a[row + 4] * column[1]
                + a[row + 8] * column[2]
                + a[row + 12] * column[3];
        }
    }
    // Vectorized lanes can select a different NaN payload for two NaN
    // operands. Retain the original scalar expression for those products.
    if out.iter().fold(false, |bad, word| bad | word.is_nan()) {
        return scalar_product(a, b);
    }
    out
}

// Ordinary nodes need two different parents but share the same local matrix.
// Compute four rows at a time without contracting the ordered products to FMAs.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx")]
#[inline]
pub(super) fn transform_pair(client: &M, graphics: &M, local: &M) -> (M, M) {
    use std::arch::x86_64::*;
    let load = |m: &M| {
        std::array::from_fn::<_, 4, _>(|i| {
            // SAFETY: column i is four contiguous f64s in a 16-word array.
            unsafe { _mm256_loadu_pd(m.as_ptr().add(i * 4)) }
        })
    };
    let a = load(client);
    let b = load(graphics);
    let mut left = [0.; 16];
    let mut right = [0.; 16];
    let mut nan = _mm256_setzero_pd();
    for ((col, dst_a), dst_b) in local
        .as_chunks::<4>()
        .0
        .iter()
        .zip(left.as_chunks_mut::<4>().0)
        .zip(right.as_chunks_mut::<4>().0)
    {
        let [x, y, z, w] = col.map(|v| _mm256_set1_pd(v));
        let product = |m: [__m256d; 4]| {
            let xy = _mm256_add_pd(_mm256_mul_pd(m[0], x), _mm256_mul_pd(m[1], y));
            let xyz = _mm256_add_pd(xy, _mm256_mul_pd(m[2], z));
            _mm256_add_pd(xyz, _mm256_mul_pd(m[3], w))
        };
        let l = product(a);
        let r = product(b);
        nan = _mm256_or_pd(nan, _mm256_cmp_pd::<_CMP_UNORD_Q>(l, r));
        // SAFETY: both destinations are disjoint, complete four-word columns.
        unsafe {
            _mm256_storeu_pd(dst_a.as_mut_ptr(), l);
            _mm256_storeu_pd(dst_b.as_mut_ptr(), r);
        }
    }
    if _mm256_movemask_pd(nan) != 0 {
        return (multiply(*client, *local), multiply(*graphics, *local));
    }
    (left, right)
}

#[cold]
fn scalar_product(a: M, b: M) -> M {
    std::array::from_fn(|i| {
        let row = i % 4;
        let col = i / 4 * 4;
        a[row] * b[col]
            + a[row + 4] * b[col + 1]
            + a[row + 8] * b[col + 2]
            + a[row + 12] * b[col + 3]
    })
}
fn determinant(e: &[f64], n: usize) -> f64 {
    if n == 1 {
        return e[0];
    }
    let mut value = 0.;
    for column in 0..n {
        let mut minor = [0.; 9];
        let mut next = 0;
        for c in 0..n {
            if c == column {
                continue;
            }
            for row in 1..n {
                minor[next] = e[c * n + row];
                next += 1;
            }
        }
        value += (if column % 2 == 1 { -1. } else { 1. })
            * e[column * n]
            * determinant(&minor[..next], n - 1);
    }
    value
}
pub fn inverse(e: M) -> M {
    // Invert with ordered recursive cofactors, starting each determinant at
    // +0, then divide each signed cofactor by the determinant. This preserves
    // signed zeros, ULP behavior in billboard locals, and singular/NaN results;
    // unrolled or SIMD replacements need exact-bit equivalence.
    let det = determinant(&e, 4);
    if det == 0. {
        return [0.; 16];
    }
    let mut out = [0.; 16];
    for column in 0..4 {
        for row in 0..4 {
            let mut minor = [0.; 9];
            let mut next = 0;
            for c in 0..4 {
                if c == row {
                    continue;
                }
                for r in 0..4 {
                    if r != column {
                        minor[next] = e[c * 4 + r];
                        next += 1;
                    }
                }
            }
            out[column * 4 + row] =
                (if (column + row) % 2 == 1 { -1. } else { 1. }) * determinant(&minor, 3) / det;
        }
    }
    out
}

pub fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] + b[i])
}
pub fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}
pub fn scale(a: V, s: f64) -> V {
    a.map(|x| x * s)
}
pub fn normalize(a: V) -> V {
    let length = dot(a, a).sqrt();
    scale(a, 1. / if length == 0. { 1. } else { length })
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn restore(b: [V; 3], a: V) -> V {
    add(add(scale(b[0], a[0]), scale(b[1], a[1])), scale(b[2], a[2]))
}
fn basis_matrix(b: [V; 3], p: V) -> M {
    [
        b[0][0], b[0][1], b[0][2], 0., b[1][0], b[1][1], b[1][2], 0., b[2][0], b[2][1], b[2][2],
        0., p[0], p[1], p[2], 1.,
    ]
}
fn billboard_parts(matrix: M) -> ([V; 3], V, [V; 3]) {
    let b = [
        [matrix[0], matrix[1], matrix[2]],
        [matrix[4], matrix[5], matrix[6]],
        [matrix[8], matrix[9], matrix[10]],
    ];
    let p = [matrix[12], matrix[13], matrix[14]];
    let mut u = b;
    if u.iter().any(|a| dot(*a, *a).sqrt() != 1.) {
        u = b.map(|a| scale(a, 1. / dot(a, a).sqrt()));
    }
    (b, p, u)
}
pub fn billboard_request(matrix: M, mode: f64, camera: [V; 4]) -> Option<[f64; 3]> {
    let (_, p, u) = billboard_parts(matrix);
    if mode == 3.0 {
        let delta = sub(camera[3], p);
        let x = dot(delta, u[0]);
        let z = dot(delta, u[2]);
        let length = (x * x + z * z).sqrt();
        if length < 9.999999960041972e-13 {
            return None;
        }
        return Some([x / length, if z >= 0. { 1. } else { 0. }, 3.]);
    }
    if mode == 5.0 {
        let delta = sub(camera[3], p);
        if dot(delta, delta) < 0.009999999776482582 {
            return None;
        }
        let value = dot(camera[2], normalize(delta));
        if value < 0.9999989867210388 {
            return Some([value, 0., 5.]);
        }
    }
    None
}
pub fn billboard(matrix: M, mode: f64, camera: [V; 4], trig: [f64; 2]) -> M {
    let (b, p, u) = billboard_parts(matrix);
    if mode == 3.0 {
        let delta = sub(camera[3], p);
        let x = dot(delta, u[0]);
        let z = dot(delta, u[2]);
        let len = (x * x + z * z).sqrt();
        if len < 9.999999960041972e-13 {
            return matrix;
        }
        let [c, s] = trig;
        return basis_matrix(
            [
                add(scale(b[0], c), scale(b[2], -s)),
                b[1],
                add(scale(b[0], s), scale(b[2], c)),
            ],
            p,
        );
    }
    if mode == 5.0 {
        let delta = sub(camera[3], p);
        if dot(delta, delta) < 0.009999999776482582 {
            return matrix;
        }
        let delta = normalize(delta);
        let d = dot(camera[2], delta);
        let mut axes = [camera[0], camera[1], scale(delta, -1.)];
        if d < 0.9999989867210388 {
            let [x, y, z] = cross(delta, camera[2]);
            let [c, s] = trig;
            let t = 1. - c;
            let rot = [
                [x * x * t + c, z * s + x * y * t, x * z * t - y * s],
                [x * y * t - z * s, y * y * t + c, x * s + y * z * t],
                [y * s + x * z * t, y * z * t - x * s, z * z * t + c],
            ];
            for axis in &mut axes[..2] {
                let input = *axis;
                *axis = rot.map(|row| dot(input, row));
            }
        }
        return basis_matrix(axes.map(|a| restore(b, u.map(|v| dot(v, a)))), p);
    }
    if mode != 1.0 && mode != 4.0 {
        return basis_matrix(u, p);
    }
    let scratch = scale(camera[0], -1.);
    let mut r = [
        if mode == 4.0 { scratch } else { camera[2] },
        camera[1],
        if mode == 4.0 { camera[2] } else { scratch },
    ]
    .map(|a| u.map(|v| dot(v, a)));
    if mode == 1.0 {
        let (back, up, right) = (r[0], r[1], r[2]);
        let length = (up[2] * up[2] + right[2] * right[2]).sqrt();
        if length > 9.999999974752427e-7 {
            r[0] = scale(add(scale(up, up[2]), scale(right, right[2])), 1. / length);
            r[1] = scale(sub(scale(up, right[2]), scale(right, up[2])), 1. / length);
        } else {
            r[0] = right;
        }
        r[2] = scale(back, -1.);
    }
    basis_matrix(r.map(|a| restore(b, a)), p)
}
pub type Bounds = [f64; 7]; // 0 unset, 1 ordinary, 2 canonical, 3 invalid, 4 nonfinite.
pub type Plane = [f64; 4];
pub fn fdot(a: V, b: V) -> f64 {
    f(f(f(a[0] * b[0]) + f(a[1] * b[1])) + f(a[2] * b[2]))
}
pub fn component(p: V, x: f64, y: f64, z: f64, t: f64) -> f64 {
    f(f(f(f(f(p[0]) * f(x)) + f(f(p[1]) * f(y))) + f(f(p[2]) * f(z))) + f(t))
}
pub fn transform_bounds(bounds: [f64; 6], matrix: M) -> Bounds {
    let marker = (bounds[0] as f32).to_bits();
    if marker == 7136238 {
        return [2., 0., 0., 0., 0., 0., 0.];
    }
    if marker == 2123789977 {
        return [3., 0., 0., 0., 0., 0., 0.];
    }
    if bounds.iter().any(|x| !x.is_finite()) {
        return [4., 0., 0., 0., 0., 0., 0.];
    }
    #[cfg(target_arch = "x86_64")]
    if let Some(out) = packed_bounds(bounds, &matrix) {
        return out;
    }
    ordered_bounds(bounds, matrix)
}

// Evaluate the three axes in parallel without changing the corner order.
// MINPS/MAXPS select the second operand for ties and unordered inputs, so
// the accumulated extremum must stay on the right (including signed zero).
#[cfg(target_arch = "x86_64")]
#[inline]
fn packed_bounds(bounds: [f64; 6], matrix: &M) -> Option<Bounds> {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86-64. Each load and store covers exactly
    // two f64s or four f32s within a complete column or local array.
    unsafe {
        let col = |i: usize| {
            let p = matrix.as_ptr().add(4 * i);
            _mm_movelh_ps(
                _mm_cvtpd_ps(_mm_loadu_pd(p)),
                _mm_cvtpd_ps(_mm_loadu_pd(p.add(2))),
            )
        };
        let [x, y, z, t] = [col(0), col(1), col(2), col(3)];
        let [x0, y0, z0, x1, y1, z1] = bounds.map(|v| _mm_set1_ps(v as f32));
        let (a, b) = (_mm_mul_ps(x0, x), _mm_mul_ps(x1, x));
        let (c, d) = (_mm_mul_ps(y0, y), _mm_mul_ps(y1, y));
        let plane = [
            _mm_add_ps(a, c),
            _mm_add_ps(b, c),
            _mm_add_ps(a, d),
            _mm_add_ps(b, d),
        ];
        let mut lo = _mm_add_ps(_mm_add_ps(plane[0], _mm_mul_ps(z0, z)), t);
        let mut hi = lo;
        for depth in [_mm_mul_ps(z0, z), _mm_mul_ps(z1, z)] {
            for xy in plane {
                let v = _mm_add_ps(_mm_add_ps(xy, depth), t);
                lo = _mm_min_ps(v, lo);
                hi = _mm_max_ps(v, hi);
            }
        }
        if _mm_movemask_ps(_mm_cmpunord_ps(lo, hi)) & 7 != 0 {
            return None;
        }
        let mut l = [0f32; 4];
        let mut h = [0f32; 4];
        _mm_storeu_ps(l.as_mut_ptr(), lo);
        _mm_storeu_ps(h.as_mut_ptr(), hi);
        Some([
            1.,
            l[0] as f64,
            l[1] as f64,
            l[2] as f64,
            h[0] as f64,
            h[1] as f64,
            h[2] as f64,
        ])
    }
}

fn ordered_bounds(bounds: [f64; 6], matrix: M) -> Bounds {
    let mut out = [1., 0., 0., 0., 0., 0., 0.];
    // Each input already rounds to f32 before multiplication. Share the six
    // products per axis, retaining corner order for equal and unordered values.
    let [x0, y0, z0, x1, y1, z1] = bounds.map(|v| v as f32);
    for axis in 0..3 {
        let x = matrix[axis] as f32;
        let y = matrix[axis + 4] as f32;
        let z = matrix[axis + 8] as f32;
        let t = matrix[axis + 12] as f32;
        let xy = [
            x0 * x + y0 * y,
            x1 * x + y0 * y,
            x0 * x + y1 * y,
            x1 * x + y1 * y,
        ];
        let mut lo = (xy[0] + z0 * z) + t;
        let mut hi = lo;
        for depth in [z0 * z, z1 * z] {
            for plane in xy {
                let value = (plane + depth) + t;
                if value < lo {
                    lo = value;
                }
                if value > hi {
                    hi = value;
                }
            }
        }
        out[axis + 1] = f64::from(lo);
        out[axis + 4] = f64::from(hi);
    }
    out
}
pub fn merge_bounds(left: Bounds, right: Bounds) -> Bounds {
    if left[0] == 2. || right[0] == 3. {
        return left;
    }
    if left[0] == 3. || right[0] == 2. {
        return right;
    }
    if left[0] != 1. || right[0] != 1. {
        return left;
    }
    let mut out = left;
    for axis in 0..3 {
        if right[axis + 1] < left[axis + 1] {
            out[axis + 1] = right[axis + 1];
        }
        if right[axis + 4] > left[axis + 4] {
            out[axis + 4] = right[axis + 4];
        }
    }
    out
}
pub fn classify(bounds: Bounds, planes: &[Plane]) -> i32 {
    if bounds[0] == 3. {
        return 0;
    }
    if bounds[0] != 1. {
        return 1;
    }
    let mut inside = 0;
    for plane in planes {
        let near: V = std::array::from_fn(|a| bounds[a + if plane[a] <= 0. { 4 } else { 1 }]);
        let far: V = std::array::from_fn(|a| bounds[a + if plane[a] <= 0. { 1 } else { 4 }]);
        let n = [plane[0], plane[1], plane[2]];
        if (f(fdot(n, near) + plane[3]) as f32).to_bits() as i32 > 0 {
            return 0;
        }
        let d = f(fdot(n, far) + plane[3]);
        if !d.is_nan() && d <= 0. {
            inside += 1;
        }
    }
    if inside == planes.len() {
        3
    } else {
        1
    }
}
pub fn camera_planes(matrix: M, vertical: f64, aspect: f64, near: f64, far: f64) -> [Plane; 6] {
    let horizontal = f(vertical * f(aspect));
    let (near, far) = (f(near), f(far));
    let eye = [matrix[12], matrix[13], matrix[14]].map(f);
    // Follow cameras retain their authored, slightly non-orthonormal basis.
    // Transform the plane normals by the inverse transpose, and anchor the
    // side planes at the eye so their offsets are independent of the far clip.
    let normals = normal_matrix(matrix);
    let inputs = [
        ([0., 0., 1.], near),
        ([0., 0., -1.], -far),
        ([1., 0., horizontal], 0.),
        ([-1., 0., horizontal], 0.),
        ([0., -1., vertical], 0.),
        ([0., 1., vertical], 0.),
    ];
    inputs.map(|(n, offset)| {
        let len = f(fdot(n, n).sqrt());
        let n = if len == 0. {
            [1.; 3]
        } else {
            n.map(|x| f(x / len))
        };
        let normal: V =
            std::array::from_fn(|a| component(n, normals[a], normals[a + 3], normals[a + 6], 0.));
        [
            normal[0],
            normal[1],
            normal[2],
            f(offset - fdot(normal, eye)),
        ]
    })
}

#[cfg(test)]
mod inverse_order_tests {
    use super::*;

    #[test]
    fn inverse_matches_independent_number_order_and_ieee_contract() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/native-scene-inverse-order.json"
        ))
        .unwrap();
        let decode = |value: &serde_json::Value| {
            let value = value.as_str().unwrap();
            if value == "NaN" {
                f64::NAN
            } else {
                f64::from_bits(u64::from_str_radix(value, 16).unwrap())
            }
        };
        for sample in fixture["samples"].as_array().unwrap() {
            let input: M = std::array::from_fn(|i| decode(&sample["input"][i]));
            let actual = inverse(input);
            for (index, value) in actual.iter().enumerate() {
                let expected = decode(&sample["expected"][index]);
                if expected.is_nan() {
                    assert!(value.is_nan(), "{} [{index}] NaN", sample["name"]);
                } else {
                    assert_eq!(
                        value.to_bits(),
                        expected.to_bits(),
                        "{} [{index}] bits",
                        sample["name"]
                    );
                }
            }
        }
    }
}
#[cfg(test)]
mod camera_plane_tests {
    use super::*;

    #[test]
    fn long_far_clip_does_not_cull_a_visible_booster_below_the_camera() {
        // Follow-camera pose and tail-flame bounds from the corrected Drift start.
        let camera = [
            1.001368, 0., 0., 0., 0., 0.9689123, -0.2477429, 0., 0., 0.2474044, 0.9702377, 0.,
            70.383675, 29.84999, -393.62802, 1.,
        ];
        let flame = [1., 69.6969, 26.6404, -398.331, 70.5592, 27.5027, -398.0416];
        let below = [1., 69.6969, 23.6404, -398.331, 70.5592, 24.5027, -398.0416];
        let distant = [1., 69., 29., -1000., 71., 30., -999.];
        let short = camera_planes(camera, 0.5813405, 4. / 3., 1.5, 250.);
        let long = camera_planes(camera, 0.5813405, 4. / 3., 1.5, 4200.);

        assert_eq!(short[2..], long[2..]);
        assert_eq!(classify(flame, &long), 3);
        assert_eq!(classify(below, &long), 0);
        assert_eq!(classify(distant, &short), 0);
        assert_ne!(classify(distant, &long), 0);
    }
}
/// Inverse transpose of the column-major linear transform, or zeros for an
/// exactly singular matrix. Keep the cofactor order and shared reciprocal.
pub fn normal_matrix(e: M) -> [f64; 9] {
    let (t, n, r, s, a, o, c, l, z) = (e[0], e[1], e[2], e[4], e[5], e[6], e[8], e[9], e[10]);
    let h = z * a - o * l;
    let d = o * c - z * s;
    let g = l * s - a * c;
    let det = t * h + n * d + r * g;
    if det == 0. {
        return [0.; 9];
    }
    let b = 1. / det;
    [
        h * b,
        d * b,
        g * b,
        (r * l - z * n) * b,
        (z * t - r * c) * b,
        (n * c - l * t) * b,
        (o * n - r * a) * b,
        (r * s - o * t) * b,
        (a * t - n * s) * b,
    ]
}
pub fn black_volume(input: &[f64], world: M, normal: [f64; 9], eye: V) -> ([Plane; 5], usize) {
    let local_n = [input[12], input[13], input[14]];
    let n = normalize(std::array::from_fn(|a| {
        normal[a] * local_n[0] + normal[a + 3] * local_n[1] + normal[a + 6] * local_n[2]
    }))
    .map(f);
    let vertices: [V; 4] = std::array::from_fn(|i| {
        let p = [input[i * 3], input[i * 3 + 1], input[i * 3 + 2]];
        let w = 1. / (world[3] * p[0] + world[7] * p[1] + world[11] * p[2] + world[15]);
        std::array::from_fn(|a| {
            f((world[a] * p[0] + world[a + 4] * p[1] + world[a + 8] * p[2] + world[a + 12]) * w)
        })
    });
    let from = std::array::from_fn(|a| f(vertices[0][a] - eye[a]));
    let front = fdot(from, n) < 0.;
    let base = if front { n } else { n.map(|x| f(-x)) };
    let mut planes = [[0.; 4]; 5];
    planes[0] = [base[0], base[1], base[2], f(-fdot(vertices[0], base))];
    let mut count = 1;
    for edge in 0..4 {
        if input[15 + edge] == 0. {
            continue;
        }
        let start = if front { edge } else { (edge + 1) & 3 };
        let end = if front { (edge + 1) & 3 } else { edge };
        let a: V = std::array::from_fn(|j| f(vertices[start][j] - eye[j]));
        let b: V = std::array::from_fn(|j| f(vertices[end][j] - vertices[start][j]));
        let n = crate::cross(a, b);
        let len = f(fdot(n, n).sqrt());
        let n = if len == 0. {
            [1.; 3]
        } else {
            n.map(|x| f(x / len))
        };
        planes[count] = [n[0], n[1], n[2], f(-fdot(vertices[start], n))];
        count += 1;
    }
    (planes, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_matrix_preserves_cofactor_order_and_exact_singularity() {
        // Negative determinant with off-diagonal terms and a signed zero.
        let mirrored = [
            2., 1., 3., 0., 4., 5., 6., 0., 7., 8., 10., 0., 11., 12., 13., 1.,
        ];
        let expected = [2., 2., -3., 14., -1., -9., -9., 0., 6.].map(|v| v * (-1. / 3.));
        assert_eq!(
            normal_matrix(mirrored).map(f64::to_bits),
            expected.map(f64::to_bits)
        );

        let mut singular = mirrored;
        singular.copy_within(0..3, 4);
        assert_eq!(normal_matrix(singular).map(f64::to_bits), [0; 9]);

        // A tiny nonzero determinant must still produce the inverse scale.
        let mut scaled = IDENTITY;
        scaled[0] = 2.;
        scaled[5] = 4.;
        scaled[10] = f64::MIN_POSITIVE;
        let expected = [0.5, 0., 0., 0., 0.25, 0., 0., 0., 1. / f64::MIN_POSITIVE];
        assert_eq!(
            normal_matrix(scaled).map(f64::to_bits),
            expected.map(f64::to_bits)
        );
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn paired_products_match_independent_products_bit_for_bit() {
        if !std::is_x86_feature_detected!("avx") {
            return;
        }
        let check = |a: M, b: M, local: M| {
            // SAFETY: AVX support was checked above.
            let (left, right) = unsafe { transform_pair(&a, &b, &local) };
            for (result, parent) in [(left, a), (right, b)] {
                assert_eq!(
                    result.map(f64::to_bits),
                    multiply(parent, local).map(f64::to_bits)
                );
            }
        };
        let mut seed = 17u64;
        let mut matrix = || {
            std::array::from_fn(|_| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                (seed as i64) as f64 / 1e18
            })
        };
        for _ in 0..512 {
            check(matrix(), matrix(), matrix());
        }
        for x in [
            -0.,
            f64::from_bits(1),
            f64::MAX,
            f64::INFINITY,
            f64::from_bits(0x7ff8000000000010),
        ] {
            let mut parent = IDENTITY;
            parent[9] = x;
            check(parent, [-0.; 16], IDENTITY);
            check(IDENTITY, parent, matrix());
            check(matrix(), IDENTITY, parent);
        }
    }

    #[test]
    fn matrix_product_preserves_column_order_and_signed_zero() {
        let mut a = std::array::from_fn(|i| (i as f64 - 7.5) / 3.);
        let mut b = IDENTITY;
        b[0] = -0.;
        b[2] = 1e-18;
        b[12] = 0.3;
        for x in [
            0.,
            -0.,
            f64::MIN_POSITIVE,
            1e120,
            f64::from_bits(0x7ff8000000000010),
        ] {
            a[0] = x;
            for (left, right) in [(a, b), (b, a), (a, a)] {
                assert_eq!(
                    multiply(left, right).map(f64::to_bits),
                    scalar_product(left, right).map(f64::to_bits),
                );
            }
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn packed_corners_preserve_ordered_extrema() {
        let mut seed = 7921u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed as i32) as f64 / 32768.
        };
        for i in 0..4096 {
            let mut m = std::array::from_fn(|_| next());
            let mut b = std::array::from_fn(|_| next());
            match i % 6 {
                0 => b = [0., -0., 0., -0., 0., -0.],
                1 => m[i % 16] = f64::INFINITY,
                2 => m[i % 16] = f64::MAX,
                3 => m[i % 16] = f64::from_bits(0x7ff8000000000001),
                4 => m = [-0.; 16],
                _ => {}
            }
            assert_eq!(
                transform_bounds(b, m).map(f64::to_bits),
                ordered_bounds(b, m).map(f64::to_bits)
            );
        }
    }

    #[test]
    fn projected_bounds_match_ordered_corner_evaluation() {
        let m = [
            1., -0., -0.3, 0., 0.1, -1., 0.2, 0., -0.5, 0.3, 1., 0., 100., -0., 1e-8, 1.,
        ];
        for b in [
            [-0., 0., 0., 0., -0., -0.],
            [-0.1, -12., -1e-7, 4.01, 5., 7.25],
        ] {
            let actual = transform_bounds(b, m);
            for i in 0..3 {
                let at = |corner: usize| {
                    let point = std::array::from_fn(|j| b[j + 3 * ((corner >> j) & 1)]);
                    component(point, m[i], m[i + 4], m[i + 8], m[i + 12])
                };
                let (mut lo, mut hi) = (at(0), at(0));
                for p in (1..8).map(at) {
                    if p < lo {
                        lo = p;
                    }
                    if p > hi {
                        hi = p;
                    }
                }
                assert_eq!(actual[1 + i].to_bits(), lo.to_bits());
                assert_eq!(actual[4 + i].to_bits(), hi.to_bits());
            }
        }
    }
}
