use super::math::M;
use crate::f;
// PRS wire: phase/frequency/cycle; position, rotation, scale descriptors at
// 3/8/13 (type,first,count,start,stop); composite scalar descriptors at18/21/24.
// Compact keys retain the decoded resource's u32 time and original f32 bits.
// Wide f64 rows remain available for independent storage/performance A/B.
#[derive(Clone)]
pub enum Keys {
    Wide(Vec<f64>),
    Compact(Vec<u32>),
}
impl Keys {
    pub fn new(count: usize, compact: bool) -> Self {
        if compact {
            Self::Compact(vec![0; count * 5])
        } else {
            Self::Wide(vec![0.; count * 6])
        }
    }
    pub fn len(&self) -> usize {
        match self {
            Self::Wide(v) => v.len() / 6,
            Self::Compact(v) => v.len() / 5,
        }
    }
    #[cfg(not(feature = "app-world"))]
    pub fn ptr(&self) -> usize {
        match self {
            Self::Wide(v) => v.as_ptr() as usize,
            Self::Compact(v) => v.as_ptr() as usize,
        }
    }
    fn get(&self, key: usize, component: usize) -> f64 {
        match self {
            Self::Wide(v) => v[key * 6 + component],
            Self::Compact(v) => {
                let word = v[key * 5 + component];
                if component == 0 {
                    word as f64
                } else {
                    f32::from_bits(word) as f64
                }
            }
        }
    }
}
pub fn uint(value: f64) -> Result<u32, i32> {
    if !value.is_finite() || !(0.0..=4294967296.).contains(&value) {
        Err(-10)
    } else {
        Ok(f(value).trunc() as u64 as u32)
    }
}
pub fn word(value: f64) -> u32 {
    if !value.is_finite() || value == 0. {
        return 0;
    }
    let n = value.trunc() % 4294967296.;
    if n < 0. {
        (n + 4294967296.) as u32
    } else {
        n as u32
    }
}
pub fn sample_time(
    base: &[f64],
    state: &mut [f64],
    time: u32,
    start: f64,
    stop: f64,
    authored_age: bool,
) -> Result<f64, i32> {
    if state[9] != 0. {
        return Ok(state[5]);
    }
    state[6] = start;
    state[7] = stop;
    if !authored_age && state[0] == 0. && time != 0 {
        state[0] = time as f64;
    }
    let shifted = word(state[0] + base[0]);
    let mut elapsed = if time < shifted {
        0
    } else {
        word(time as f64 + base[0] - state[0])
    };
    let frequency = if (state[3] as f32).to_bits() == 0x3f800000 {
        base[1]
    } else {
        state[3]
    };
    if (frequency as f32).to_bits() != 0x3f800000 {
        elapsed = uint(f(f(elapsed as f64) * frequency))?;
    }
    let span = uint(f(f(word(stop - start) as f64) * frequency))?;
    if span == 0 {
        return Ok(elapsed as f64);
    }
    let mode = if state[8] != 0. { state[4] } else { base[2] };
    Ok(match mode {
        0.0 => word((elapsed % span) as f64 + start) as f64,
        1.0 => {
            let cycle = elapsed / span;
            if authored_age {
                state[2] = (cycle % 2) as f64;
            } else if cycle as f64 != state[1] {
                state[2] = if state[2] == 0. { 1. } else { 0. };
            }
            state[1] = cycle as f64;
            let rem = elapsed % span;
            if state[2] != 0. {
                span.wrapping_sub(rem) as f64
            } else {
                rem as f64
            }
        }
        2.0 => {
            if (elapsed as f64) < start {
                start
            } else if (elapsed as f64) > stop {
                stop
            } else {
                elapsed as f64
            }
        }
        _ => time as f64,
    })
}
fn pair(keys: &Keys, first: usize, count: usize, time: f64) -> (usize, usize) {
    let mut left = 0;
    while left + 1 < count && time > keys.get(first + left + 1, 0) {
        left += 1;
    }
    (first + left, first + (left + 1).min(count - 1))
}
fn fraction(keys: &Keys, left: usize, right: usize, time: f64) -> f64 {
    let start = keys.get(left, 0);
    let stop = keys.get(right, 0);
    let span = (stop as u32).wrapping_sub(start as u32);
    if span == 0 {
        0.
    } else {
        f(f(word(time - start) as f64) / f(span as f64))
    }
}
fn vector(keys: &Keys, track: &[f64], time: f64) -> [f64; 3] {
    let (left, right) = pair(keys, track[1] as usize, track[2] as usize, time);
    if left == right || track[0] == 3. {
        return std::array::from_fn(|a| keys.get(left, a + 1));
    }
    let weight = fraction(keys, left, right, time);
    let inverse = f(1. - weight);
    std::array::from_fn(|a| {
        f(f(keys.get(left, a + 1) * inverse) + f(keys.get(right, a + 1) * weight))
    })
}
fn scalar(keys: &Keys, track: &[f64], time: f64) -> f64 {
    let (left, right) = pair(keys, track[1] as usize, track[2] as usize, time);
    if left == right || track[0] == 3. {
        return keys.get(left, 1);
    }
    let weight = fraction(keys, left, right, time);
    let delta = f(keys.get(right, 1) - keys.get(left, 1));
    let outgoing = keys.get(left, 3);
    let incoming = keys.get(right, 2);
    let mut value = f(f(outgoing + incoming) - f(2. * delta));
    value = f(f(value * weight) + f(f(3. * delta) - f(f(2. * outgoing) + incoming)));
    value = f(f(value * weight) + outgoing);
    f(f(value * weight) + keys.get(left, 1))
}
fn refine(length: f64, correction: f64) -> f64 {
    f(correction
        * f(
            f(f(f(correction * correction) * length) - f(0.95906597)) * f(-0.53251559)
                + f(1.0214351),
        ))
}
fn blend(a: [f64; 4], b: [f64; 4], t: f64) -> [f64; 4] {
    // Preserve the quaternion interpolation polynomial, component order and
    // f32 rounding sites instead of slerp or normalization. All key types,
    // thresholds, controller transitions, matrices and rendered output depend
    // on this expression order.
    let dot = f(f(f(f(b[1] * a[1]) + f(b[0] * a[0])) + f(a[2] * b[2])) + f(a[3] * b[3]));
    let mut curve = f(1. - f(dot * f(0.82279688)));
    curve = f(f(curve * curve) * f(0.58549219));
    let weight = if t > 0.5 {
        let reverse = f(1. - t);
        f(1. - f(f(f(f(f(reverse + reverse) - 3.) * f(curve * reverse)) + 1. + curve) * reverse))
    } else {
        f(f(f(f(f(t + t) - 3.) * f(curve * t)) + 1. + curve) * t)
    };
    let q = std::array::from_fn(|i| f(f(b[i] - a[i]) * weight + a[i]));
    let len = f(f(f(q[0] * q[0] + q[1] * q[1]) + q[2] * q[2]) + q[3] * q[3]);
    let mut correction = f(f(len - f(0.95906597)) * f(-0.53251559) + f(1.0214351));
    if len <= f(0.91521198) {
        correction = refine(len, correction);
        if len <= f(0.6521197) {
            correction = refine(len, correction);
        }
    }
    q.map(|v| f(v * correction))
}
fn axis(angle: f64, index: usize) -> [f64; 4] {
    let half = f(angle * 0.5);
    let mut q = [f(half.cos()), 0., 0., 0.];
    q[index + 1] = f(half.sin());
    q
}
fn multiply(left: [f64; 4], right: [f64; 4]) -> [f64; 4] {
    let [w, x, y, z] = left;
    let [a, b, c, d] = right;
    [
        f(f(f(f(w * a) - f(x * b)) - f(y * c)) - f(z * d)),
        f(f(f(f(w * b) + f(x * a)) + f(y * d)) - f(z * c)),
        f(f(f(f(w * c) - f(x * d)) + f(y * a)) + f(z * b)),
        f(f(f(f(w * d) + f(x * c)) - f(y * b)) + f(z * a)),
    ]
}
fn basis([w, x, y, z]: [f64; 4]) -> [[f64; 3]; 3] {
    [
        [
            f(1. - f(2. * f(f(y * y) + f(z * z)))),
            f(2. * f(f(x * y) - f(w * z))),
            f(2. * f(f(x * z) + f(w * y))),
        ],
        [
            f(2. * f(f(x * y) + f(w * z))),
            f(1. - f(2. * f(f(x * x) + f(z * z)))),
            f(2. * f(f(y * z) - f(w * x))),
        ],
        [
            f(2. * f(f(x * z) - f(w * y))),
            f(2. * f(f(y * z) + f(w * x))),
            f(1. - f(2. * f(f(x * x) + f(y * y)))),
        ],
    ]
}
pub fn evaluate(
    prs: &[f64],
    keys: &Keys,
    state: &mut [f64],
    time: u32,
    fallback: &[f64],
) -> Result<M, i32> {
    evaluate_with_clock(prs, keys, fallback, |start, stop| {
        sample_time(prs, state, time, start, stop, false)
    })
}

#[cfg(feature = "app-world")]
pub(super) fn evaluate_at_age(
    prs: &[f64],
    keys: &Keys,
    age: u32,
    fallback: &[f64],
) -> Result<M, i32> {
    let mut state = [0.; 10];
    state[3] = 1.;
    evaluate_with_clock(prs, keys, fallback, |start, stop| {
        sample_time(prs, &mut state, age, start, stop, true)
    })
}

fn evaluate_with_clock(
    prs: &[f64],
    keys: &Keys,
    fallback: &[f64],
    mut sample: impl FnMut(f64, f64) -> Result<f64, i32>,
) -> Result<M, i32> {
    let position = if prs[3] >= 0. {
        let t = sample(prs[6], prs[7])?;
        vector(keys, &prs[3..8], t)
    } else {
        fallback[..3].try_into().unwrap()
    };
    let rotation = if prs[8] >= 0. {
        let t = sample(prs[11], prs[12])?;
        let q = if prs[8] == 2. {
            let (l, r) = pair(keys, prs[9] as usize, prs[10] as usize, t);
            let a = std::array::from_fn(|i| keys.get(l, i + 1));
            if l == r {
                a
            } else {
                blend(
                    a,
                    std::array::from_fn(|i| keys.get(r, i + 1)),
                    fraction(keys, l, r, t),
                )
            }
        } else {
            let x = scalar(keys, &prs[18..21], t);
            let y = scalar(keys, &prs[21..24], t);
            let z = scalar(keys, &prs[24..27], t);
            multiply(multiply(axis(z, 2), axis(y, 1)), axis(x, 0))
        };
        basis(q)
    } else {
        std::array::from_fn(|row| std::array::from_fn(|col| fallback[3 + row * 3 + col]))
    };
    let scale = if prs[13] >= 0. {
        let t = sample(prs[16], prs[17])?;
        vector(keys, &prs[13..18], t)
    } else {
        fallback[12..15].try_into().unwrap()
    };
    Ok([
        rotation[0][0] * scale[0],
        rotation[1][0] * scale[0],
        rotation[2][0] * scale[0],
        0.,
        rotation[0][1] * scale[1],
        rotation[1][1] * scale[1],
        rotation[2][1] * scale[1],
        0.,
        rotation[0][2] * scale[2],
        rotation[1][2] * scale[2],
        rotation[2][2] * scale[2],
        0.,
        position[0],
        position[1],
        position[2],
        1.,
    ])
}
