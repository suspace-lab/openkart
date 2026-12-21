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
        self.prepare_for(kernel, &self.active)
    }
    fn prepare_for<K: Kernel>(&self, kernel: &mut K, active: &[usize]) -> Result<()> {
        kernel.physics(|phase| {
            phase.prepare_event_contacts(active.iter().map(|index| {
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
            e.expire(kernel, time, &mut self.expired)?;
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
    fn expire<K: Kernel>(&self, kernel: &mut K, time: u32, expired: &mut Vec<u32>) -> Result<()> {
        if self.effect {
            let count = kernel.route(|track| track.expire_event(self.id, time, self.duration))?;
            expired.extend(std::iter::repeat_n(self.id, count));
        }
        Ok(())
    }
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

pub(super) fn advance_road<K: Kernel>(
    kernel: &mut K,
    road: &mut Option<(u32, u32)>,
    time: f64,
) -> Result<()> {
    if let Some((id, last)) = road {
        let now = core::number_word(time);
        kernel.update_road(
            *id,
            now.wrapping_sub(if *last == 0 { now } else { *last }),
            false,
        )?;
        *last = now;
    }
    Ok(())
}

/// Shared geometry and lifetimes. Active contact indices are personal and are
/// replaced only after every driver has consumed the previous publication.
#[derive(Clone)]
pub struct GridCourse {
    snapshots: Vec<u32>,
    published: bool,
    road: Option<(u32, u32)>,
    events: Events,
    active: Vec<Vec<usize>>,
    zones: Vec<(super::maps::Item, usize)>,
}

impl GridCourse {
    pub fn take(driver: &mut super::Driver, count: usize) -> Self {
        let events = std::mem::take(&mut driver.track_events);
        let zones = std::mem::take(&mut driver.maps)
            .into_iter()
            .map(|item| (item, 0))
            .collect();
        Self {
            snapshots: driver.obstacle.take().into_iter().collect(),
            published: false,
            road: driver.moving_road.take(),
            active: vec![events.active.clone(); count],
            events,
            zones,
        }
    }

    pub fn bind(&mut self, world: &mut bevy_ecs::world::World) -> Result<()> {
        if let Some(&first) = self.snapshots.first() {
            self.snapshots = dynamic::ecs::grid_snapshots(world, first, self.active.len())?;
        }
        Ok(())
    }
    pub fn capabilities(&self) -> [usize; 4] {
        [
            self.road.is_some() as usize,
            self.events.rows.len(),
            self.zones.len(),
            self.snapshots.len(),
        ]
    }
    pub fn sample<K: Kernel>(&mut self, kernel: &mut K, time: f64) -> Result<()> {
        advance_road(kernel, &mut self.road, time)
    }

    pub fn prepare<K: Kernel>(&self, kernel: &mut K, driver: &mut super::Driver) -> Result<()> {
        driver.shared_course = true;
        driver.obstacle = self.snapshots.get(driver.actor as usize).copied();
        driver.committed = self.published;
        driver.moving_road = None;
        kernel.physics(|phase| {
            phase.configure_environment(self.road.map(|r| r.0), driver.rail_capture);
            Ok(())
        })?;
        self.events
            .prepare_for(kernel, &self.active[driver.actor as usize])
    }

    pub fn publish(
        &mut self,
        kernel: &mut core::KernelParams,
        time: u32,
        before: &[V],
        after: &[V],
    ) -> Result<()> {
        if !self.snapshots.is_empty() {
            if before.len() != self.snapshots.len()
                || after.len() != before.len()
                || kernel
                    .dynamic
                    .prepare_positions(time, self.published as u32, before)
                    < 0
                || kernel.obstacle_update(time) < 0
            {
                return Err("Grid obstacle update failed");
            }
            kernel.dynamic.publish_grid(&self.snapshots, after)?;
            self.published = true;
        }
        // The nearest previous actor determines whether throttling is safe.
        // Do not rearm or advance an animator once per actor.
        for event in &mut self.events.rows {
            event.cached = before.iter().map(|p| p.map(f)).min_by(|a, b| {
                let distance = |p| crate::track::event_distance(event.center, p);
                distance(*a).total_cmp(&distance(*b))
            });
        }
        self.events.slot12(kernel, time)?;
        self.events.expired.clear();
        for contacts in &mut self.active {
            contacts.clear();
        }
        for (index, event) in self.events.rows.iter().enumerate() {
            for (contacts, position) in self.active.iter_mut().zip(after) {
                if contacts.len() < 8
                    && kernel.route(|track| {
                        track.register_event(event.id, event.center, event.radius, position.map(f))
                    })?
                {
                    contacts.push(index);
                }
            }
            event.expire(kernel, time, &mut self.events.expired)?;
        }
        Ok(())
    }
    pub fn expired(&self) -> &[u32] {
        &self.events.expired
    }

    pub fn road_time(&self) -> Option<u32> {
        self.road.map(|(_, time)| time)
    }
    pub fn zone_contact(&self, index: usize) -> Option<(u32, usize)> {
        self.zones
            .get(index)
            .map(|(item, actor)| (item.contact_token, *actor))
    }
    pub fn has_zones(&self) -> bool {
        !self.zones.is_empty()
    }

    /// One temporal pass per item on its last recipient, then a separate
    /// ordered contact pass. Personal mines and water recovery are not admitted.
    pub fn zones<K: Kernel>(
        &mut self,
        kernel: &mut K,
        driver: &mut super::Driver,
        time: f64,
        probe: bool,
    ) -> Result<()> {
        let mut context = super::maps::MapContext {
            kernel,
            events: &mut driver.events,
            affect_basis: &mut driver.affect_basis,
            interaction: &driver.interaction,
        };
        for (item, owner) in &mut self.zones {
            if probe {
                let token = item.contact_token;
                item.slot13(&mut context, time)?;
                if item.contact_token != token {
                    *owner = driver.actor as usize;
                }
            } else if *owner == driver.actor as usize {
                item.slot12(&mut context, time)?;
            }
        }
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
