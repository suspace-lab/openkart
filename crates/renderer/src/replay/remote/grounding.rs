//! Display-only road constraint; main's guards and Number arithmetic.
use openkart_simulation::app_runtime::{self as core, physics::PresentationHit};
type V = [f64; 3];
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    pub position: V,
    pub right: V,
    pub forward: V,
    pub up: V,
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(v: V) -> Option<V> {
    let n = core::hypot3(v);
    (n > 1e-6).then(|| v.map(|x| x / n))
}
pub(super) fn constrain<E>(
    shown: Pose,
    anchor: V,
    velocity: V,
    half_width: f64,
    half_length: f64,
    max_correction: f64,
    ray: &mut impl FnMut(V, V) -> Result<Option<PresentationHit>, E>,
) -> Result<Pose, E> {
    let mut floor = |x: f64, z: f64, y: f64| -> Result<Option<PresentationHit>, E> {
        Ok(ray([x, y + 0.35, z], [0., -1., 0.])?
            .filter(|h| !h.obstacle && h.normal[1] >= 0.65 && core::hypot3(h.velocity) < 0.01))
    };
    let Some(base) = floor(anchor[0], anchor[2], anchor[1])? else {
        return Ok(shown);
    };
    if (anchor[1] - base.point[1]).abs() > 0.2 || dot(velocity, base.normal) > 1. {
        return Ok(shown);
    }
    let plane = |x: f64, z: f64| {
        base.point[1]
            - (base.normal[0] * (x - base.point[0]) + base.normal[2] * (z - base.point[2]))
                / base.normal[1]
    };
    let Some(ground) = floor(
        shown.position[0],
        shown.position[2],
        shown.position[1].max(plane(shown.position[0], shown.position[2])),
    )?
    else {
        return Ok(shown);
    };
    if (ground.point[1] - plane(shown.position[0], shown.position[2])).abs() > 0.65
        || (ground.point[1] - shown.position[1]).abs() > max_correction
        || shown.position[1] - ground.point[1] > 0.2
    {
        return Ok(shown);
    }
    for (side, front) in [(1., 1.), (-1., 1.), (1., -1.), (-1., -1.)] {
        let x = shown.position[0]
            + shown.right[0] * half_width * side
            + shown.forward[0] * half_length * front;
        let z = shown.position[2]
            + shown.right[2] * half_width * side
            + shown.forward[2] * half_length * front;
        if let Some(hit) = floor(x, z, plane(x, z))? {
            if (hit.point[1] - plane(x, z)).abs() > 0.65 {
                return Ok(shown);
            }
        }
    }
    let Some(forward) = unit([
        shown.forward[0],
        -(ground.normal[0] * shown.forward[0] + ground.normal[2] * shown.forward[2])
            / ground.normal[1],
        shown.forward[2],
    ]) else {
        return Ok(shown);
    };
    let Some(right) = unit(cross(ground.normal, forward)) else {
        return Ok(shown);
    };
    Ok(Pose {
        position: [shown.position[0], ground.point[1], shown.position[2]],
        forward,
        right,
        up: unit(ground.normal).unwrap(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(serde::Deserialize)]
    struct Row {
        kind: String,
        shown: InputPose,
        anchor: V,
        velocity: V,
        calls: Vec<Call>,
        expected: InputPose,
    }
    #[derive(serde::Deserialize)]
    struct InputPose {
        position: V,
        right: V,
        forward: V,
        up: V,
    }
    impl From<InputPose> for Pose {
        fn from(p: InputPose) -> Pose {
            Pose {
                position: p.position,
                right: p.right,
                forward: p.forward,
                up: p.up,
            }
        }
    }
    #[derive(serde::Deserialize)]
    struct Call {
        origin: V,
        direction: V,
        hit: Option<Hit>,
    }
    #[derive(serde::Deserialize)]
    struct Hit {
        point: V,
        normal: V,
        velocity: V,
        obstacle: bool,
    }
    #[test]
    fn independent_main_floor_queries_and_guard_results() {
        let rows: Vec<Row> = serde_json::from_str(include_str!(
            "../../../tests/fixtures/remote-grounding-main.json"
        ))
        .unwrap();
        for row in rows {
            let mut cursor = 0;
            let result = constrain(
                row.shown.into(),
                row.anchor,
                row.velocity,
                1.,
                2.,
                2.,
                &mut |origin, direction| -> Result<_, ()> {
                    let call = &row.calls[cursor];
                    assert_eq!(origin, call.origin, "{} query {}", row.kind, cursor);
                    assert_eq!(direction, call.direction);
                    cursor += 1;
                    Ok(call.hit.as_ref().map(|h| PresentationHit {
                        point: h.point,
                        normal: h.normal,
                        velocity: h.velocity,
                        obstacle: h.obstacle,
                    }))
                },
            )
            .unwrap();
            assert_eq!(cursor, row.calls.len());
            assert_eq!(result, Pose::from(row.expected), "{}", row.kind);
        }
    }
}
