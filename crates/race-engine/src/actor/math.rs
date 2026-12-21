//! Legacy model affine, quaternion and two-weight skin arithmetic.
#[cfg(feature = "desktop")]
pub use openkart_resources::affine_math::authored_local;
pub use openkart_resources::affine_math::{affine, f, mul, wide, ID, M};
pub use openkart_resources::affine_math::{interpolate_quaternion as quat, quaternion_dot as dot};
pub type Pose = [f64; 7];
pub fn direction(a: M, v: [f64; 3], point: bool) -> [f64; 3] {
    std::array::from_fn(|r| {
        let t = f(f(f(a[r * 4] * v[0]) + f(a[r * 4 + 1] * v[1])) + f(a[r * 4 + 2] * v[2]));
        if point {
            f(t + a[r * 4 + 3])
        } else {
            t
        }
    })
}
pub fn blend(a: Pose, b: Pose, t: f64) -> Pose {
    let mut q: [f64; 4] = b[3..].try_into().unwrap();
    let p: [f64; 4] = a[3..].try_into().unwrap();
    if dot(p, q) < 0. {
        q = q.map(|v| -v);
    }
    let q = quat(p, q, t);
    let mut out = [0.; 7];
    for i in 0..3 {
        out[i] = f(f(a[i] * f(1. - t)) + f(b[i] * t));
    }
    out[3..].copy_from_slice(&q);
    out
}
pub fn matrix(p: Pose) -> M {
    let [tx, ty, tz, x, y, z, w] = p;
    [
        f(1. - f(2. * f(f(y * y) + f(z * z)))),
        f(2. * f(f(x * y) - f(z * w))),
        f(2. * f(f(x * z) + f(y * w))),
        tx,
        f(2. * f(f(x * y) + f(z * w))),
        f(1. - f(2. * f(f(x * x) + f(z * z)))),
        f(2. * f(f(y * z) - f(x * w))),
        ty,
        f(2. * f(f(x * z) - f(y * w))),
        f(2. * f(f(y * z) + f(x * w))),
        f(1. - f(2. * f(f(x * x) + f(y * y)))),
        tz,
    ]
}
pub struct Reader<'a> {
    pub data: &'a [f64],
    pub at: usize,
}
impl<'a> Reader<'a> {
    pub fn take(&mut self) -> Result<f64, &'static str> {
        let v = *self.data.get(self.at).ok_or("Actor packet truncated")?;
        self.at += 1;
        if !v.is_finite() {
            return Err("Actor packet nonfinite");
        }
        Ok(v)
    }
    pub fn count(&mut self, max: usize) -> Result<usize, &'static str> {
        let v = self.take()?;
        if v < 0. || v.fract() != 0. || v > max as f64 {
            return Err("Actor packet count");
        }
        Ok(v as usize)
    }
    pub fn row<const N: usize>(&mut self) -> Result<[f64; N], &'static str> {
        let mut o = [0.; N];
        for v in &mut o {
            *v = self.take()?;
        }
        Ok(o)
    }
    /// Immutable authored mesh attributes retain source IEEE values. Counts,
    /// indices, weights and host state continue through the finite reader.
    pub fn authored_row<const N: usize>(&mut self) -> Result<[f64; N], &'static str> {
        let end = self.at.checked_add(N).ok_or("Actor packet truncated")?;
        let row = self
            .data
            .get(self.at..end)
            .ok_or("Actor packet truncated")?;
        self.at = end;
        Ok(row.try_into().unwrap())
    }
    pub fn index(&mut self, max: usize) -> Result<usize, &'static str> {
        let i = self.count(max)?;
        if i >= max {
            return Err("Actor packet index");
        }
        Ok(i)
    }
}

/// Original Object3D/Number quaternion compose for semantic attachment groups.
/// This is the same formula used by race_camera's existing Number camera owner.
pub fn compose_number(position: [f64; 3], q: [f64; 4], scale: [f64; 3]) -> [f64; 16] {
    let [x, y, z, w] = q;
    let [x2, y2, z2] = [x + x, y + y, z + z];
    let [xx, xy, xz, yy, yz, zz, wx, wy, wz] = [
        x * x2,
        x * y2,
        x * z2,
        y * y2,
        y * z2,
        z * z2,
        w * x2,
        w * y2,
        w * z2,
    ];
    let [sx, sy, sz] = scale;
    [
        (1. - (yy + zz)) * sx,
        (xy + wz) * sx,
        (xz - wy) * sx,
        0.,
        (xy - wz) * sy,
        (1. - (xx + zz)) * sy,
        (yz + wx) * sy,
        0.,
        (xz + wy) * sz,
        (yz - wx) * sz,
        (1. - (xx + yy)) * sz,
        0.,
        position[0],
        position[1],
        position[2],
        1.,
    ]
}
// PARITY-LOCK(actor-cold-affine): preserve original f32 authored products and
// Number semantic quaternion/multiply order. glam/FMA/SIMD gains NOT_MEASURED;
// require matrix/signed-zero, transformed ancestors, mounted sockets, raw/typed
// initialization and actual Kart/Character family CPU/GPU A/B before replacing.

/// Exact Three Number setFromRotationMatrix, shared by targets and balloon publishers.
pub fn quaternion_number(m: [f64; 16]) -> [f64; 4] {
    let m11 = m[0];
    let m12 = m[4];
    let m13 = m[8];
    let m21 = m[1];
    let m22 = m[5];
    let m23 = m[9];
    let m31 = m[2];
    let m32 = m[6];
    let m33 = m[10];
    let trace = m11 + m22 + m33;
    if trace > 0. {
        let s = 0.5 / (trace + 1.).sqrt();
        [(m32 - m23) * s, (m13 - m31) * s, (m21 - m12) * s, 0.25 / s]
    } else if m11 > m22 && m11 > m33 {
        let s = 2. * (1. + m11 - m22 - m33).sqrt();
        [0.25 * s, (m12 + m21) / s, (m13 + m31) / s, (m32 - m23) / s]
    } else if m22 > m33 {
        let s = 2. * (1. + m22 - m11 - m33).sqrt();
        [(m12 + m21) / s, 0.25 * s, (m23 + m32) / s, (m13 - m31) / s]
    } else {
        let s = 2. * (1. + m33 - m11 - m22).sqrt();
        [(m13 + m31) / s, (m23 + m32) / s, 0.25 * s, (m21 - m12) / s]
    }
}

#[cfg(test)]
mod authored_attribute_tests {
    use super::Reader;
    #[test]
    fn source_attributes_preserve_ieee_without_relaxing_semantic_fields() {
        let data = [f64::NAN, f64::INFINITY, -0., 2.];
        let mut reader = Reader { data: &data, at: 0 };
        let row = reader.authored_row::<3>().unwrap();
        assert!(row[0].is_nan());
        assert_eq!(row[1], f64::INFINITY);
        assert_eq!(row[2].to_bits(), (-0f64).to_bits());
        assert_eq!(reader.count(3), Ok(2));
        assert!(reader.authored_row::<1>().is_err());
        assert_eq!(reader.at, 4);
        assert!(Reader { data: &data, at: 0 }.row::<3>().is_err());
        assert!(Reader { data: &data, at: 0 }.count(3).is_err());
    }
}
