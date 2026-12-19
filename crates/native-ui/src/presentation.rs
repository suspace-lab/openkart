//! Pure character panel and graduation math shared with presentation rules.

use crate::numeric;

fn f(v: f64) -> f64 {
    v as f32 as f64
}

fn uint(v: f64) -> Result<u32, String> {
    if v < 0. || v > u32::MAX as f64 || v.fract() != 0. {
        Err("Invalid UI integer".into())
    } else {
        Ok(v as u32)
    }
}

fn multiply(a: [f64; 12], b: [f64; 12]) -> [f64; 12] {
    let mut out = [0.; 12];
    for row in 0..3 {
        for col in 0..3 {
            out[row * 4 + col] = f(f(f(a[row * 4] * b[col]) + f(a[row * 4 + 1] * b[4 + col]))
                + f(a[row * 4 + 2] * b[8 + col]));
        }
        out[row * 4 + 3] = f(f(
            f(f(a[row * 4] * b[3]) + f(a[row * 4 + 1] * b[7])) + f(a[row * 4 + 2] * b[11])
        ) + a[row * 4 + 3]);
    }
    out
}

pub(crate) fn character_rects(v: &[f64]) -> Result<Vec<f64>, String> {
    if v.len() < 17 {
        return Err("Invalid character layout".into());
    }
    let n = uint(v[15])? as usize;
    let count = uint(v[16])? as usize;
    if v.len() != 17 + n + count || v[12] <= 0. || v[13] <= 0. {
        return Err("Invalid character packet".into());
    }
    let text = &v[17..17 + n];
    let glyphs = &v[17 + n..];
    let width = f(v[3]);
    let height = f(v[4]);
    let advance = f(width + f(v[7]));
    let text_width = f(advance * v[14]);
    let available = f(f(v[2]) - f(v[0]));
    let round = |x: f64| f(x + if x < 0. { -0.5 } else { 0.5 }).trunc();
    let mut left = f(v[0]);
    if v[8] != 0. {
        left = f(left + round(f(f(available - text_width) * 0.5)));
    }
    if v[9] != 0. {
        left = f(v[0] + round(f(available - text_width)));
    }
    let top = f(v[1]);
    let mut out = vec![];
    for &ch in text {
        if ch != 32. {
            let mut x = 0.;
            let mut y = 0.;
            let mut found = false;
            for &candidate in glyphs {
                if candidate == ch {
                    found = true;
                    break;
                }
                x = f(x + width);
                if x >= v[10] {
                    y = f(y + height);
                    x = 0.;
                }
                if candidate == 124. {
                    y = f(y + height);
                    x = 0.;
                }
            }
            if found {
                let fx = f(v[5] + x);
                let fy = f(v[6] + y);
                out.extend([
                    ch,
                    left,
                    top,
                    f(left + width),
                    f(top + height),
                    fx,
                    fy,
                    width,
                    height,
                ]);
            }
        }
        left = f(left + advance);
    }
    Ok(out)
}

pub(crate) fn speed_character_rects(v: &[f64]) -> Result<Vec<f64>, String> {
    let mut quads = character_rects(v)?;
    if quads.is_empty() || v[14] == 3. {
        return Ok(quads);
    }
    let mut reference = v[..17].to_vec();
    reference[14] = 3.;
    reference[15] = 3.;
    reference.extend([48.; 3]);
    reference.extend_from_slice(&v[17 + v[15] as usize..]);
    let reference = character_rects(&reference)?;
    if reference.len() == 27 {
        let delta = f(reference[1] + reference[21] - quads[1] - quads[quads.len() - 6]);
        let half = f(delta * 0.5);
        let shift = f(half + if half < 0. { -0.5 } else { 0.5 }).trunc();
        for quad in quads.chunks_exact_mut(9) {
            quad[1] = f(quad[1] + shift);
            quad[3] = f(quad[3] + shift);
        }
    }
    Ok(quads)
}

#[cfg(test)]
#[test]
fn dashboard_speed_rects_keep_the_three_digit_template_center() {
    for (digits, expected) in [(1, [10., 20.]), (2, [5., 25.]), (3, [0., 30.])] {
        let mut input = vec![
            0.,
            0.,
            32.,
            10.,
            10.,
            0.,
            0.,
            0.,
            0.,
            0.,
            20.,
            0.,
            20.,
            10.,
            digits as f64,
            digits as f64,
            2.,
        ];
        input.extend(vec![49.; digits]);
        input.extend([48., 49.]);
        let quads = speed_character_rects(&input).unwrap();
        assert_eq!([quads[1], quads[quads.len() - 6]], expected);
    }
}

pub fn characters(v: &[f64]) -> Result<Vec<f64>, String> {
    let mut out = character_rects(v)?;
    for q in out.chunks_exact_mut(9) {
        let fx = q[5];
        let fy = q[6];
        let width = q[7];
        let height = q[8];
        q[5] = f(fx / v[12]);
        q[6] = f(fy / v[13]);
        q[7] = f(f(fx + width) / v[12]);
        q[8] = f(f(fy + height) / v[13]);
    }
    Ok(out)
}

pub fn graduation(v: &[f64]) -> Result<Vec<f64>, String> {
    if v.len() % 9 != 0 {
        return Err("Invalid graduation batch".into());
    }
    let mut out = Vec::with_capacity(v.len());
    for v in v.chunks_exact(9) {
        if v[5] == v[4] {
            return Err("Invalid graduation range".into());
        }
        let degree = f((f(v[3]) - f(v[2])) * (f(v[8]) - f(v[4])) / (f(v[5]) - f(v[4])) + f(v[2]));
        let angle = f(-degree * f(3.141592025756836) / f(180.));
        // Graduation edges use the local f32 sin/cos wrappers; keep the
        // degree-to-radian angle conversion order unchanged.
        let c = f(numeric::cos(angle));
        let s = f(numeric::sin(angle));
        let a = [1., 0., 0., f(v[6]), 0., 1., 0., 0., 0., 0., 1., f(v[7])];
        let b = [c, 0., s, 0., 0., 1., 0., 0., f(-s), 0., c, 0.];
        let d = [1., 0., 0., f(-v[6]), 0., 1., 0., -0., 0., 0., 1., f(-v[7])];
        let m = multiply(multiply(a, b), d);
        for (x, y) in [(0., 0.), (0., v[1]), (v[0], 0.), (v[0], v[1])] {
            for row in [0, 2] {
                out.push(f(f(
                    f(f(m[row * 4] * f(x)) + f(m[row * 4 + 1] * 0.)) + f(m[row * 4 + 2] * f(y))
                ) + m[row * 4 + 3]));
            }
        }
        out.push(degree);
    }
    Ok(out)
}
