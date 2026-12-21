//! Stateless compatibility queries reuse the native kart solver and OBB policy.
use crate::race_ai::{f, V};
use crate::scenario_ai::PairBody;
use crate::RuntimeErrorExt;
use serde::Deserialize;
use serde_json::{json, Value};
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Body {
    position: V,
    rotation: [V; 3],
    velocity: V,
    angular_velocity: V,
    mass: f64,
    half_width: f64,
    half_length: f64,
    scale_x: f64,
    scale_y: f64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoxShape {
    axes: [V; 3],
    position: V,
    half_size: [f64; 3],
}
fn err(message: impl ToString) -> crate::RuntimeError {
    crate::RuntimeError::message(&message.to_string())
}
fn parse<T: serde::de::DeserializeOwned>(value: &Value) -> Result<T, crate::RuntimeError> {
    serde_json::from_value(value.clone()).map_err(err)
}
fn n(v: &Value, k: &str, default: f64) -> f64 {
    v[k].as_f64().unwrap_or(default)
}
fn transpose(rows: [V; 3]) -> [V; 3] {
    [
        V::new(rows[0].x, rows[1].x, rows[2].x),
        V::new(rows[0].y, rows[1].y, rows[2].y),
        V::new(rows[0].z, rows[1].z, rows[2].z),
    ]
}
fn transform(rows: [V; 3], v: V) -> V {
    V::new(rows[0].dot(v), rows[1].dot(v), rows[2].dot(v))
}
fn multiply(a: [V; 3], b: [V; 3]) -> [V; 3] {
    let columns = transpose(b);
    a.map(|r| V::new(r.dot(columns[0]), r.dot(columns[1]), r.dot(columns[2])))
}
fn divide(v: V, d: f64) -> V {
    V::new(f(v.x / d), f(v.y / d), f(v.z / d))
}
fn inertia(b: &Body, p872: bool) -> [V; 3] {
    let v = f(12. / f(b.mass));
    multiply(
        multiply(
            b.rotation,
            [V::new(v, 0., 0.), V::new(0., v, 0.), V::new(0., 0., v)],
        ),
        if p872 {
            transpose(b.rotation)
        } else {
            b.rotation
        },
    )
}
impl Body {
    fn shape(&self) -> BoxShape {
        let axes = transpose(self.rotation);
        BoxShape {
            axes,
            position: self.position.add(axes[2]),
            half_size: [
                f(self.half_width * self.scale_x),
                f(self.half_length * self.scale_y),
                1.,
            ],
        }
    }
    fn pair(&self) -> PairBody {
        PairBody {
            position: self.position,
            matrix: [
                self.rotation[0].x,
                self.rotation[0].y,
                self.rotation[0].z,
                self.rotation[1].x,
                self.rotation[1].y,
                self.rotation[1].z,
                self.rotation[2].x,
                self.rotation[2].y,
                self.rotation[2].z,
            ],
            velocity: self.velocity,
            angular: self.angular_velocity,
            mass: self.mass,
            half: self.shape().half_size,
        }
    }
    fn radius(&self) -> f64 {
        f(f(f(self.half_width * self.half_width) + f(self.half_length * self.half_length)).sqrt())
    }
}
fn overlap(a: &BoxShape, b: &BoxShape) -> bool {
    crate::race_ai::boxes_overlap(
        a.position,
        &a.axes,
        a.half_size,
        b.position,
        &b.axes,
        b.half_size,
    )
}
pub(crate) fn command(c: &Value) -> Result<Value, crate::RuntimeError> {
    match c["op"].as_str().unwrap_or("") {
        "box" => {
            let b: Body = parse(&c["body"])?;
            let s = b.shape();
            Ok(json!({"axes":s.axes,"position":s.position,"halfSize":s.half_size}))
        }
        "overlap" => Ok(json!(overlap(&parse(&c["first"])?, &parse(&c["second"])?))),
        "inertia" => Ok(json!(inertia(&parse(&c["body"])?, c["p872"] == true))),
        "speed" => Ok(json!(f(parse::<V>(&c["velocity"])?.length() * f(3.6)))),
        "contact" => {
            let a: Body = parse(&c["local"])?;
            let b: Body = parse(&c["remote"])?;
            let previous = if c["previous"].is_object() {
                Some(crate::race_multiplayer::pairs::relay_contact::Sample {
                    local: parse(&c["previous"]["local"])?,
                    remote: parse(&c["previous"]["remote"])?,
                    time: 0,
                    local_revision: 0,
                    remote_revision: None,
                    scales: [1.; 4],
                })
            } else {
                None
            };
            Ok(crate::race_multiplayer::pairs::relay_contact::contact(
                &a.pair(),
                &b.pair(),
                previous.as_ref(),
            )
            .map(|v| json!({"normal":v.normal,"depth":v.depth}))
            .unwrap_or(Value::Null))
        }
        "response" => {
            let a: Body = parse(&c["local"])?;
            let b: Body = parse(&c["remote"])?;
            let normal: Option<V> = if c["normal"].is_object() {
                Some(parse(&c["normal"])?)
            } else {
                None
            };
            if normal.is_none() && !overlap(&a.shape(), &b.shape()) {
                return Ok(Value::Null);
            }
            let ar = a.radius();
            let br = b.radius();
            let center = divide(b.position.scale(ar).add(a.position.scale(br)), f(ar + br));
            let aa = center.sub(a.position);
            let ba = center.sub(b.position);
            let normal = normal.unwrap_or(aa.sub(ba).unit_copy());
            let relative = a
                .velocity
                .add(transform(a.rotation, a.angular_velocity).cross(aa))
                .sub(
                    b.velocity
                        .add(transform(b.rotation, b.angular_velocity).cross(ba)),
                );
            let closing = relative.dot(normal);
            let p872 = c["p872"] == true;
            if (!p872 || c["closingOnly"] == true) && closing <= 0. {
                return Ok(Value::Null);
            }
            let direction = if relative.dot(relative) >= 6.25 {
                relative.unit_copy()
            } else {
                normal
            };
            let ai = inertia(&a, p872);
            let bi = inertia(&b, p872);
            let rotational = f(direction.dot(transform(ai, aa.cross(direction)).cross(aa))
                + direction.dot(transform(bi, ba.cross(direction)).cross(ba)))
            .abs();
            let inverse = f(f(1. / f(a.mass)) + f(1. / f(b.mass)));
            let impulse = -f(f(closing * f(1.4)) / inverse);
            let angular_impulse = -f(f(relative.dot(direction) * f(1.4)) / f(inverse + rotational));
            let mut angular = transform(ai, aa.cross(direction.scale(angular_impulse)))
                .scale(f(if p872 { 0.02 } else { 0.05 }));
            let limit = f(1.570796);
            if !p872 && angular.length() > limit {
                angular = angular.unit_copy().scale(limit)
            }
            let scale = n(c, "distanceScale", 1.);
            let balance = f(n(c, "balance", 1.));
            let fps = n(c, "framerateScale", 1.);
            let linear = divide(normal.scale(impulse), f(a.mass))
                .scale(scale)
                .scale(balance)
                .scale(fps);
            let angular = angular.scale(scale).scale(balance).scale(fps);
            Ok(json!({"linear":linear,"angular":angular,"strength":f(impulse/f(a.mass)).abs()}))
        }
        _ => Err(err("Unknown native collision query")),
    }
}
