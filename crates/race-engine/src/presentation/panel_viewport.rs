//! Keep the authored viewport mapping when attachment/scissor clipping removes
//! part of a panel. Only XY clip coordinates change; W and depth stay intact.
pub fn transform(rect: [u32; 4], values: &[f32]) -> Result<[f32; 4], &'static str> {
    if values.len() != 6
        || values.iter().any(|v| !v.is_finite())
        || values[2] <= 0.
        || values[3] <= 0.
        || rect[2] == 0
        || rect[3] == 0
        || values[4] < 0.
        || values[5] > 1.
        || values[4] > values[5]
    {
        return Err("Invalid cropped panel viewport");
    }
    let [x, y, w, h] = rect.map(|v| v as f64);
    let [vx, vy, vw, vh] = std::array::from_fn(|i| values[i] as f64);
    if vx + vw <= x || vy + vh <= y || vx >= x + w || vy >= y + h {
        return Err("Empty cropped panel viewport");
    }
    let result = [
        vw / w,
        vh / h,
        (2. * (vx - x) + vw - w) / w,
        (2. * (vy - y) + vh - h) / h,
    ]
    .map(|v| v as f32);
    if result.iter().any(|v| !v.is_finite()) {
        return Err("Non-finite cropped panel transform");
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cropping_preserves_authored_pixel_coordinates_and_perspective_w() {
        for (viewport, rect) in [
            ([200., -76., 400., 200.], [200, 0, 400, 124]), // Xun charger: below screen
            ([-20., 10., 80., 60.], [0, 10, 60, 60]),
            ([700., 500., 200., 200.], [700, 500, 100, 100]),
            ([10., 20., 100., 80.], [30, 40, 50, 30]), // independent scissor
            ([10., 20., 100., 80.], [10, 20, 100, 80]),
        ] {
            let [sx, sy, tx, ty] = transform(
                rect,
                &[
                    viewport[0],
                    viewport[1],
                    viewport[2],
                    viewport[3],
                    0.25,
                    0.75,
                ],
            )
            .unwrap();
            for ndc in [-1., -0.3, 0., 0.7, 1.] {
                for w in [0.5, 1., 4.] {
                    let clip = ndc * w;
                    let actual_x =
                        rect[0] as f32 + rect[2] as f32 * ((clip * sx + w * tx) / w + 1.) / 2.;
                    let actual_y =
                        rect[1] as f32 + rect[3] as f32 * ((clip * sy + w * ty) / w + 1.) / 2.;
                    assert!(
                        (actual_x - (viewport[0] + viewport[2] * (ndc + 1.) / 2.)).abs() < 0.0001
                    );
                    assert!(
                        (actual_y - (viewport[1] + viewport[3] * (ndc + 1.) / 2.)).abs() < 0.0001
                    );
                }
            }
        }
    }
    #[test]
    fn invalid_scopes_are_rejected() {
        for values in [
            [0., 0., 0., 10., 0., 1.],
            [f32::NAN, 0., 10., 10., 0., 1.],
            [0., 0., 10., 10., 0.8, 0.2],
            [20., 20., 10., 10., 0., 1.],
        ] {
            assert!(transform([0, 0, 10, 10], &values).is_err());
        }
    }
}
