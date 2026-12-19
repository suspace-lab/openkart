//! Authored mirror / rewind / item-cut panel projection. The source camera's
//! world matrix is read from the existing core Scene; no host matrix writer.
//! Keep the legacy f32 expression order (including the unrounded half-degree
//! constant) distinct from ClassicAction's fixed 4:3 projection.

type Result<T> = std::result::Result<T, &'static str>;
fn f(value: f64) -> f64 {
    value as f32 as f64
}

pub(crate) fn half_angle(field_of_view: f64) -> f64 {
    f(field_of_view * 0.008726639673113823)
}

/// `tangent` is supplied by the existing V8 Math.tan boundary. Keeping that
/// operation separate also lets CPU contracts use an independent host oracle.
pub(crate) fn mirror(
    matrix: &[f64],
    values: &[f64],
    tangent: f64,
) -> Result<([f64; 12], [f64; 16])> {
    if matrix.len() != 16
        || matrix.iter().any(|v| !v.is_finite())
        || values.len() < 6
        || values[..6].iter().any(|v| !v.is_finite())
        || values[0] != 1.
        || !(0. ..180.).contains(&values[1])
        || values[1] == 0.
        || values[2] <= 0.
        || values[3] <= values[2]
        || values[4..6].iter().any(|v| *v <= 0. || *v > 4096.)
        || !tangent.is_finite()
        || tangent <= 0.
    {
        return Err("Invalid authored mirror camera");
    }
    let translation = |offset: usize| {
        f(
            f(f(matrix[offset] * matrix[12]) + f(matrix[offset + 1] * matrix[13]))
                + f(matrix[offset + 2] * matrix[14]),
        )
    };
    let width = f(f(tangent) * f(323.22100830078125));
    let height = f(width * f(f(values[5]) / f(values[4])));
    let depth = f(values[3] - values[2]);
    if !(width > 0. && height > 0. && depth > 0.) {
        return Err("Invalid authored mirror projection extent");
    }
    Ok((
        [
            -matrix[0],
            -matrix[1],
            -matrix[2],
            translation(0),
            matrix[8],
            matrix[9],
            matrix[10],
            -translation(8),
            -matrix[4],
            -matrix[5],
            -matrix[6],
            translation(4),
        ],
        [
            f(2. / width),
            0.,
            0.,
            0.,
            0.,
            f(2. / height),
            0.,
            0.,
            0.,
            0.,
            f(1. / depth),
            f(values[2] / f(values[2] - values[3])),
            0.,
            0.,
            0.,
            1.,
        ],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Sample {
        name: String,
        matrix: Vec<f64>,
        values: Vec<f64>,
        half_angle: f64,
        tangent: f64,
        view: Vec<f64>,
        projection: Vec<f64>,
    }
    #[derive(Deserialize)]
    struct Fixture {
        samples: Vec<Sample>,
    }

    #[test]
    fn mirror_preserves_independent_legacy_camera_oracle() {
        let fixture: Fixture = serde_json::from_str(include_str!(
            "../../tests/fixtures/native-mirror-camera.json"
        ))
        .unwrap();
        for sample in fixture.samples {
            assert_eq!(
                half_angle(sample.values[1]),
                sample.half_angle,
                "{} angle",
                sample.name
            );
            let (view, projection) =
                mirror(&sample.matrix, &sample.values, sample.tangent).unwrap();
            assert_eq!(view.as_slice(), sample.view, "{} view", sample.name);
            assert_eq!(
                projection.as_slice(),
                sample.projection,
                "{} projection",
                sample.name
            );
            // The view keeps unrounded authored axes and signed-zero negation.
            assert_eq!(
                view[0].to_bits(),
                (-sample.matrix[0]).to_bits(),
                "{} axis",
                sample.name
            );
        }
    }

    #[test]
    fn invalid_camera_or_resize_never_publishes_a_projection() {
        let matrix = [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ];
        let valid = [1., 45., 1., 100., 800., 600.];
        for (index, value) in [
            (0, 0.),
            (1, 0.),
            (1, 180.),
            (2, 0.),
            (3, 1.),
            (4, 0.),
            (4, 4097.),
            (5, -1.),
            (5, f64::NAN),
        ] {
            let mut values = valid;
            values[index] = value;
            assert!(mirror(&matrix, &values, 0.5).is_err());
        }
        assert!(mirror(&matrix[..15], &valid, 0.5).is_err());
        let mut nonfinite = matrix;
        nonfinite[3] = f64::INFINITY;
        assert!(mirror(&nonfinite, &valid, 0.5).is_err());
        assert!(mirror(&matrix, &valid, f64::NAN).is_err());
    }
}
