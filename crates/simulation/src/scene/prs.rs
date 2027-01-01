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
#[inline]
pub fn uint(value: f64) -> Result<u32, i32> {
    if !value.is_finite() || !(0.0..=4294967296.).contains(&value) {
        Err(-10)
    } else {
        // Round at the wire boundary first. The validated range fits in i64,
        // including 2^32 which must wrap to zero on the final conversion.
        Ok(f(value) as i64 as u32)
    }
}
#[inline]
pub fn word(value: f64) -> u32 {
    // Scene times normally fit within one period. A signed cast truncates
    // toward zero, then narrowing wraps negative offsets modulo 2^32.
    if (-4294967296.0..4294967296.0).contains(&value) {
        return value as i64 as u32;
    }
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
    let epoch = if !authored_age && state[0] == 0. && time != 0 {
        time as f64
    } else {
        state[0]
    };
    let shifted = word(epoch + base[0]);
    let mut elapsed = if time < shifted {
        0
    } else {
        word(time as f64 + base[0] - epoch)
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
    state[0] = epoch;
    state[6] = start;
    state[7] = stop;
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

// Only immutable compact tracks in a sealed scene may share interpolation.
// Keys are compared in full (including tangents, timestamps and signed zeros).
// The authored clocks still run separately for every controller.
#[cfg(feature = "app-world")]
#[derive(Clone, Default)]
pub(super) struct Plan {
    rows: Vec<Channels>,
    rotations: Vec<Option<(u64, crate::kart_basis::Basis)>>,
    scales: Vec<Option<(u64, [f64; 3])>>,
}
#[cfg(feature = "app-world")]
#[derive(Clone, Copy)]
struct Channels {
    position_sorted: bool,
    quaternion_sorted: bool,
    rotation: Option<usize>,
    scale: Option<usize>,
}

#[derive(Default)]
pub(super) struct Samples<'a> {
    position_sorted: bool,
    quaternion_sorted: bool,
    rotation: Option<&'a mut Option<(u64, crate::kart_basis::Basis)>>,
    scale: Option<&'a mut Option<(u64, [f64; 3])>>,
}
#[cfg(feature = "app-world")]
impl Plan {
    pub(super) fn build(rows: &[f64], keys: &Keys) -> Self {
        use std::collections::HashMap;
        let mut plan = Self::default();
        let Keys::Compact(words) = keys else {
            return plan;
        };
        // Avoid building tables for small rigs. Only intern short tracks.
        const SHORT: usize = 32;
        if rows.len() / 32 < 32 {
            return plan;
        }
        // Bound seal time even if many rows reference the same long range.
        let mut remaining = words.len() / 5;
        let mut rotations = HashMap::new();
        let mut scales = HashMap::new();
        for row in rows.as_chunks::<32>().0 {
            let track = |i: usize| {
                let first = row[i + 1] as usize;
                let count = row[i + 2] as usize;
                if row[i] < 0. || count == 0 || count > SHORT {
                    return None;
                }
                let start = first.checked_mul(5)?;
                Some((
                    row[i].to_bits(),
                    words.get(start..start.checked_add(count * 5)?)?,
                ))
            };
            let mut sorted = |i: usize| {
                if row[i] < 0. || row[i + 2] <= SHORT as f64 {
                    return false;
                }
                let first = row[i + 1] as usize;
                let count = row[i + 2] as usize;
                if count > remaining {
                    return false;
                }
                remaining -= count;
                let keys = words.as_chunks::<5>().0;
                keys.get(first..first.saturating_add(count))
                    .is_some_and(|k| k.windows(2).all(|w| w[0][0] <= w[1][0]))
            };
            let rotation = if row[8] == 3. {
                match (track(18), track(21), track(24)) {
                    (Some(x), Some(y), Some(z)) => {
                        Some(*rotations.entry((x, y, z)).or_insert_with(|| {
                            plan.rotations.push(None);
                            plan.rotations.len() - 1
                        }))
                    }
                    _ => None,
                }
            } else {
                None
            };
            let scale = track(13).map(|key| {
                *scales.entry(key).or_insert_with(|| {
                    plan.scales.push(None);
                    plan.scales.len() - 1
                })
            });
            plan.rows.push(Channels {
                position_sorted: sorted(3),
                quaternion_sorted: row[8] == 2. && sorted(8),
                rotation,
                scale,
            });
        }
        plan
    }
    pub(super) fn samples(&mut self, controller: usize) -> Samples<'_> {
        let Some(row) = self.rows.get(controller) else {
            return Samples::default();
        };
        Samples {
            position_sorted: row.position_sorted,
            quaternion_sorted: row.quaternion_sorted,
            rotation: row.rotation.map(|i| &mut self.rotations[i]),
            scale: row.scale.map(|i| &mut self.scales[i]),
        }
    }
}
#[inline]
fn sampled<T: Copy>(
    slot: Option<&mut Option<(u64, T)>>,
    time: f64,
    compute: impl FnOnce() -> T,
) -> T {
    let Some(slot) = slot else { return compute() };
    if let Some((t, v)) = *slot {
        if t == time.to_bits() {
            return v;
        }
    }
    let value = compute();
    *slot = Some((time.to_bits(), value));
    value
}
#[inline]
fn locate(keys: &Keys, first: usize, count: usize, time: f64, sorted: bool) -> (usize, usize) {
    if sorted {
        if let Keys::Compact(words) = keys {
            // Match the strict comparison at exact and duplicate timestamps.
            let tail = &words.as_chunks::<5>().0[first + 1..first + count];
            let left = first + tail.partition_point(|k| time > k[0] as f64);
            return (left, (left + 1).min(first + count - 1));
        }
    }
    pair(keys, first, count, time)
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
fn vector(keys: &Keys, track: &[f64], time: f64, sorted: bool) -> [f64; 3] {
    let (left, right) = locate(keys, track[1] as usize, track[2] as usize, time, sorted);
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
    // Unanimated Euler axes still participate in quaternion composition.
    // Retain the sign of sin(-0) without calling the math library.
    if half == 0. {
        let mut q = [1., 0., 0., 0.];
        q[index + 1] = half;
        return q;
    }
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
#[cfg(test)]
fn evaluate(
    prs: &[f64],
    keys: &Keys,
    state: &mut [f64],
    time: u32,
    fallback: &[f64],
) -> Result<M, i32> {
    evaluate_cached(prs, keys, state, time, fallback, Samples::default())
}
pub(super) fn evaluate_cached(
    prs: &[f64],
    keys: &Keys,
    state: &mut [f64],
    time: u32,
    fallback: &[f64],
    samples: Samples<'_>,
) -> Result<M, i32> {
    // Tracks share cycle transitions, but a later track can still reject the sample.
    let mut pending: [f64; 10] = state[..10].try_into().unwrap();
    // Consecutive channels with identical bounds observe the same epoch,
    // cycle and direction. A different span can flip the shared direction,
    // so only reuse the immediately preceding successful clock sample.
    let mut last = None;
    let matrix = evaluate_samples(prs, keys, fallback, samples, |start, stop| {
        let bounds = (start.to_bits(), stop.to_bits());
        if let Some((previous, t)) = last {
            if bounds == previous {
                return Ok(t);
            }
        }
        let t = sample_time(prs, &mut pending, time, start, stop, false)?;
        last = Some((bounds, t));
        Ok(t)
    })?;
    state[..10].copy_from_slice(&pending);
    Ok(matrix)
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

fn compose_euler([x, y, z]: [f64; 3]) -> crate::kart_basis::Basis {
    crate::kart_basis::basis(multiply(multiply(axis(z, 2), axis(y, 1)), axis(x, 0)))
}

// Evaluate every controller and clock independently. Only the pure conversion
// of already sampled angles to a basis can be shared across animated nodes.
#[cfg(feature = "app-world")]
fn euler_basis(angles: [f64; 3]) -> crate::kart_basis::Basis {
    use std::cell::Cell;
    type Entry = ([u64; 3], crate::kart_basis::Basis);
    thread_local! {
        static CACHE: [Cell<Option<Entry>>; 128] = const { [const { Cell::new(None) }; 128] };
    }
    if !angles.iter().all(|a| a.abs() <= f32::MAX as f64) {
        return compose_euler(angles);
    }
    let key = angles.map(f64::to_bits);
    // The hash only chooses a slot. Compare all bits, including signed zeros.
    let hash = key[0] ^ key[1].rotate_left(11) ^ key[2].rotate_left(22);
    let slot = hash.wrapping_mul(0x9e3779b97f4a7c15) >> 57;
    CACHE.with(|cache| {
        let entry = &cache[slot as usize];
        if let Some((previous, basis)) = entry.get() {
            if previous == key {
                return basis;
            }
        }
        let basis = compose_euler(angles);
        entry.set(Some((key, basis)));
        basis
    })
}

#[cfg(not(feature = "app-world"))]
use compose_euler as euler_basis;

#[cfg(all(test, feature = "app-world"))]
#[test]
fn repeated_euler_angles_keep_exact_basis_bits_after_eviction() {
    let check = |angles: [f64; 3]| {
        let [x, y, z] = angles;
        let original =
            crate::kart_basis::basis(multiply(multiply(axis(z, 2), axis(y, 1)), axis(x, 0)));
        let bits = |basis: crate::kart_basis::Basis| basis.map(|r| r.map(f64::to_bits));
        for _ in 0..2 {
            assert_eq!(bits(euler_basis(angles)), bits(original));
        }
    };
    for i in -512..512 {
        let angle = i as f64 / 37.;
        check([angle, -angle, 0.]);
        check([-0., angle, 1.]);
        check([0., -0., 0.]);
    }
    for angle in [f64::from_bits(1), f32::MAX as f64, f64::INFINITY, f64::NAN] {
        check([angle, 0., 0.]);
    }
}

#[cfg(any(test, feature = "app-world"))]
fn evaluate_with_clock(
    prs: &[f64],
    keys: &Keys,
    fallback: &[f64],
    sample: impl FnMut(f64, f64) -> Result<f64, i32>,
) -> Result<M, i32> {
    evaluate_samples(prs, keys, fallback, Samples::default(), sample)
}
fn evaluate_samples(
    prs: &[f64],
    keys: &Keys,
    fallback: &[f64],
    samples: Samples<'_>,
    mut sample: impl FnMut(f64, f64) -> Result<f64, i32>,
) -> Result<M, i32> {
    let position = if prs[3] >= 0. {
        let t = sample(prs[6], prs[7])?;
        vector(keys, &prs[3..8], t, samples.position_sorted)
    } else {
        fallback[..3].try_into().unwrap()
    };
    let rotation = if prs[8] >= 0. {
        let t = sample(prs[11], prs[12])?;
        if prs[8] == 2. {
            let (l, r) = locate(
                keys,
                prs[9] as usize,
                prs[10] as usize,
                t,
                samples.quaternion_sorted,
            );
            let a = std::array::from_fn(|i| keys.get(l, i + 1));
            let q = if l == r {
                a
            } else {
                blend(
                    a,
                    std::array::from_fn(|i| keys.get(r, i + 1)),
                    fraction(keys, l, r, t),
                )
            };
            crate::kart_basis::basis(q)
        } else {
            sampled(samples.rotation, t, || {
                let x = scalar(keys, &prs[18..21], t);
                let y = scalar(keys, &prs[21..24], t);
                let z = scalar(keys, &prs[24..27], t);
                euler_basis([x, y, z])
            })
        }
    } else {
        std::array::from_fn(|row| std::array::from_fn(|col| fallback[3 + row * 3 + col]))
    };
    let scale = if prs[13] >= 0. {
        let t = sample(prs[16], prs[17])?;
        sampled(samples.scale, t, || vector(keys, &prs[13..18], t, false))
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

#[cfg(test)]
fn at04_check_clock_retry(phase: f64, stop: f64) {
    let initial = [-0., 3., 1., 1., 0., -0., 11., 22., 0., 0.];
    let mut state = initial;
    assert_eq!(
        sample_time(&[phase, 2., 0.], &mut state, 100, 0., stop, false),
        Err(-10)
    );
    assert_eq!(state.map(f64::to_bits), initial.map(f64::to_bits));

    let mut clean = initial;
    let retry = |s: &mut [f64]| sample_time(&[0., 2., 0.], s, 100, 7., 7., false).unwrap();
    assert_eq!(retry(&mut state).to_bits(), retry(&mut clean).to_bits());
    assert_eq!(state.map(f64::to_bits), clean.map(f64::to_bits));
    assert_eq!([state[0], state[6], state[7]], [100., 7., 7.]);
}

#[test]
fn at04_elapsed_overflow_preserves_clock() {
    at04_check_clock_retry(u32::MAX as f64, 10.);
}

#[test]
fn at04_span_overflow_preserves_clock() {
    at04_check_clock_retry(0., 3_000_000_000.);
}

#[test]
fn at04_rotation_overflow_rolls_back_position_clock() {
    for keys in [
        Keys::Wide(vec![0., 1., 0., 0., 0., 0.]),
        Keys::Compact(vec![0, 1f32.to_bits(), 0, 0, 0]),
    ] {
        let mut prs = [0.; 32];
        prs[..3].copy_from_slice(&[0., 2., 1.]);
        prs[3..8].copy_from_slice(&[1., 0., 1., 0., 60.]);
        prs[8..13].copy_from_slice(&[2., 0., 1., 0., 3_000_000_000.]);
        prs[13] = -1.;
        let mut fallback = [0.; 15];
        fallback[12..].fill(1.);
        let initial = [10., 0., 0., 1., 0., -0., 11., 22., 0., 0.];
        let mut state = initial;
        assert_eq!(evaluate(&prs, &keys, &mut state, 100, &fallback), Err(-10));
        assert_eq!(state.map(f64::to_bits), initial.map(f64::to_bits));

        prs[12] = 40.;
        let mut clean = initial;
        let actual = evaluate(&prs, &keys, &mut state, 100, &fallback).unwrap();
        let expected = evaluate(&prs, &keys, &mut clean, 100, &fallback).unwrap();
        assert_eq!(actual.map(f64::to_bits), expected.map(f64::to_bits));
        assert_eq!(&actual[12..15], &[1., 0., 0.]);
        assert_eq!(state.map(f64::to_bits), clean.map(f64::to_bits));
        // Position enters cycle 1, then rotation enters cycle 2 and reverses again.
        assert_eq!(&state[1..3], &[2., 0.]);
        assert_eq!(&state[6..8], &[0., 40.]);
    }
}

#[test]
fn at04_authored_age_and_frozen_time_keep_their_clock_rules() {
    let mut state = [0., 0., 0., 1., 0., -0., 11., 22., 0., 0.];
    let base = [0., 1., 1.];
    assert_eq!(sample_time(&base, &mut state, 23, 0., 10., true), Ok(3.));
    assert_eq!(&state[..3], &[0., 2., 0.]);
    assert_eq!(sample_time(&base, &mut state, 33, 0., 10., true), Ok(7.));
    assert_eq!(&state[..3], &[0., 3., 1.]);
    state[9] = 1.;
    let frozen = state;
    let result = sample_time(&base, &mut state, 100, 1., 2., false).unwrap();
    assert_eq!(result.to_bits(), (-0f64).to_bits());
    assert_eq!(state.map(f64::to_bits), frozen.map(f64::to_bits));
}

#[test]
fn single_rotation_key_preserves_basis_bits_and_column_scaling() {
    let mut prs = [0.; 32];
    prs[3] = -1.;
    prs[8] = 2.;
    prs[10] = 1.;
    prs[13] = -1.;
    let mut fallback = [0.; 15];
    fallback[..3].copy_from_slice(&[-0., 1.25, -3.5]);
    fallback[12..].copy_from_slice(&[0.1, -2., 3.]);

    // Row-major basis values before scaling, including the wide key's f32 rounding sites.
    let identity = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    let non_unit = [[-49., 4., 22.], [20., -39., 20.], [10., 28., -25.]];
    let arbitrary = [
        [0.5f32, -0.04, 0.22],
        [-0.19999999, 0.6, -0.19999999],
        [0.099999994, -0.28, 0.74],
    ];
    for ([w, x, y, z], basis) in [
        ([0.; 4], identity),
        ([1., 0., 0., 0.], identity),
        ([1., 2., 3., 4.], non_unit),
        ([0.1, -0.2, 0.3, -0.4], arbitrary),
    ] {
        let keys = Keys::Wide(vec![0., w, x, y, z, 0.]);
        let actual = evaluate_with_clock(&prs, &keys, &fallback, |_, _| Ok(0.)).unwrap();
        let mut expected = super::math::IDENTITY;
        expected[12..15].copy_from_slice(&fallback[..3]);
        for col in 0..3 {
            for row in 0..3 {
                expected[col * 4 + row] = f64::from(basis[row][col]) * fallback[12 + col];
            }
        }
        assert_eq!(actual.map(f64::to_bits), expected.map(f64::to_bits));
    }
}

#[test]
fn clock_words_preserve_truncation_wrap_and_wire_rounding() {
    let period = 4294967296.0;
    for value in [
        f64::NEG_INFINITY,
        -2. * period,
        -period - 0.5,
        -period,
        -period + 0.5,
        -2.75,
        -0.75,
        -0.,
        0.,
        0.75,
        1.5,
        16777217.,
        period - 1.,
        period - 0.5,
        period,
        period + 0.5,
        f64::MAX,
        f64::INFINITY,
        f64::NAN,
    ] {
        let rem = value.trunc() % period;
        let expected = if rem < 0. { rem + period } else { rem };
        assert_eq!(word(value), expected as u32);
        let rounded = if (0.0..=period).contains(&value) {
            Ok(f(value).trunc() as u64 as u32)
        } else {
            Err(-10)
        };
        assert_eq!(uint(value), rounded);
    }
}

#[test]
fn adjacent_clock_reuse_preserves_matrices_and_transitions() {
    let keys = Keys::Wide(vec![0., 1., 0., 0., 0., 0., 80., 0., 1., 0., 0., 0.]);
    let mut prs = [0.; 32];
    prs[1] = 1.;
    for i in [3, 8, 13] {
        prs[i] = if i == 8 { 2. } else { 1. };
        prs[i + 2] = 2.;
        prs[i + 4] = 80.;
    }
    let fallback = [0.; 15];
    for mode in [0., 1., 2.] {
        prs[2] = mode;
        for rotation_stop in [80., 40., 0.] {
            prs[12] = rotation_stop;
            let mut state = [0.; 10];
            state[3] = 1.;
            for time in [1, 42, 81, 82, 161, 0, 42, u32::MAX] {
                let mut reference = state;
                let expected = evaluate_with_clock(&prs, &keys, &fallback, |start, stop| {
                    sample_time(&prs, &mut reference, time, start, stop, false)
                })
                .unwrap();
                let actual = evaluate(&prs, &keys, &mut state, time, &fallback).unwrap();
                assert_eq!(actual.map(f64::to_bits), expected.map(f64::to_bits));
                assert_eq!(state.map(f64::to_bits), reference.map(f64::to_bits));
            }
        }
    }
}

#[test]
fn zero_euler_axes_preserve_signed_zero() {
    for angle in [0.0_f64, -0., f64::from_bits(1), -f64::from_bits(1)] {
        for i in 0..3 {
            let half = f(angle * 0.5);
            let mut expected = [f(half.cos()), 0., 0., 0.];
            expected[i + 1] = f(half.sin());
            assert_eq!(axis(angle, i).map(f64::to_bits), expected.map(f64::to_bits));
        }
    }
}

#[cfg(all(test, feature = "app-world"))]
#[test]
fn long_tracks_keep_strict_intervals_and_unsorted_fallback() {
    let mut words = Vec::new();
    for i in 0..80 {
        words.extend([i / 2, 1f32.to_bits(), 0, 0, 0]);
    }
    let mut rows = vec![-1.; 32 * 32];
    rows[3..6].copy_from_slice(&[1., 0., 40.]);
    rows[8..11].copy_from_slice(&[2., 40., 40.]);
    let mut keys = Keys::Compact(words);
    let plan = Plan::build(&rows, &keys);
    assert!(plan.rows[0].position_sorted && plan.rows[0].quaternion_sorted);
    for time in [
        -1.,
        0.,
        1.,
        1.25,
        19.,
        20.,
        23.,
        39.,
        40.,
        f64::NAN,
        f64::INFINITY,
    ] {
        for first in [0, 40] {
            assert_eq!(
                locate(&keys, first, 40, time, true),
                pair(&keys, first, 40, time)
            );
        }
    }
    if let Keys::Compact(words) = &mut keys {
        words[50] = 99;
    }
    let plan = Plan::build(&rows, &keys);
    assert!(!plan.rows[0].position_sorted);
    assert!(plan.rows[0].quaternion_sorted);
}

#[cfg(all(test, feature = "app-world"))]
#[test]
fn repeated_channels_share_only_identical_keys_and_sample_times() {
    let mut row = [0.; 32];
    row[1] = 1.;
    row[2] = 1.;
    row[3] = -1.;
    row[8] = 3.;
    row[12] = 10.;
    row[13..18].copy_from_slice(&[1., 0., 2., 0., 10.]);
    for i in [18, 21, 24] {
        row[i..i + 3].copy_from_slice(&[0., 0., 2.]);
    }
    let mut rows = row.repeat(32);
    let mut words = vec![0, 0, 0, 0, 0, 10, 1f32.to_bits(), 0, 0, 0].repeat(3);
    words[21] = (-0f32).to_bits();
    for i in [14, 19, 22, 25] {
        rows[32 + i] = 2.;
        rows[64 + i] = 4.;
    }
    rows[32] = 2.;
    rows[96 + 13] = 3.;
    let keys = Keys::Compact(words);
    let mut plan = Plan::build(&rows, &keys);
    assert_eq!(plan.rotations.len(), 2);
    assert_eq!(plan.scales.len(), 3);
    let mut states = [[0.; 10]; 4];
    for state in &mut states {
        state[3] = 1.;
    }
    for time in [1, 5, 10, 11, 13, 25, 25, 1, 0, u32::MAX] {
        for (i, state) in states.iter_mut().enumerate() {
            let r = &rows[32 * i..32 * i + 32];
            let mut expected = *state;
            let a = evaluate(r, &keys, &mut expected, time, &[0.; 15]);
            let b = evaluate_cached(r, &keys, state, time, &[0.; 15], plan.samples(i));
            assert_eq!(
                a.map(|m| m.map(f64::to_bits)),
                b.map(|m| m.map(f64::to_bits))
            );
            assert_eq!(expected.map(f64::to_bits), state.map(f64::to_bits));
        }
    }
}

#[cfg(all(test, feature = "app-world"))]
#[test]
fn scene_key_or_descriptor_write_discards_interpolation_plan() {
    let mut scene = super::allocate_scene([1, 0, 32, 2, 0], true, |_| true).unwrap();
    scene.meta[0] = -1;
    for row in scene.prs.chunks_exact_mut(32) {
        row[3] = -1.;
        row[8] = -1.;
        row[13..18].copy_from_slice(&[1., 0., 2., 0., 10.]);
    }
    for kind in [13, 14] {
        assert_eq!(super::seal(&mut scene), 0);
        assert_eq!(scene.prs_plan.scales.len(), 1);
        scene.exchange(kind, 0, 1, Some(&[1.])).unwrap();
        assert!(scene.prs_plan.rows.is_empty());
        assert!(scene.prs_plan.scales.is_empty());
    }
}
