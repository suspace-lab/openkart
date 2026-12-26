//! Progress-based drag and steering for speed grids, independent of slipstream.
//! The retained charger curve is not a speed-grid driving input.
#[derive(Debug, PartialEq)]
pub struct CatchUp {
    pub drag: f32,
    pub steering: f32,
    pub charger_duration: Option<f32>,
}

pub fn catch_up(progress: f64, peers: impl IntoIterator<Item = f64>) -> CatchUp {
    let mut result = CatchUp {
        drag: 1.,
        steering: 1.,
        charger_duration: None,
    };
    if !progress.is_finite() || progress < 0. {
        return result;
    }
    let leader = peers
        .into_iter()
        .filter(|x| x.is_finite())
        .fold(progress, f64::max);
    if leader == progress {
        return result;
    }
    let gap = leader as f32 - progress as f32;
    result.drag -= if gap < 300. {
        (gap / 400.).min(0.1)
    } else {
        0.1 + (gap / 16000.).min(0.05)
    };
    result.steering -= (gap / 1000.).min(0.05);
    result.charger_duration = Some(if gap >= 701. {
        1.8
    } else if gap >= 401. {
        1.4
    } else if gap >= 201. {
        1.2
    } else {
        1.
    });
    result
}

#[cfg(test)]
#[test]
fn only_trailing_cars_get_progress_adjustments() {
    let neutral = catch_up(0., []);
    assert_eq!(catch_up(1., [1., 0., f64::NAN, f64::INFINITY]), neutral);
    assert_eq!(catch_up(-1., [10.]), neutral);
    assert_eq!(
        catch_up(10., [30.]),
        CatchUp {
            drag: 0.95,
            steering: 0.98,
            charger_duration: Some(1.)
        }
    );
    assert_eq!(catch_up(10., [309.]).drag, 0.9);
    assert_eq!(catch_up(10., [310.]).drag, 1. - (0.1 + 300. / 16000.));
    for (gap, factor) in [
        (200., 1.),
        (201., 1.2),
        (400., 1.2),
        (401., 1.4),
        (700., 1.4),
        (701., 1.8),
    ] {
        assert_eq!(
            catch_up(10., [gap + 10., 11.]).charger_duration,
            Some(factor)
        );
    }
    assert_eq!(
        catch_up(0., [900.]),
        CatchUp {
            drag: 0.85,
            steering: 0.95,
            charger_duration: Some(1.8)
        }
    );
}
