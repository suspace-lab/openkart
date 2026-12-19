//! Existing EventAnimator source and previous-frame event collision snapshot.
//! Frozen local geometry and model points sample the same native scene owner.
use crate::kart::substep::EventContact;
use crate::track::native::EventProbe;
use crate::{app_runtime as core, cross, dot, dynamic, f, sub, V};
use core::Kernel;
use serde_json::Value;
type Result<T> = core::Result<T>;
#[derive(Clone)]
struct Binding {
    node: u32,
    a: V,
    b: V,
    c: V,
    normal: V,
    motion: V,
    previous: Option<V>,
}
#[derive(Clone)]
struct Point {
    node: u32,
    position: V,
}
#[derive(Clone)]
struct Event {
    id: u32,
    scene: u32,
    last: u32,
    center: V,
    radius: f64,
    cached: Option<V>,
    bindings: Vec<Binding>,
    points: Vec<Point>,
    duration: f64,
    effect: bool,
    initial_anchor: Option<u32>,
}
#[derive(Clone, Default)]
pub(super) struct Events {
    rows: Vec<Event>,
    active: Vec<usize>,
    pending: Vec<usize>,
    pub expired: Vec<u32>,
}
fn number(v: &Value, key: &str) -> Result<f64> {
    v[key]
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or("Missing finite native event field")
}
fn word(v: &Value, key: &str) -> Result<u32> {
    let n = number(v, key)?;
    if n < 0. || n.fract() != 0. || n > u32::MAX as f64 {
        return Err("Invalid native event ID");
    }
    Ok(n as u32)
}
fn vector(v: &Value) -> Result<V> {
    let a: V = serde_json::from_value(v.clone()).map_err(|_| "Invalid native event vector")?;
    if a.iter().any(|n| !n.is_finite()) {
        return Err("Invalid native event vector");
    }
    Ok(a)
}
fn minimum(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else if b < a {
        b
    } else if a == 0. && (a.is_sign_negative() || b.is_sign_negative()) {
        -0.
    } else {
        a
    }
}
fn maximum(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else if b > a {
        b
    } else if a == 0. && (!a.is_sign_negative() || !b.is_sign_negative()) {
        0.
    } else {
        a
    }
}
fn matrix<K: Kernel>(kernel: &mut K, scene: u32, node: u32) -> Result<[f64; 16]> {
    kernel
        .scene_client_matrix(scene, node)
        .ok_or("Native event has no previous-render scene matrix")
}
impl Events {
    pub fn configure<K: Kernel>(kernel: &mut K, v: &Value) -> Result<Self> {
        let Some(rows) = v.as_array() else {
            return if v.is_null() {
                Ok(Self::default())
            } else {
                Err("Invalid event capability list")
            };
        };
        if rows.len() > 512 {
            return Err("Native event capacity exceeded");
        }
        let mut out = Self::default();
        let mut points = 0;
        for row in rows {
            let id = word(row, "event")?;
            if out.rows.iter().any(|e| e.id == id) {
                return Err("Duplicate native event owner");
            }
            let scene = word(row, "scene")?;
            matrix(kernel, scene, word(row, "root")?)?;
            let bindings = row["bindings"]
                .as_array()
                .ok_or("Missing native event bindings")?
                .iter()
                .map(|b| {
                    Ok(Binding {
                        node: word(b, "node")?,
                        a: vector(&b["localA"])?,
                        b: vector(&b["localB"])?,
                        c: vector(&b["localC"])?,
                        normal: vector(&b["normal"])?,
                        motion: vector(&b["motion"])?,
                        previous: if b["previousCenter"].is_null() {
                            None
                        } else {
                            Some(vector(&b["previousCenter"])?)
                        },
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            if bindings.len() > 1_000_000 {
                return Err("Native event triangle capacity exceeded");
            }
            let model = row["modelPoints"]
                .as_array()
                .ok_or("Missing complete event model points")?
                .iter()
                .map(|p| {
                    Ok(Point {
                        node: word(p, "node")?,
                        position: vector(&p["position"])?,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            points += model.len();
            if points > 1_000_000 {
                return Err("Native event model-point capacity exceeded");
            }
            let duration = row["effectTickMs"].as_f64().unwrap_or(0.);
            if !duration.is_finite() || duration < 0. {
                return Err("Invalid event effect lifetime");
            }
            kernel.route(|track| track.validate_event(id))?;
            if row["active"].as_bool().unwrap_or(false) {
                if out.active.len() >= 8 {
                    return Err("Native active event capacity exceeded");
                }
                out.active.push(out.rows.len());
            }
            out.rows.push(Event {
                id,
                scene,
                last: word(row, "lastUpdateMs")?,
                center: vector(&row["center"])?,
                radius: number(row, "radius")?,
                cached: if row["cachedPosition"].is_null() {
                    None
                } else {
                    Some(vector(&row["cachedPosition"])?)
                },
                bindings,
                points: model,
                duration,
                effect: row["hasEffect"].as_bool().unwrap_or(false),
                initial_anchor: row["rearmAnchorInitial"].as_f64().map(core::number_word),
            });
        }
        Ok(out)
    }
    pub fn prepare<K: Kernel>(&self, kernel: &mut K) -> Result<()> {
        kernel.physics(|phase| {
            phase.prepare_event_contacts(self.active.iter().map(|index| {
                let event = &self.rows[*index];
                EventContact {
                    id: event.id,
                    duration: event.duration,
                    has_effect: event.effect,
                }
            }))
        })
    }
    pub fn slot12<K: Kernel>(&mut self, kernel: &mut K, time: u32) -> Result<()> {
        for e in &mut self.rows {
            let probe = EventProbe {
                time,
                geometry_tick: e.last,
                center: e.center,
                radius: e.radius,
                cached_position: e.cached,
            };
            if !kernel.route(|track| track.refresh_event(e.id, probe))? {
                continue;
            }
            e.update(kernel, time)?;
        }
        Ok(())
    }
    pub fn register<K: Kernel>(&mut self, kernel: &mut K, position: V, time: u32) -> Result<()> {
        self.pending.clear();
        for (index, e) in self.rows.iter_mut().enumerate() {
            let cached = position.map(f);
            e.cached = Some(cached);
            let hit =
                kernel.route(|track| track.register_event(e.id, e.center, e.radius, cached))?;
            if hit && self.pending.len() < 8 {
                self.pending.push(index);
            }
            if e.effect {
                let expired = kernel.route(|track| track.expire_event(e.id, time, e.duration))?;
                self.expired.extend(std::iter::repeat_n(e.id, expired));
            }
        }
        Ok(())
    }
    pub fn commit(&mut self) {
        self.active.clone_from(&self.pending);
    }
    pub fn reset<K: Kernel>(&mut self, kernel: &mut K) -> Result<()> {
        self.active.clear();
        self.pending.clear();
        self.expired.clear();
        for e in &mut self.rows {
            kernel.route(|track| track.reset_event(e.id, e.initial_anchor))?;
            e.last = 0;
            e.center = [0.; 3];
            e.radius = 0.;
            e.cached = None;
            for b in &mut e.bindings {
                b.normal = [0.; 3];
                b.motion = [0.; 3];
                b.previous = None;
            }
        }
        self.prepare(kernel)
    }
}
impl Event {
    fn update<K: Kernel>(&mut self, kernel: &mut K, time: u32) -> Result<()> {
        let elapsed = time.wrapping_sub(if self.last == 0 { time } else { self.last });
        let mut geometry = Vec::with_capacity(self.bindings.len() * 9);
        let mut sum = [0.; 3];
        for b in &mut self.bindings {
            let m = matrix(kernel, self.scene, b.node)?;
            let a = dynamic::point(b.a, &m);
            let c = dynamic::point(b.c, &m);
            let d = dynamic::point(b.b, &m);
            let mut triangle = a.to_vec();
            triangle.extend(d);
            triangle.extend(c);
            let center = dynamic::centroid(&triangle);
            for axis in 0..3 {
                sum[axis] = f(sum[axis] + center[axis]);
            }
            let normal = cross(sub(d, a), sub(c, a));
            let norm = dot(normal, normal);
            if norm > 0. {
                let length = f(norm.sqrt());
                b.normal = normal.map(|n| f(n / length));
            }
            if elapsed != 0 {
                if let Some(previous) = b.previous {
                    for axis in 0..3 {
                        b.motion[axis] =
                            f(f(f(center[axis] - previous[axis]) * f(1000.)) / f(elapsed as f64));
                    }
                }
            }
            b.previous = Some(center);
            geometry.extend(triangle);
        }
        self.center = if self.bindings.is_empty() {
            [0.; 3]
        } else {
            sum.map(|n| f(n / f(self.bindings.len() as f64)))
        };
        let mut bounds: Option<(V, V)> = None;
        for p in &self.points {
            let world = dynamic::point(p.position, &matrix(kernel, self.scene, p.node)?);
            if let Some((low, high)) = &mut bounds {
                for axis in 0..3 {
                    low[axis] = minimum(low[axis], world[axis]);
                    high[axis] = maximum(high[axis], world[axis]);
                }
            } else {
                bounds = Some((world, world));
            }
        }
        self.radius = bounds.map_or(0., |(low, high)| {
            let diff = std::array::from_fn::<_, 3, _>(|i| f(high[i] - low[i]));
            let length = f(f(diff[0] * diff[0]) + f(f(diff[1] * diff[1]) + f(diff[2] * diff[2])));
            f(f(length.sqrt()) * f(0.5))
        });
        kernel.route(|track| {
            track.publish_event_geometry(self.id, &geometry, self.bindings.len() as u32)
        })?;
        self.last = time;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Events;
    use crate::app_runtime::LegacyKernel;

    #[test]
    fn reset_clears_active_pending_and_expired_event_state() {
        let mut world = bevy_ecs::world::World::new();
        crate::app_runtime::in_world(&mut world, || {
            let mut events = Events {
                active: vec![0],
                pending: vec![1],
                expired: vec![7],
                ..Events::default()
            };
            events.reset(&mut LegacyKernel).unwrap();
            assert!(events.active.is_empty());
            assert!(events.pending.is_empty());
            assert!(events.expired.is_empty());
        });
    }
}
// Deferred optimization (event-source-borrow): retain ordered native scene reads, all model
// points, and f32 center/radius/motion math. Deduplicated matrices/SIMD
// are not yet measured; require initial/degenerate/scaled points, unsigned throttle,
// effect/registration order and independent CPU/GPU A/B before substituting.
