//! Ordered rewind ribbon. The host supplies world anchors in Number precision.
use super::{submit::numbers, MAX_BYTES, STRIDE};
use std::borrow::Cow;

pub(super) const DRAW: u32 = 22;
const MAX_POINTS: usize = 502;
const SEGMENT_VERTICES: usize = 6;
pub(super) const MAX_VERTICES: usize = (MAX_POINTS - 1) * SEGMENT_VERTICES;

pub(super) fn sample_words(points: usize) -> Option<usize> {
    (2..=MAX_POINTS).contains(&points).then(|| 3 + points * 3)
}

use crate::number_math::{hypot, tan as tangent};

fn append_vertices(sample: &[f64], out: &mut Vec<f32>) -> Result<(), String> {
    let [camera_y, fov, height] = sample[..3].try_into().unwrap();
    if sample.iter().any(|value| !value.is_finite()) || fov <= 0. || fov >= 180. || height <= 0. {
        return Err("Invalid rewind path sample".into());
    }
    // PARITY-LOCK(rewind-path-number): use the original host Math.hypot/tan and
    // f64 expression order on host. Only the submitted vertex is rounded to f32.
    let slope = tangent((fov * std::f64::consts::PI) / 360.);
    let points = &sample[3..];
    for start in (0..points.len() - 3).step_by(3) {
        let a = &points[start..start + 3];
        let b = &points[start + 3..start + 6];
        let dx = b[0] - a[0];
        let dz = b[2] - a[2];
        let length = hypot(dx, dz);
        if length == 0. {
            continue;
        }
        let thickness = ((camera_y - (a[1] + b[1]) / 2.) * slope) / height;
        let nx = (-dz / length) * thickness;
        let nz = (dx / length) * thickness;
        for (point, side) in [(a, 1.), (b, 1.), (a, -1.), (a, -1.), (b, 1.), (b, -1.)] {
            let vertex = [
                (point[0] + nx * side) as f32,
                point[1] as f32,
                (point[2] + nz * side) as f32,
            ];
            if vertex.iter().any(|value| !value.is_finite()) {
                return Err("Nonfinite rewind path vertices".into());
            }
            out.extend(vertex);
        }
    }
    Ok(())
}

pub(super) fn lower(
    mut draw: [u32; STRIDE],
    semantics: &[u8],
    floats: &mut Cow<'_, [f32]>,
    rows: &mut Vec<[u32; STRIDE]>,
) -> Result<(), String> {
    let points = draw[36] as usize;
    let words = sample_words(points).ok_or("Rewind path exceeds the bounded practice history")?;
    if draw[4] != 0
        || draw[5] != 0
        || draw[37..].iter().any(|&value| value != 0)
        || floats.len() + (points - 1) * SEGMENT_VERTICES * 3 > MAX_BYTES / 4
    {
        return Err("Invalid rewind path draw range".into());
    }
    let sample = numbers(semantics, draw[35], words)?;
    let offset = floats.len();
    append_vertices(&sample, floats.to_mut())?;
    let length = floats.len() - offset;
    if length == 0 {
        return Ok(());
    }
    let mut update = [0; STRIDE];
    update[..4].copy_from_slice(&[8, draw[3], offset as u32, length as u32]);
    draw[0] = 15;
    draw[5] = (length / 3) as u32;
    draw[35..].fill(0);
    rows.extend([update, draw]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewind_paths_keep_original_vertices_and_ordered_independent_prefixes() {
        let mut semantic = vec![];
        for height in [100., 200.] {
            for value in [100_f64, 90., height, 0., 0., 0., 10., 0., 0.] {
                semantic.extend(value.to_le_bytes());
            }
        }
        let mut row = [0; STRIDE];
        row[0] = DRAW;
        row[3] = 17;
        row[36] = 2;
        let mut floats = Cow::Borrowed(&[0., 1.][..]);
        let mut rows = vec![];
        lower(row, &semantic, &mut floats, &mut rows).unwrap();
        row[35] = 9 * 8;
        lower(row, &semantic, &mut floats, &mut rows).unwrap();
        assert_eq!(&rows[0][..4], &[8, 17, 2, 18]);
        assert_eq!(&rows[2][..4], &[8, 17, 20, 18]);
        assert_eq!(
            [rows[1][0], rows[1][5], rows[3][0], rows[3][5]],
            [15, 6, 15, 6]
        );
        assert_eq!(
            &floats[2..20],
            &[0., 0., 1., 10., 0., 1., 0., 0., -1., 0., 0., -1., 10., 0., 1., 10., 0., -1.]
        );
        assert_eq!(
            &floats[20..],
            &[0., 0., 0.5, 10., 0., 0.5, 0., 0., -0.5, 0., 0., -0.5, 10., 0., 0.5, 10., 0., -0.5]
        );
    }
}
