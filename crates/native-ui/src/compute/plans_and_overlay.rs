use super::fonts_and_glyphs::put_word;
use super::{integer, shape, Compute};
use crate::numeric;

pub(super) fn command(c: &mut Compute, op: u32, v: &[f64]) -> Result<Vec<f64>, String> {
    match op {
        34 => edit(c, v),
        35 => raster_plan(v),
        41 => font_metrics(v),
        48 => {
            if v.len() != 9 {
                return Err("Invalid edit bounds".into());
            }
            Ok(vec![
                v[0] + v[4],
                v[1] + ((v[3] - v[5] - v[7] - v[8]) / 2.).floor() + v[5],
                (v[2] - v[4] - v[6]).max(0.),
                v[8],
            ])
        }
        49 => text_plan(v),
        51 => {
            if v.len() != 12 {
                return Err("Invalid fractional raster query".into());
            }
            let integer = |n: f64| (n - n.round()).abs() < 1e-7;
            let fractional = v[7] != 0.
                || v[8] != 0.
                || ![
                    v[6] * v[2] / v[4],
                    v[9] * v[3] / v[5],
                    v[6] * v[0] + v[10],
                    v[9] * v[1] + v[11],
                    v[6] * (v[0] + v[2]) + v[10],
                    v[9] * (v[1] + v[3]) + v[11],
                ]
                .into_iter()
                .all(integer);
            Ok(vec![fractional as u8 as f64])
        }
        55 => image_plan(v),
        _ => unreachable!(),
    }
}

fn image_plan(v: &[f64]) -> Result<Vec<f64>, String> {
    if v.len() != 6 && v.len() != 8 && v.len() != 12 {
        return Err("Invalid image draw arguments".into());
    }
    let width = v[0];
    let height = v[1];
    let (mut sx, mut sy, mut sw, mut sh, mut dx, mut dy, mut dw, mut dh) = match v.len() {
        6 => (0., 0., width, height, v[4], v[5], width, height),
        8 => (0., 0., width, height, v[4], v[5], v[6], v[7]),
        _ => (v[4], v[5], v[6], v[7], v[8], v[9], v[10], v[11]),
    };
    if sw < 0. {
        sx += sw;
        sw = -sw;
    }
    if sh < 0. {
        sy += sh;
        sh = -sh;
    }
    if dw < 0. {
        dx += dw;
        dw = -dw;
    }
    if dh < 0. {
        dy += dh;
        dh = -dh;
    }
    if sw == 0. || sh == 0. {
        return Ok(vec![]);
    }
    let x = sx.max(0.);
    let y = sy.max(0.);
    let w = (sx + sw).min(width) - x;
    let h = (sy + sh).min(height) - y;
    if w <= 0. || h <= 0. {
        return Ok(vec![]);
    }
    Ok(vec![
        dx + (x - sx) * dw / sw,
        dy + (y - sy) * dh / sh,
        w * dw / sw,
        h * dh / sh,
        x / width,
        y / height,
        (x + w) / width,
        (y + h) / height,
    ])
}

fn text_plan(v: &[f64]) -> Result<Vec<f64>, String> {
    if v.len() != 16 {
        return Err("Invalid text raster plan".into());
    }
    let l = v[0] * v[10];
    let h = v[3] * v[10];
    let m = v[0] * v[6] + v[4];
    let u = v[3] * v[7] + v[5];
    let smooth = v[11] != 0.;
    let x = if smooth { m } else { m.floor() };
    let y = if smooth { u } else { u.floor() };
    let k = if smooth { 0. } else { m - x };
    let p = if smooth { 0. } else { u - y };
    let width = (v[8] * l + k).ceil();
    let height = (v[9] * h + p).ceil();
    let fast = v[1] == 0.
        && v[2] == 0.
        && l > 0.
        && h > 0.
        && width <= 4096.
        && height <= 512.
        && width * height <= 512. * 512.
        && v[12] != 0.
        && v[13] != 0.
        && v[14] == 0.;
    Ok(vec![l, h, x, y, k, p, width, height, fast as u8 as f64])
}

fn font_metrics(v: &[f64]) -> Result<Vec<f64>, String> {
    if v.len() != 6 && v.len() != 11 {
        return Err("Invalid font metric packet".into());
    }
    let size = v[0];
    let stroke = v[1];
    let f = |n: f64| n as f32 as f64;
    let metric = |n: f64| f(f(f(n / v[2]) * size) + 2. * stroke).trunc();
    let mut out = vec![metric(v[3]), metric(v[4]), metric(v[5]) - stroke];
    if v.len() == 11 {
        let code = v[6];
        let n = v[7];
        let s = v[8] as i32;
        let i = v[9];
        let l = v[10] as i32;
        let advance = if code == 32. {
            ((size + 2. * stroke) / 3.).floor()
        } else {
            (if code == 12288. {
                (s >> 6) as f64
            } else {
                ((n as i32) >> 6) as f64 + i
            }) + 2. * stroke
        };
        out.extend([
            advance,
            (n / 64.).trunc(),
            f(f(f(v[5] / v[2]) * size) - (l >> 6) as f64).trunc(),
        ]);
    }
    Ok(out)
}

// UTF-16 selection endpoints are sliced independently before code-point
// iteration.
fn edit(c: &Compute, v: &[f64]) -> Result<Vec<f64>, String> {
    if v.len() < 11 {
        return Err("Invalid edit display".into());
    }
    let n = integer(v[10], 32768)?;
    let font_id = integer(v[9], u32::MAX as usize)? as u32;
    if v.len() != 11 + n * if font_id == 0 { 3 } else { 1 } {
        return Err("Invalid edit text widths".into());
    }
    let display_units = if v[8] != 0. {
        vec![42.; n]
    } else {
        v[11..11 + n].to_vec()
    };
    let units = &display_units;
    let widths = if font_id == 0 {
        &v[11 + n..11 + n * 2]
    } else {
        &[]
    };
    let single = if font_id == 0 { &v[11 + n * 2..] } else { &[] };
    let start = integer(v[4], n)?;
    let end = integer(v[5], n)?;
    let measure = |lo: usize, hi: usize| -> Result<f64, String> {
        let mut at = lo;
        let mut sum = 0.;
        while at < hi {
            let paired = units[at] >= 55296.
                && units[at] <= 56319.
                && at + 1 < hi
                && units[at + 1] >= 56320.
                && units[at + 1] <= 57343.;
            sum += if font_id == 0 {
                if paired {
                    widths[at]
                } else {
                    single[at]
                }
            } else {
                let code = if paired {
                    0x10000 + (((units[at] as u32) - 0xd800) << 10) + (units[at + 1] as u32)
                        - 0xdc00
                } else {
                    units[at] as u32
                };
                c.advance(font_id, code)? as f64
            };
            if paired {
                at += 1;
            }
            at += 1;
        }
        Ok(sum)
    };
    let used = measure(0, n)?;
    let caret = measure(0, end)?;
    let scroll = (caret - v[2] + 1.).max(0.);
    let aligned = (v[0]
        + if v[3] == 2. {
            v[2] - used
        } else if v[3] == 1. {
            ((v[2] - used) / 2.).floor()
        } else {
            0.
        })
    .floor();
    let x = if used >= v[2] { v[0] } else { aligned } - scroll;
    let mut out = vec![
        x,
        used,
        caret,
        x + measure(0, start)?,
        measure(start, end)?,
        (v[6] != 0. && start != end) as u8 as f64,
        (v[6] != 0. && start == end && (v[7] / 500.).floor() % 2. == 0.) as u8 as f64,
    ];
    if v[8] != 0. {
        out.extend(display_units);
    }
    Ok(out)
}

fn raster_plan(v: &[f64]) -> Result<Vec<f64>, String> {
    if v.len() != 16 {
        return Err("Invalid UI raster plan".into());
    }
    let x = v[0];
    let y = v[1];
    let w = v[2];
    let h = v[3];
    let points = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
        .map(|(x, y)| (v[4] * x + v[6] * y + v[8], v[5] * x + v[7] * y + v[9]));
    let lo_x = points
        .iter()
        .map(|p| p.0)
        .fold(f64::INFINITY, f64::min)
        .floor()
        .max(0.)
        .max(v[10].floor());
    let lo_y = points
        .iter()
        .map(|p| p.1)
        .fold(f64::INFINITY, f64::min)
        .floor()
        .max(0.)
        .max(v[11].floor());
    let hi_x = points
        .iter()
        .map(|p| p.0)
        .fold(f64::NEG_INFINITY, f64::max)
        .ceil()
        .min(v[14])
        .min((v[10] + v[12]).ceil());
    let hi_y = points
        .iter()
        .map(|p| p.1)
        .fold(f64::NEG_INFINITY, f64::max)
        .ceil()
        .min(v[15])
        .min((v[11] + v[13]).ceil());
    Ok(vec![lo_x, lo_y, hi_x - lo_x, hi_y - lo_y])
}

pub(super) fn overlay_bytes(
    c: &mut Compute,
    op: u32,
    id: u32,
    v: &[f64],
    input: &[u8],
) -> Result<Vec<u8>, String> {
    match op {
        4 => {
            // Clamp-to-edge atlas padding, independent of image execution.
            if v.len() != 2 {
                return Err("Invalid glyph padding".into());
            }
            let w = integer(v[0], 4096)?;
            let h = integer(v[1], 4096)?;
            if input.len() != shape(w, h)? * 4 {
                return Err("Glyph padding byte bounds".into());
            }
            let mut out = vec![0; shape(w + 2, h + 2)? * 4];
            if w > 0 && h > 0 {
                for y in 0..h + 2 {
                    for x in 0..w + 2 {
                        let src = ((y.saturating_sub(1).min(h - 1)) * w
                            + x.saturating_sub(1).min(w - 1))
                            * 4;
                        let dst = (y * (w + 2) + x) * 4;
                        out[dst..dst + 4].copy_from_slice(&input[src..src + 4]);
                    }
                }
            }
            Ok(out)
        }
        6 => {
            if v.len() != 3 {
                return Err("Invalid atlas upload".into());
            }
            let w = integer(v[0], 4096)?;
            let h = integer(v[1], 4096)?;
            let pad = if v[2] != 0. { 1 } else { 0 };
            if input.len() != shape(w, h)? * 4 {
                return Err("Atlas upload bounds".into());
            }
            let width = w + pad * 2;
            let height = h + pad * 2;
            let stride = (width * 4 + 255) / 256 * 256;
            let mut out = Vec::with_capacity(12 + stride * height);
            put_word(&mut out, width);
            put_word(&mut out, height);
            put_word(&mut out, stride);
            out.resize(12 + stride * height, 0);
            if w > 0 && h > 0 {
                for y in 0..height {
                    let sy = y.saturating_sub(pad).min(h - 1);
                    for x in 0..width {
                        let sx = x.saturating_sub(pad).min(w - 1);
                        let from = (sy * w + sx) * 4;
                        let to = 12 + y * stride + x * 4;
                        out[to..to + 4].copy_from_slice(&input[from..from + 4]);
                    }
                }
            }
            Ok(out)
        }
        5 => {
            if input.len() % 256 != 0 || input.len() > 64 * 256 {
                return Err("Invalid UI quad batch".into());
            }
            let mut out = Vec::with_capacity(input.len() / 2);
            for quad in input.chunks_exact(256) {
                let read =
                    |i: usize| f64::from_le_bytes(quad[i * 8..i * 8 + 8].try_into().unwrap());
                let q: [f64; 30] = std::array::from_fn(read);
                if q.iter().any(|n| !n.is_finite()) {
                    return Err("Invalid UI quad value".into());
                }
                for n in &q[..10] {
                    out.extend(n.to_le_bytes());
                }
                let u0 = (q[10] + q[16] * q[12]) / q[14];
                let u1 = (q[10] + q[18] * q[12]) / q[14];
                let mut v0 = (q[11] + q[17] * q[13]) / q[15];
                let mut v1 = (q[11] + q[19] * q[13]) / q[15];
                if q[29] != 0. {
                    v0 = 1. - v0;
                    v1 = 1. - v1;
                }
                for n in [
                    u0,
                    v0,
                    u1,
                    v1,
                    q[20],
                    q[21],
                    q[22],
                    q[23] * q[24],
                    q[25].floor(),
                    q[26].floor(),
                    (q[25] + q[27]).ceil(),
                    (q[26] + q[28]).ceil(),
                ] {
                    out.extend((n as f32).to_le_bytes());
                }
            }
            Ok(out)
        }
        7 => {
            if input.len() != 4 {
                return Err("invalid overlay color".into());
            }
            Ok(input
                .iter()
                .flat_map(|v| (*v as f64 / 255.).to_le_bytes())
                .collect())
        }
        8 => {
            if v.len() != 10 {
                return Err("invalid overlay pointer projection".into());
            }
            Ok([
                (v[0] - v[2]) * v[6] / v[4] - v[8],
                (v[1] - v[3]) * v[7] / v[5] - v[9],
            ]
            .into_iter()
            .flat_map(f64::to_le_bytes)
            .collect())
        }
        9 => {
            if v.len() != 2 {
                return Err("Invalid navigation scale".into());
            }
            Ok((v[0] / v[1]).to_le_bytes().to_vec())
        }
        10 => {
            if v.len() != 4 {
                return Err("Invalid overlay pixel layout".into());
            }
            Ok(overlay_pixels(v[0], v[1], v[2], v[3])?
                .into_iter()
                .flat_map(f64::to_le_bytes)
                .collect())
        }
        12 => {
            if v.len() != 23 {
                return Err("Invalid overlay source layout".into());
            }
            let a = v[9] / v[16];
            let d = v[12] / v[16];
            let x = v[13] / v[16] - if v[15] != 0. { v[17] } else { 0. };
            let y = v[14] / v[16] - if v[15] != 0. { v[18] } else { 0. };
            if v[10] != 0. || v[11] != 0. || !(a > 0. && d > 0.) {
                return Err("overlay does not support the current coordinate transform".into());
            }
            let project = |r: &[f64]| [r[0] * a + x, r[1] * d + y, r[2] * a, r[3] * d];
            let viewport = if v[15] != 0. {
                [-v[17], -v[18], v[19], v[20]]
            } else {
                [0., 0., v[21], v[22]]
            };
            let mut visible = overlay_intersection(project(&v[0..4]), viewport);
            if v[4] != 0. {
                visible = overlay_intersection(visible, project(&v[5..9]));
            }
            Ok([a, d, x, y, visible[0], visible[1], visible[2], visible[3]]
                .into_iter()
                .flat_map(f64::to_le_bytes)
                .collect())
        }
        13 => {
            if v.len() != 9 {
                return Err("Invalid overlay display pixels".into());
            }
            let pixels = overlay_pixels(v[0], v[1], numeric::max(v[2] / v[4], v[3] / v[5]), v[6])?;
            let sx = pixels[0] / v[0];
            let sy = pixels[1] / v[1];
            Ok([pixels[0], pixels[1], sx, sy, -v[7] * sx, -v[8] * sy]
                .into_iter()
                .flat_map(f64::to_le_bytes)
                .collect())
        }
        14 => {
            let cache = c
                .raster_caches
                .get_mut(&id)
                .ok_or("Stale UI raster owner")?;
            let op = v.first().copied().ok_or("invalid overlay command")?;
            let out = match integer(op, 7)? {
                0 => {
                    if v.len() != 3 {
                        return Err("invalid overlay resize".into());
                    }
                    cache.clip = [0., 0., v[1], v[2]];
                    cache.stack.clear();
                    cache.path.clear();
                    cache.clip.to_vec()
                }
                1 => {
                    cache.stack.push(cache.clip);
                    cache.clip.to_vec()
                }
                2 => {
                    if let Some(clip) = cache.stack.pop() {
                        cache.clip = clip;
                    }
                    cache.clip.to_vec()
                }
                3 => {
                    cache.path.clear();
                    cache.clip.to_vec()
                }
                4 => {
                    if v.len() != 11 {
                        return Err("invalid overlay path rectangle".into());
                    }
                    let rect = overlay_bounds(&v[1..], false);
                    cache.path.push(rect);
                    rect.to_vec()
                }
                5 => {
                    if cache.path.len() != 1 {
                        return Err("overlay clipping requires a rectangular layout clip".into());
                    }
                    cache.clip = overlay_intersection(cache.clip, cache.path[0]);
                    cache.clip.to_vec()
                }
                6 => {
                    let mut values = cache.clip.to_vec();
                    values.extend([cache.stack.len() as f64, cache.path.len() as f64]);
                    values
                }
                7 => {
                    if v.len() != 13 {
                        return Err("invalid overlay clear bounds".into());
                    }
                    let region =
                        overlay_intersection(cache.clip, overlay_bounds(&v[1..11], v[11] != 0.));
                    let mut values = region.to_vec();
                    values.extend([
                        region[0],
                        v[12] - region[1] - region[3],
                        region[2],
                        region[3],
                    ]);
                    values
                }
                _ => unreachable!(),
            };
            Ok(out.into_iter().flat_map(f64::to_le_bytes).collect())
        }
        15 => {
            if v.len() != 6 {
                return Err("invalid overlay stroke plan".into());
            }
            let (x, y, w, h, n) = (v[0], v[1], v[2], v[3], v[4]);
            let values = if v[5] != 0. {
                vec![1., x - n, y - n, w + 2. * n, h + 2. * n]
            } else {
                vec![
                    0.,
                    x - n / 2.,
                    y - n / 2.,
                    w + n,
                    n,
                    x - n / 2.,
                    y + h - n / 2.,
                    w + n,
                    n,
                    x - n / 2.,
                    y + n / 2.,
                    n,
                    h - n,
                    x + w - n / 2.,
                    y + n / 2.,
                    n,
                    h - n,
                ]
            };
            Ok(values.into_iter().flat_map(f64::to_le_bytes).collect())
        }
        16 => {
            let values = if v.first() == Some(&0.) {
                if v.len() != 7 {
                    return Err("Invalid window projection".into());
                }
                if !(v[3] > 0. && v[4] > 0.) || !v[3..7].iter().all(|v| v.is_finite()) {
                    return Err("invalid window projection parameters".into());
                }
                vec![v[1] / v[3], v[2] / v[4]]
            } else {
                if v.len() != 12 {
                    return Err("Invalid UI display rectangle".into());
                }
                let q = &v[1..];
                let mut r = if q[8] == 2. {
                    [q[0], q[1], q[2], q[3]]
                } else if q[8] != 0. {
                    [
                        (q[0] - q[6]) / q[4],
                        (q[1] - q[7]) / q[5],
                        q[2] / q[4],
                        q[3] / q[5],
                    ]
                } else {
                    [
                        q[0] * q[4] + q[6],
                        q[1] * q[5] + q[7],
                        q[2] * q[4],
                        q[3] * q[5],
                    ]
                };
                if q[10] != 0. {
                    r[0] += q[9];
                }
                r.to_vec()
            };
            Ok(values.into_iter().flat_map(f64::to_le_bytes).collect())
        }
        17 => {
            if !(v.len() == 8 || v.len() == 9) {
                return Err("invalid overlay clip insets".into());
            }
            let r = [v[0], v[1], v[2], v[3]];
            let inner = [v[4], v[5], v[6], v[7]];
            let clip = if v.get(8) == Some(&1.) {
                inner
            } else {
                overlay_intersection(r, inner)
            };
            Ok([
                clip[1] - r[1],
                r[0] + r[2] - clip[0] - clip[2],
                r[1] + r[3] - clip[1] - clip[3],
                clip[0] - r[0],
            ]
            .into_iter()
            .flat_map(f64::to_le_bytes)
            .collect())
        }
        19 => {
            if v.is_empty() {
                return Err("Missing UI surface command".into());
            }
            let values = match v[0] as u32 {
                0 => {
                    if v.len() != 6 {
                        return Err("Invalid horizontal UI surface".into());
                    }
                    let ratio = numeric::min(
                        numeric::min(v[3], 4096. / v[1]),
                        numeric::min(4096. / v[4], (3840000. / (v[1] * v[4])).sqrt()),
                    );
                    vec![
                        ratio,
                        (v[1] * ratio).ceil(),
                        (v[4] * ratio).ceil(),
                        -v[2],
                        -v[5],
                    ]
                }
                1 => {
                    if v.len() != 4 {
                        return Err("Invalid UI surface transform".into());
                    }
                    vec![v[2] * v[1], v[3] * v[1]]
                }
                2 => {
                    let mut ratio = 1.;
                    for scale in &v[1..] {
                        ratio = numeric::max(ratio, 1. / scale);
                    }
                    vec![ratio]
                }
                _ => return Err("Unknown UI surface command".into()),
            };
            Ok(values.into_iter().flat_map(f64::to_le_bytes).collect())
        }
        _ => unreachable!(),
    }
}

fn overlay_pixels(
    width: f64,
    height: f64,
    overlay_scale: f64,
    pixel_ratio: f64,
) -> Result<[f64; 2], String> {
    if ![width, height, overlay_scale, pixel_ratio]
        .iter()
        .all(|v| v.is_finite() && *v > 0.)
    {
        return Err("invalid overlay dimensions".into());
    }
    let ratio = numeric::max(2., overlay_scale * pixel_ratio)
        .min(4096. / width)
        .min(4096. / height)
        .min((4194304. / (width * height)).sqrt());
    let pixel_width = numeric::max(1., 4096_f64.min((width * ratio).ceil()));
    let pixel_height = numeric::max(
        1.,
        4096_f64
            .min((height * ratio).ceil())
            .min((4194304. / pixel_width).floor()),
    );
    Ok([pixel_width, pixel_height])
}

fn overlay_intersection(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let x = numeric::max(a[0], b[0]);
    let y = numeric::max(a[1], b[1]);
    [
        x,
        y,
        numeric::max(0., numeric::min(a[0] + a[2], b[0] + b[2]) - x),
        numeric::max(0., numeric::min(a[1] + a[3], b[1] + b[3]) - y),
    ]
}
// Named color parsing and viewport measurements are platform capabilities; raw
// RGBA, transforms, clipping, pixel budgets and pointer scaling are computed here.
// Batching these packets must preserve signed-zero, clip, close and event
// reentry ordering.

fn overlay_bounds(v: &[f64], ignore: bool) -> [f64; 4] {
    let (x, y, w, h) = (v[0], v[1], v[2], v[3]);
    let points = if ignore {
        vec![[x, y], [x + w, y + h]]
    } else {
        [[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
            .into_iter()
            .map(|p| {
                [
                    v[4] * p[0] + v[6] * p[1] + v[8],
                    v[5] * p[0] + v[7] * p[1] + v[9],
                ]
            })
            .collect()
    };
    let mut left = f64::INFINITY;
    let mut top = f64::INFINITY;
    let mut right = f64::NEG_INFINITY;
    let mut bottom = f64::NEG_INFINITY;
    for p in points {
        left = numeric::min(left, p[0]);
        top = numeric::min(top, p[1]);
        right = numeric::max(right, p[0]);
        bottom = numeric::max(bottom, p[1]);
    }
    [left, top, right - left, bottom - top]
}
// Clip save/restore and current-path lifetime stay inside the raster owner.
// Compact path flags and combined geometry packets must preserve clip, error,
// callback and signed-zero ordering.
