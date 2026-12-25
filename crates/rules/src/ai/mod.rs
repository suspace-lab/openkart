//! Shared path driving, road queries and actor storage for scenario karts.
mod environment;
mod path;
pub(crate) use environment::Environment;
use openkart_replay::ghost::inferred_presentation_steer;
use openkart_simulation::app_runtime as core;
use path::*;
pub use path::{boxes_overlap, resolve};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub mod storage;
type Result<T, E = &'static str> = std::result::Result<T, E>;
pub fn f(v: f64) -> f64 {
    v as f32 as f64
}
#[derive(Clone, Copy, Default, Debug, Deserialize, Serialize, PartialEq)]
pub struct V {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}
impl V {
    pub fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }
    pub fn read(v: &[f64]) -> Self {
        Self::new(v[0], v[1], v[2])
    }
    pub fn values(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }
    pub fn add(self, b: Self) -> Self {
        Self::new(f(self.x + b.x), f(self.y + b.y), f(self.z + b.z))
    }
    pub fn sub(self, b: Self) -> Self {
        Self::new(f(self.x - b.x), f(self.y - b.y), f(self.z - b.z))
    }
    pub fn scale(self, b: f64) -> Self {
        Self::new(f(self.x * b), f(self.y * b), f(self.z * b))
    }
    pub fn dot(self, b: Self) -> f64 {
        f(f(f(self.x * b.x) + f(self.y * b.y)) + f(self.z * b.z))
    }
    pub fn cross(self, b: Self) -> Self {
        Self::new(
            f(f(self.y * b.z) - f(self.z * b.y)),
            f(f(self.z * b.x) - f(self.x * b.z)),
            f(f(self.x * b.y) - f(self.y * b.x)),
        )
    }
    pub fn length(self) -> f64 {
        f(self.dot(self).sqrt())
    }
    pub fn unit(self) -> Self {
        let n = self.length();
        if n == 0. {
            self
        } else {
            Self::new(f(self.x / n), f(self.y / n), f(self.z / n))
        }
    }
    pub fn unit_copy(self) -> Self {
        if self.length() == 0. {
            Self::new(1., 1., 1.)
        } else {
            self.unit()
        }
    }
    pub fn zero(self) -> bool {
        self.x == 0. && self.y == 0. && self.z == 0.
    }
    pub fn ai(self) -> Self {
        Self::new(self.x, f(-self.z), self.y)
    }
    pub fn course(self) -> Self {
        Self::new(self.x, self.z, f(-self.y))
    }
}
const INITIAL_SLOPE_FACTOR: f64 = 6.;
const UP: V = V {
    x: 0.,
    y: 0.,
    z: 1.,
};
pub fn axis(m: &[f64; 9], i: usize) -> V {
    V::new(m[i], m[i + 3], m[i + 6])
}
pub fn basis(right: V, backward: V, up: V) -> [f64; 9] {
    [
        right.x, backward.x, up.x, right.y, backward.y, up.y, right.z, backward.z, up.z,
    ]
}
#[derive(Clone, Deserialize, Serialize)]
pub struct Point {
    pub position: V,
    pub direction: V,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Path {
    pub points: Vec<Point>,
    pub lap_markers: Vec<usize>,
}
#[derive(Clone, PartialEq)]
pub struct State {
    pub position: V,
    pub previous_position: V,
    pub matrix: [f64; 9],
    pub up: V,
    pub velocity: V,
    pub direction: V,
    pub path_index: usize,
    pub speed: f64,
    pub grounded: bool,
    pub corner_factor: f64,
    pub steering: f64,
    pub lateral_decay: f64,
    pub force_stop: bool,
    pub turn: u32,
    pub left: bool,
    pub turn_started_at: u32,
    pub turning: bool,
    pub turn_offset: f64,
    pub status: u32,
    pub surface_deadline: u32,
    pub surface_factor: f64,
    pub slope_accumulator: f64,
    pub acceleration_eased_factor: f64,
}
/// Decode bounded metadata separately from immutable numeric route storage.
pub fn decode_paths(value: &mut Value, words: &[f64]) -> Result<Vec<Path>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct PackedPath {
        point_count: usize,
        lap_markers: Vec<usize>,
    }
    if words.len() > 32 * 65536 * 6 || words.iter().any(|v| !v.is_finite()) {
        return Err("Invalid AI route words");
    }
    let paths: Vec<PackedPath> =
        serde_json::from_value(value.get_mut("paths").ok_or("Missing AI paths")?.take())
            .map_err(|_| "Invalid AI path metadata")?;
    if paths.len() > 32
        || paths.iter().any(|p| {
            p.point_count < 19
                || p.point_count > 65536
                || p.lap_markers.iter().any(|i| *i >= p.point_count)
        })
    {
        return Err("Invalid AI path bounds");
    }
    if paths.iter().map(|p| p.point_count * 6).sum::<usize>() != words.len() {
        return Err("AI route word count mismatch");
    }
    value["paths"] = json!([]);
    let mut cursor = 0;
    Ok(paths
        .into_iter()
        .map(|p| {
            let end = cursor + p.point_count * 6;
            let points = words[cursor..end]
                .chunks_exact(6)
                .map(|v| Point {
                    position: V::new(v[0], v[1], v[2]),
                    direction: V::new(v[3], v[4], v[5]),
                })
                .collect();
            cursor = end;
            Path {
                points,
                lap_markers: p.lap_markers,
            }
        })
        .collect())
}

#[cfg(test)]
mod packed_path_tests {
    use super::*;

    fn metadata(count: usize) -> Value {
        json!({"paths":[{"pointCount":count,"lapMarkers":[0,18]}]})
    }

    #[test]
    fn packed_routes_preserve_every_word_and_reject_malformed_packets() {
        let mut words: Vec<f64> = (0..114).map(|i| i as f64 / 7.).collect();
        words[0] = -0.;
        let paths = decode_paths(&mut metadata(19), &words).unwrap();
        assert_eq!(paths[0].points[0].position.x.to_bits(), (-0.0f64).to_bits());
        assert_eq!(paths[0].points[18].direction.z, words[113]);
        assert_eq!(paths[0].lap_markers, vec![0, 18]);
        assert!(decode_paths(&mut metadata(19), &words[..113]).is_err());
        let mut invalid = metadata(19);
        invalid["paths"][0]["lapMarkers"] = json!([19]);
        assert!(decode_paths(&mut invalid, &words).is_err());
        words[1] = f64::INFINITY;
        assert!(decode_paths(&mut metadata(19), &words).is_err());
        assert!(decode_paths(&mut metadata(65537), &[]).is_err());
        assert!(decode_paths(&mut metadata(18), &[]).is_err());
    }
}

pub struct Driver {
    pub actor: u32,
    pub state: State,
    pub path: usize,
    pub half_width: f64,
    pub half_length: f64,
    pub obstacles: BTreeSet<u32>,
}

impl Driver {
    pub(crate) fn new(
        actor: u32,
        path: usize,
        position: V,
        matrix: [f64; 9],
        half_width: f64,
        half_length: f64,
    ) -> Self {
        Self {
            actor,
            state: State {
                position,
                previous_position: position,
                matrix,
                up: UP,
                velocity: V::default(),
                direction: V::default(),
                path_index: 0,
                speed: 0.,
                grounded: true,
                corner_factor: 1.,
                steering: 0.,
                lateral_decay: f(0.05),
                force_stop: false,
                turn: 0,
                left: false,
                turn_started_at: 0,
                turning: false,
                turn_offset: 0.,
                status: 0,
                surface_deadline: 0,
                surface_factor: 1.,
                slope_accumulator: INITIAL_SLOPE_FACTOR,
                acceleration_eased_factor: 1.,
            },
            path,
            half_width,
            half_length,
            obstacles: BTreeSet::new(),
        }
    }

    pub(crate) fn route_with(
        &self,
        queries: &mut Environment<'_, impl core::Kernel>,
    ) -> Result<[f64; 9]> {
        queries.route_state(self.actor)
    }
    pub(crate) fn distance(&mut self, dt: f64, contact_factor: f64) -> f64 {
        let s = &mut self.state;
        let factors = [
            s.corner_factor,
            s.surface_factor,
            s.acceleration_eased_factor,
        ];
        let product = |value: f64| factors.iter().fold(value, |a, b| f(a * f(*b)));
        if s.direction.zero() {
            return f(f(dt * s.speed) * product(1.));
        }
        // This step uses the previous route sample and the unmodified slope factor.
        let z = f(s.direction.z);
        let slope = f(f(-z * dt) * s.slope_accumulator);
        s.slope_accumulator = if z.abs() < f(0.1) {
            INITIAL_SLOPE_FACTOR
        } else {
            let growth = if !s.grounded && z < 0. {
                f(1.3)
            } else {
                f(1.05)
            };
            let multiplier = f(growth.powf(dt));
            f(s.slope_accumulator * multiplier)
        };
        let distance = f(f(dt * s.speed) * product(contact_factor));
        let minimum = f(f(product(s.speed) * dt) * f(0.2));
        f(distance + slope).max(minimum)
    }
    pub(crate) fn surface(
        &mut self,
        now: u32,
        surface: Option<&str>,
        rail: bool,
        world: &mut Environment<'_, impl core::Kernel>,
    ) -> Result<bool> {
        let s = &mut self.state;
        let available = s.surface_deadline == 0;
        if s.grounded && available {
            if let Some(tag) = surface.filter(|v| !v.is_empty()) {
                if s.status != 14 && tag.len() >= 5 && tag.starts_with("JM") {
                    s.status = 14;
                    s.surface_deadline = now.wrapping_add(1500);
                    s.surface_factor = 1.5;
                }
                if s.status != 13
                    && tag.len() == 5
                    && tag.starts_with("BS")
                    && tag.as_bytes()[3] == b'.'
                {
                    s.status = 13;
                    s.surface_deadline = now.wrapping_add(1500);
                    s.surface_factor = 1.5;
                }
                if s.status != 15 && tag.starts_with("DJ") {
                    s.status = 15;
                    s.surface_deadline = now.wrapping_add(3000);
                    s.surface_factor = 2.;
                }
            }
        }
        let activated = available && s.surface_deadline != 0;
        if rail {
            s.surface_factor = 2.;
        } else if s.surface_deadline == 0 {
            s.surface_factor = 1.;
        }
        let remaining = s.surface_deadline.wrapping_sub(now) as i32;
        if s.status == 15
            && remaining < 2500
            && s.surface_factor != 1.
            && world.driving_ray(s.position, 1., -3.5)?.is_some()
        {
            s.surface_factor = 1.;
        }
        if s.surface_deadline != 0 && remaining <= 0 {
            s.surface_deadline = 0;
            s.status = 0;
            s.surface_factor = 1.;
        }
        Ok(activated)
    }
    pub(crate) fn move_path(
        &mut self,
        path: &Path,
        world: &mut Environment<'_, impl core::Kernel>,
        distance: f64,
        dt: f64,
        now: u32,
    ) -> Result<bool> {
        let distance = f(distance);
        let dt = f(dt);
        let forward = axis(&self.state.matrix, 1).scale(-1.);
        let index = nearby(path, self.state.position, self.state.path_index).max(15);
        let route = advance(path, &self.state, index, forward, distance);
        let mut state = self.state.clone();
        state.direction = route.direction;
        state.steer(path, route.index, forward, dt, now);
        let mut position = route.position;
        let mut matrix = state.matrix;
        let mut up = state.up;
        let facing = route
            .direction
            .add(axis(&matrix, 0).scale(state.turn_offset));
        orient(
            facing,
            &mut up,
            &mut matrix,
            distance,
            false,
            world.ground(position)?,
        );
        let velocity = if position == state.previous_position || distance == 0. || dt == 0. {
            V::default()
        } else {
            position
                .sub(state.previous_position)
                .unit_copy()
                .scale(f(distance / dt))
        };
        let (roads, obstacles) = world.contacts(self, position, &matrix)?;
        let collision = resolve(
            &state,
            velocity,
            axis(&matrix, 1).scale(-1.),
            &roads,
            &obstacles,
        );
        let displacement = collision.displacement;
        position = position.add(displacement);
        if !displacement.zero() && position != state.previous_position {
            orient(
                position.sub(state.previous_position),
                &mut up,
                &mut matrix,
                distance,
                true,
                world.ground(position)?,
            );
        }
        state.position = position;
        state.matrix = matrix;
        state.up = up;
        state.velocity = velocity;
        state.path_index = route.index;
        state.speed = collision.speed;
        state.lateral_decay = collision.lateral_decay;
        self.state = state;
        Ok(collision.cancel_contact)
    }
    pub(crate) fn relocate_selected(
        &mut self,
        path: &Path,
        world: &mut Environment<'_, impl core::Kernel>,
        total_laps: u32,
    ) -> Result<()> {
        let frame = world.route_relocate(self.actor)?;
        let position = V::read(&frame).ai();
        let forward = V::read(&frame[3..]).ai();
        let up = V::read(&frame[6..]).ai();
        let right = forward.cross(up).scale(-1.);
        let mut matrix = basis(right, forward.scale(-1.), up);
        let lap = (self.route_with(world)?[1] as u32).max(1);
        let start = if lap > 1 && path.lap_markers.len() > lap as usize - 1 {
            path.lap_markers[lap as usize - 1]
        } else {
            0
        };
        let end = if lap < total_laps && path.lap_markers.len() > lap as usize {
            path.lap_markers[lap as usize]
        } else {
            path.points.len()
        };
        let mut index = 0;
        let mut best = 10000.;
        for i in start..end {
            let distance = path.points[i].position.sub(position).length();
            if distance < best && i < self.state.path_index {
                best = distance;
                index = i;
            }
        }
        let mut point = position;
        let select = |i: usize, point: &mut V, matrix: &mut [f64; 9]| {
            let p = &path.points[i];
            *point = p.position;
            if p.direction.x == 0. && p.direction.y == 0. && p.direction.z.abs() == 1. {
                *matrix = self.state.matrix;
            } else {
                let backward = p.direction.scale(-1.);
                let right = backward.cross(UP).unit_copy();
                *matrix = basis(right, backward, right.cross(backward).unit_copy());
            }
        };
        for i in ((index as i32 - 3)..=(index as i32 + 3)).rev() {
            if i < 0 || i >= path.points.len() as i32 {
                continue;
            }
            let i = i as usize;
            if path.points[i]
                .direction
                .dot(position.sub(path.points[i].position))
                > 0.
            {
                index = i;
                select(i, &mut point, &mut matrix);
                break;
            }
        }
        for _ in 0..20 {
            if index < 1 {
                index = 0;
                break;
            }
            if world.driving_ray(point, 1., -6.)?.is_some() {
                break;
            }
            index -= 1;
            select(index, &mut point, &mut matrix);
        }
        self.state.position = point;
        self.state.matrix = matrix;
        self.state.path_index = index;
        self.state.velocity = V::default();
        Ok(())
    }
    pub(crate) fn register_obstacles(
        &mut self,
        queries: &mut Environment<'_, impl core::Kernel>,
    ) -> Result<()> {
        for id in queries.obstacles {
            let (radius, center) = queries.kernel.obstacle_bounds(*id)?;
            let center = V::read(&center).ai();
            let range = f(f(radius * 4.) + 2.);
            let delta = self.state.position.sub(center);
            if delta.dot(delta) < f(range * range) {
                self.obstacles.insert(*id);
            }
        }
        Ok(())
    }
}
#[derive(Default)]
pub struct RenderView {
    previous: Option<([f64; 3], f64, u32)>,
    retained_float: bool,
}
impl RenderView {
    pub fn input_with_affect(
        &mut self,
        state: &State,
        time: u32,
        status: u32,
        affect: Option<[f64; 16]>,
    ) -> [f64; 64] {
        self.retained_float |= affect.is_some();
        let rows = openkart_simulation::kart_basis::basis(state.presentation_quaternion());
        let position = [state.position.x, state.position.z, f(-state.position.y)];
        let forward = [-rows[0][1], -rows[2][1], rows[1][1]];
        let heading = forward[0].atan2(forward[2]);
        let mut speed = 0.;
        let mut steering = 0.;
        let mut display = 0.;
        let mut velocity = [0.; 3];
        if let Some((last, last_heading, last_time)) = self.previous {
            let seconds = (time as f64 - last_time as f64) / 1000.;
            if seconds > 0. {
                let delta = std::array::from_fn::<_, 3, _>(|i| position[i] - last[i]);
                velocity = delta.map(|v| v / seconds);
                display = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt()
                    / seconds
                    * 3.6;
                speed = (delta[0] * forward[0] + delta[1] * forward[1] + delta[2] * forward[2])
                    / seconds;
                steering = inferred_presentation_steer(last_heading, heading, seconds);
            }
        }
        self.previous = Some((position, heading, time));
        let mut m = openkart_resources::affine_math::ID;
        for r in 0..3 {
            for c in 0..3 {
                m[r * 4 + c] = rows[r][c];
            }
        }
        let m = openkart_resources::affine_math::mul(
            m,
            affect
                .map(openkart_resources::affine_math::affine)
                .unwrap_or(openkart_resources::affine_math::ID),
        );
        let mut out = [0.; 64];
        out[0] = speed;
        out[1] = steering;
        out[3] = if status & 7 == 1 { 3. } else { 0. };
        out[12..28].copy_from_slice(&[
            f(m[0]),
            f(m[8]),
            -f(m[4]),
            0.,
            f(m[2]),
            f(m[10]),
            -f(m[6]),
            0.,
            -f(m[1]),
            -f(m[9]),
            f(m[5]),
            0.,
            position[0],
            position[1],
            position[2],
            1.,
        ]);
        if !self.retained_float {
            let columns = std::array::from_fn(|i| std::array::from_fn(|j| rows[j][i]));
            out[12..28].copy_from_slice(&crate::ghost_pose::plain_ghost_matrix(
                state.position.values(),
                columns,
            ));
        }
        out[28..31].copy_from_slice(&velocity);
        out[31..35].fill(0.5);
        out[38] = 2.;
        out[39] = 1.;
        out[40] = 1.;
        out[41] = 1.;
        out[43] = out[3];
        out[44] = display;
        out[46] = 1.;
        out
    }
}

#[cfg(test)]
mod slope_tests {
    use super::*;

    fn driver() -> Driver {
        let mut driver = Driver::new(1, 0, V::default(), [0.; 9], 1., 1.);
        driver.state.speed = 40.;
        driver
    }

    #[test]
    fn flat_road_adds_no_distance_and_missing_direction_preserves_the_factor() {
        let mut d = driver();
        d.state.slope_accumulator = 12.;
        assert_eq!(d.distance(f(0.025), 0.5), 1.);
        assert_eq!(d.state.slope_accumulator, 12.);
        d.state.direction = V::new(0., -1., 0.);
        for _ in 0..250 {
            assert_eq!(d.distance(f(0.025), 1.), 1.);
            assert_eq!(d.state.slope_accumulator, 6.);
        }
    }

    #[test]
    fn slope_uses_the_old_factor_then_grows_by_elapsed_seconds_or_resets() {
        for (z, grounded, distance, next) in [
            (0.1, true, 0.985, 6.007323),
            (0.2, false, 0.97, 6.007323),
            (-0.2, true, 1.03, 6.007323),
            (-0.1, false, 1.015, 6.039484),
        ] {
            let mut d = driver();
            d.state.direction = V::new(0., -1., z);
            d.state.grounded = grounded;
            assert!((d.distance(f(0.025), 1.) - distance).abs() < 1e-6);
            assert!((d.state.slope_accumulator - next).abs() < 1e-6);
            assert_eq!(d.state.speed, 40.);
        }

        let mut d = driver();
        d.state.direction = V::new(0., -1., -0.2);
        d.state.grounded = false;
        for _ in 0..40 {
            d.distance(f(0.025), 1.);
        }
        assert!((d.state.slope_accumulator - 7.8).abs() < 0.0001);
        d.state.direction.z = 0.05;
        assert!((d.distance(f(0.025), 1.) - 0.99025).abs() < 1e-6);
        assert_eq!(d.state.slope_accumulator, 6.);
    }

    #[test]
    fn slope_is_added_after_multipliers_and_the_floor_excludes_contact() {
        let mut d = driver();
        d.state.direction = V::new(0., -1., 0.2);
        d.state.acceleration_eased_factor = 0.5;
        // Half distance from the item, half again from contact, then subtract 0.03.
        assert!((d.distance(f(0.025), 0.5) - 0.22).abs() < 1e-6);
        d.state.slope_accumulator = 200.;
        assert_eq!(d.distance(f(0.025), 0.5), f(0.1));
        assert!(d.state.slope_accumulator > 200.);
    }
}
