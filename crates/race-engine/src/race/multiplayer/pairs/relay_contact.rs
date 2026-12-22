//! Legacy swept geometry for explicit collision queries only.
use crate::{
    race_ai::{axis, f, V},
    scenario_ai::{overlap, PairBody},
};
#[derive(Clone, Copy)]
pub(crate) struct Contact {
    pub normal: V,
    pub depth: f64,
}
fn divide(v: V, length: f64) -> V {
    V::new(f(v.x / length), f(v.y / length), f(v.z / length))
}
fn hypot(x: f64, y: f64) -> f64 {
    openkart_simulation::app_runtime::hypot3([x, y, 0.])
}
fn radius(body: &PairBody, normal: V) -> f64 {
    (0..3).fold(0., |sum, i| {
        sum + axis(&body.matrix, i).dot(normal).abs() * body.half[i]
    })
}
pub(crate) fn contact(
    local: &PairBody,
    remote: &PairBody,
    previous: Option<(V, V)>,
) -> Option<Contact> {
    let first = std::array::from_fn::<_, 3, _>(|i| axis(&local.matrix, i));
    let second = std::array::from_fn::<_, 3, _>(|i| axis(&remote.matrix, i));
    let offset = remote
        .position
        .add(second[2])
        .sub(local.position.add(first[2]));
    if let Some((local_start, remote_start)) = previous {
        let start = remote_start.sub(local_start).add(second[2].sub(first[2]));
        let mut axes = Vec::with_capacity(15);
        axes.extend(first);
        axes.extend(second);
        for a in first {
            for b in second {
                axes.push(a.cross(b));
            }
        }
        let (mut entry, mut exit, mut entry_normal) = (0., 1f64, None);
        for axis in axes {
            let length = axis.length();
            if length < 1e-6 {
                continue;
            }
            let normal = divide(axis, length);
            let from = start.dot(normal);
            let delta = offset.dot(normal) - from;
            let extent = radius(local, normal) + radius(remote, normal);
            if delta.abs() < 1e-6 {
                if from.abs() > extent {
                    exit = -1.;
                    break;
                }
                continue;
            }
            let a = (-extent - from) / delta;
            let b = (extent - from) / delta;
            if a.min(b) > entry {
                entry = a.min(b);
                entry_normal = Some(normal.scale(if delta < 0. { 1. } else { -1. }));
            }
            exit = exit.min(a.max(b));
            if entry > exit {
                break;
            }
        }
        if let Some(normal) = entry_normal
            .filter(|normal: &V| entry <= exit && entry <= 1. && exit >= 0. && normal.z.abs() < 0.5)
        {
            let normal = divide(V::new(normal.x, normal.y, 0.), hypot(normal.x, normal.y));
            return Some(Contact {
                normal,
                depth: (radius(local, normal) + radius(remote, normal) - offset.dot(normal))
                    .max(0.),
            });
        }
    }
    if !overlap(local, remote) {
        return None;
    }
    let mut result: Option<Contact> = None;
    for axis in [first[0], first[1], second[0], second[1]] {
        let length = hypot(axis.x, axis.y);
        if length < 1e-6 {
            continue;
        }
        let normal = V::new(axis.x / length, axis.y / length, 0.);
        let projection = offset.dot(normal);
        let depth = radius(local, normal) + radius(remote, normal) - projection.abs();
        if depth < 0. {
            return None;
        }
        if result.is_none_or(|contact| depth < contact.depth) {
            let direction = if projection == 0. {
                if local.velocity.sub(remote.velocity).dot(normal) >= 0. {
                    1.
                } else {
                    -1.
                }
            } else {
                projection.signum()
            };
            result = Some(Contact {
                normal: normal.scale(direction),
                depth,
            });
        }
    }
    result
}
// Explicit sweep queries preserve staged f32 vectors and f64 projection sums.

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    fn vector(v: &Value) -> V {
        V::new(
            v["x"].as_f64().unwrap(),
            v["y"].as_f64().unwrap(),
            v["z"].as_f64().unwrap(),
        )
    }
    fn body(v: &Value) -> PairBody {
        let r = v["rotation"].as_array().unwrap();
        PairBody {
            position: vector(&v["position"]),
            velocity: vector(&v["velocity"]),
            angular: vector(&v["angularVelocity"]),
            mass: v["mass"].as_f64().unwrap(),
            matrix: [
                vector(&r[0]).values(),
                vector(&r[1]).values(),
                vector(&r[2]).values(),
            ]
            .concat()
            .try_into()
            .unwrap(),
            half: [
                f(v["halfWidth"].as_f64().unwrap() * v["scaleX"].as_f64().unwrap()),
                f(v["halfLength"].as_f64().unwrap() * v["scaleY"].as_f64().unwrap()),
                1.,
            ],
        }
    }
    #[test]
    fn matches_frozen_independent_main_contacts() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/relay-contacts.json"
        ))
        .unwrap();
        assert_eq!(fixture["cases"].as_array().unwrap().len(), 82);
        for row in fixture["cases"].as_array().unwrap() {
            let previous = row["previous"].as_object().map(|_| {
                (
                    vector(&row["previous"]["local"]),
                    vector(&row["previous"]["remote"]),
                )
            });
            let actual = contact(&body(&row["local"]), &body(&row["remote"]), previous);
            let expected = &row["expected"];
            assert_eq!(actual.is_some(), !expected.is_null(), "{}", row["name"]);
            if let Some(actual) = actual {
                for (a, b) in actual
                    .normal
                    .values()
                    .into_iter()
                    .zip(vector(&expected["normal"]).values())
                {
                    assert!((a - b).abs() < 1e-6, "{} normal {a}/{b}", row["name"]);
                }
                assert!(
                    (actual.depth - expected["depth"].as_f64().unwrap()).abs() < 1e-8,
                    "{} depth",
                    row["name"]
                );
            }
        }
    }
}
