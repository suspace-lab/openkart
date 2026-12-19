//! Resident authorized basic-AI fleet. All paths/parameters are frozen at load;
//! frame hooks query the existing road/dynamic/route kernels in the same World.
mod path;
use bevy_ecs::system::SystemParam;
#[cfg(test)]
use bevy_ecs::world::World;
use core::Kernel as _;
use openkart_replay::ghost::inferred_presentation_steer;
use openkart_simulation::app_runtime as core;
use path::*;
pub use path::{boxes_overlap, resolve};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Deref, DerefMut};
mod items;
pub mod storage;
pub type AiActor = storage::ActorColumns<Driver>;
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
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Parameters {
    pub acceleration: f64,
    pub base_speed: f64,
    pub booster_acceleration_multiplier: f64,
    pub booster_check_gap: u32,
    pub booster_duration: u32,
    pub target_rank: usize,
    pub corner_low: f64,
    pub collide_factor: f64,
    pub collide_speed_down: f64,
    pub collide_mass: f64,
}
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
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
    pub lateral: f64,
    pub lateral_decay: f64,
    pub contacting: bool,
    pub contact_deadline: u32,
    pub contact_direction: V,
    pub contact_strength: f64,
    pub force_stop: bool,
    pub suppress_turn_status: bool,
    pub turn: u32,
    pub turning: bool,
    pub left: bool,
    pub turn_started_at: u32,
    pub turn_counter: u32,
    pub status: u32,
    pub surface_deadline: u32,
    pub surface_factor: f64,
    pub boosting: bool,
    pub hidden: bool,
    pub eligible: bool,
    pub slope_accumulator: f64,
    pub eased_factor: f64,
    pub acceleration_eased_factor: f64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Initial {
    pub player_id: String,
    pub actor: u32,
    pub parameters: Parameters,
    pub position: V,
    pub matrix: [f64; 9],
    pub up: V,
    pub path_number: usize,
    pub now: u32,
    pub half_width: f64,
    pub half_length: f64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Configuration {
    paths: Vec<Path>,
    #[serde(default)]
    drivers: Vec<Initial>,
    source: Option<SourceFleet>,
    #[serde(default)]
    item_team: bool,
    pub random_seed: u32,
    pub total_laps: u32,
    #[serde(default)]
    moving_roads: Vec<u32>,
    #[serde(default)]
    obstacles: Vec<u32>,
    #[serde(default)]
    road_surfaces: Vec<String>,
}
impl Configuration {
    pub fn with_route_paths(mut self, paths: Vec<Path>) -> Self {
        self.paths = paths;
        self
    }
}

/// Decode bounded metadata separately from immutable numeric route storage.
/// Both multiplayer AI families use the same admission path.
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
pub fn decode_configuration(source: &str, words: &[f64]) -> Result<Configuration> {
    let mut value: Value = serde_json::from_str(source).map_err(|_| "Invalid AI configuration")?;
    crate::wire::decode_numbers(&mut value);
    let paths = decode_paths(&mut value, words)?;
    let config: Configuration =
        serde_json::from_value(value).map_err(|_| "Invalid AI configuration")?;
    Ok(config.with_route_paths(paths))
}

#[cfg(test)]
mod packed_configuration_tests {
    use super::*;
    fn metadata(count: usize) -> String {
        json!({"paths":[{"pointCount":count,"lapMarkers":[0,18]}],"drivers":[],"randomSeed":1,"totalLaps":3}).to_string()
    }
    #[test]
    fn packed_routes_preserve_every_word_and_reject_malformed_packets() {
        let mut words: Vec<f64> = (0..114).map(|i| i as f64 / 7.).collect();
        words[0] = -0.;
        let config = decode_configuration(&metadata(19), &words).unwrap();
        assert_eq!(
            config.paths[0].points[0].position.x.to_bits(),
            (-0.0f64).to_bits()
        );
        assert_eq!(config.paths[0].points[18].direction.z, words[113]);
        assert_eq!(config.paths[0].lap_markers, vec![0, 18]);
        assert!(decode_configuration(&metadata(19), &words[..113]).is_err());
        words[1] = f64::INFINITY;
        assert!(decode_configuration(&metadata(19), &words).is_err());
        assert!(decode_configuration(&metadata(65537), &[]).is_err());
        assert!(decode_configuration(&metadata(18), &[]).is_err());
        assert!(
            decode_configuration(&metadata(19).replace("[0,18]", "[19]"), &vec![0.; 114]).is_err()
        );
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SourceDriver {
    player_id: String,
    slot: u32,
    parameters: Parameters,
    half_width: f64,
    half_length: f64,
}
#[derive(Deserialize)]
struct SourceStart {
    position: V,
    right: V,
    forward: V,
    up: V,
}
#[derive(Deserialize)]
struct SourceFleet {
    drivers: Vec<SourceDriver>,
    start: SourceStart,
    now: f64,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finish {
    pub player_id: String,
    pub elapsed_ms: u32,
}
pub struct ItemRequest(Result<items::Command>);

impl ItemRequest {
    pub fn from_wire(value: &Value) -> Self {
        Self(items::Command::deserialize(value).map_err(|_| "Invalid AI item command"))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiObservation {
    actor: u32,
    player_id: String,
    peer: AiPeer,
    route: crate::scenario_ai::RouteObservation,
    state: AiState,
    finish_elapsed_ms: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AiState {
    #[serde(flatten)]
    physics: State,
    item_active: bool,
    visual_scale_mode: u8,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AiPeer {
    pose: AiPose,
    progress: AiProgress,
    visible: bool,
    speed_kmh: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AiPose {
    position: V,
    right: V,
    forward: V,
    up: V,
    visual_scale: UnitScale,
}

#[derive(Serialize)]
struct UnitScale {
    x: u8,
    y: u8,
    z: u8,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AiProgress {
    distance: f64,
    lap: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    finish_elapsed_ms: Option<u32>,
}

pub struct Driver {
    pub player_id: String,
    pub actor: u32,
    pub parameters: Parameters,
    pub state: State,
    pub path: usize,
    pub last_tick: u32,
    pub stuck_at: u32,
    pub stuck_position: V,
    pub course_position: V,
    pub booster_checked_at: u32,
    pub booster_started_at: u32,
    pub recovery_stage: u32,
    pub recovery_started_at: u32,
    pub recovery_count: u32,
    pub half_width: f64,
    pub half_length: f64,
    pub obstacles: BTreeSet<u32>,
    pub last_clear: u32,
    pub finished: Option<u32>,
    items: items::Items,
}
pub struct Fleet {
    paths: Vec<Path>,
    drivers: storage::Actors<Driver>,
    item_team: bool,
    random: u32,
    total_laps: u32,
    moving_roads: Vec<u32>,
    obstacles: Vec<u32>,
    road_surfaces: Vec<String>,
    started_at: Option<u32>,
    local_finished: Option<u32>,
    gate_peer: Option<u32>,
    gate_deadline: u32,
    pending: Vec<Finish>,
    views: BTreeMap<u32, RenderView>,
}
#[derive(SystemParam)]
pub struct AiParams<'w, 's> {
    actors: storage::ActorParams<'w, 's, Driver>,
}
pub trait AiAccess {
    fn hook<K: core::Kernel>(
        &mut self,
        fleet: &mut Fleet,
        phase: u32,
        time: u32,
        active: bool,
        half: [f64; 2],
        driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
    ) -> Result<()>;
    fn observe<K: core::Kernel>(
        &mut self,
        fleet: &Fleet,
        kernel: &mut K,
    ) -> Result<Vec<AiObservation>>;
    fn magnet_rows<K: core::Kernel, T>(
        &mut self,
        fleet: &Fleet,
        kernel: &mut K,
        capture: impl FnMut(String, Option<[f64; 3]>, f64, f64) -> T,
    ) -> Result<Vec<T>>;
    fn item_command(&mut self, fleet: &Fleet, player: &str, request: ItemRequest) -> Result<()>;
}
impl AiParams<'_, '_> {
    pub fn actor_input(
        &self,
        fleet: &mut Fleet,
        actor: u32,
        time: u32,
        affect: Option<[f64; 16]>,
    ) -> Option<[f64; 64]> {
        let driver = self
            .actors
            .iter(&fleet.drivers)
            .find(|row| row.actor == actor)?;
        let state = &driver.state;
        let affect = if fleet.item_team {
            driver.items.affect_basis.or(affect)
        } else {
            affect
        };
        let status = if state.boosting { 1 } else { 0 };
        Some(
            fleet
                .views
                .entry(actor)
                .or_default()
                .input_with_affect(state, time, status, affect),
        )
    }
    pub fn pose(&self, fleet: &Fleet, actor: u32) -> Option<([f64; 3], [[f64; 3]; 3])> {
        let state = &self
            .actors
            .iter(&fleet.drivers)
            .find(|row| row.actor == actor)?
            .state;
        Some((
            state.position.values(),
            std::array::from_fn(|i| axis(&state.matrix, i).values()),
        ))
    }
    pub fn hook_with_kernel<K: core::Kernel>(
        &mut self,
        fleet: &mut Fleet,
        kernel: &mut K,
        phase: u32,
        time: u32,
        active: bool,
        half: [f64; 2],
    ) -> Result<()> {
        let mut rows = self.actors.phase(&fleet.drivers)?;
        fleet.hook_rows(&mut rows, kernel, phase, time, active, half)
    }
    pub fn observe_with_kernel<K: core::Kernel>(
        &mut self,
        fleet: &Fleet,
        kernel: &mut K,
    ) -> Result<Vec<AiObservation>> {
        let rows = self.actors.phase(&fleet.drivers)?;
        let environment = Environment {
            kernel: RefCell::new(kernel),
            moving: &fleet.moving_roads,
            obstacles: &fleet.obstacles,
            surfaces: &fleet.road_surfaces,
        };
        fleet.observe_rows(rows.iter().map(|row| &**row), &environment)
    }
}
impl AiAccess for AiParams<'_, '_> {
    fn hook<K: core::Kernel>(
        &mut self,
        fleet: &mut Fleet,
        phase: u32,
        time: u32,
        active: bool,
        half: [f64; 2],
        driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
    ) -> Result<()> {
        self.hook_with_kernel(fleet, driver.kernel(), phase, time, active, half)
    }
    fn observe<K: core::Kernel>(
        &mut self,
        fleet: &Fleet,
        kernel: &mut K,
    ) -> Result<Vec<AiObservation>> {
        self.observe_with_kernel(fleet, kernel)
    }
    fn magnet_rows<K: core::Kernel, T>(
        &mut self,
        fleet: &Fleet,
        kernel: &mut K,
        mut capture: impl FnMut(String, Option<[f64; 3]>, f64, f64) -> T,
    ) -> Result<Vec<T>> {
        let rows = self.actors.phase(&fleet.drivers)?;
        let environment = Environment {
            kernel: RefCell::new(kernel),
            moving: &fleet.moving_roads,
            obstacles: &fleet.obstacles,
            surfaces: &fleet.road_surfaces,
        };
        let mut result = Vec::new();
        for driver in rows.iter() {
            // Query every route before selecting visible unfinished drivers so
            // errors stay on the same boundary.
            let route = driver.route_with(&environment)?;
            if driver.state.hidden || driver.finished.is_some() {
                continue;
            }
            let V { x, y, z } = driver.state.position;
            let number = |value: f64| if value.is_finite() { value } else { 0. };
            result.push(capture(
                driver.player_id.clone(),
                Some([number(x), number(z), -number(y)]),
                route[4],
                route[1],
            ));
        }
        Ok(result)
    }
    fn item_command(&mut self, fleet: &Fleet, player: &str, request: ItemRequest) -> Result<()> {
        if !fleet.item_team {
            return Err("Native AI item commands require an item team");
        }
        let command = request.0?;
        let mut rows = self.actors.phase(&fleet.drivers)?;
        rows.iter_mut()
            .find(|row| row.player_id == player)
            .ok_or("Foreign AI item recipient")?
            .item_command(command)
    }
}
// Deferred optimization (ai-shared-query): keep authored order, dynamic tie policy and
// shared query scratch. Candidate batched rays/borrowed contacts require dynamic
// timing/contact comparisons and isolated CPU tails before adoption.
// Deferred optimization (ai-query-mutability): this phase-local RefCell holds an explicit
// borrowed Kernel, never a World pointer or second authority. It preserves the
// shared &self query contract and callback order. Passing mutable query
// references throughout could remove its checks; validate all route
// continuation/error and nested scene/ground ordering before changing it.
pub struct Environment<'a, K: core::Kernel> {
    pub kernel: RefCell<K>,
    pub moving: &'a [u32],
    pub obstacles: &'a [u32],
    pub surfaces: &'a [String],
}
#[derive(Clone)]
pub struct Hit {
    pub normal: V,
    pub surface: String,
    pub fraction: f64,
}
pub trait AiQueries {
    type Kernel: core::Kernel;
    fn with_kernel<R>(&self, run: impl FnOnce(&mut Self::Kernel) -> Result<R>) -> Result<R>;
    fn route_state(&self, actor: u32) -> Result<[f64; 9]> {
        self.with_kernel(|k| k.route(|r| r.state(actor)))
    }
    fn route_relocate(&self, actor: u32) -> Result<[f64; 9]> {
        self.with_kernel(|k| k.route(|r| r.relocate(actor)))
    }
    fn route_replace(&self, actor: u32, state: [f64; 9]) -> Result<()> {
        self.with_kernel(|k| k.route(|r| r.replace_state(actor, state)))
    }
    fn route_directions(&self, actor: u32) -> Result<Vec<([f64; 3], [f64; 3])>> {
        self.with_kernel(|k| k.route(|r| r.direction_frames(actor)))
    }
    fn route_section(&self, section: u32) -> Result<usize> {
        self.with_kernel(|k| k.route(|r| r.section_surface(section)))
    }
    fn route_begin(
        &self,
        actor: u32,
        previous: [f64; 3],
        current: [f64; 3],
    ) -> Result<core::route::RouteJob> {
        self.with_kernel(|k| k.route(|r| r.begin_segment(actor, previous, current)))
    }
    fn route_step(&self, job: core::route::RouteJob) -> Result<core::route::RouteStep> {
        self.with_kernel(|k| k.route(|r| r.step(job)))
    }
    fn route_cancel(&self, job: core::route::RouteJob) -> Result<()> {
        self.with_kernel(|k| {
            k.route(|r| {
                r.cancel(job);
                Ok(())
            })
        })
    }
    fn route_sample(&self, actor: u32, distance: f64, status: u32) -> Result<Option<[f64; 9]>> {
        self.with_kernel(|k| k.route(|r| r.sample_ahead(actor, distance, status)))
    }
    fn physics<R>(
        &self,
        run: impl FnOnce(&mut core::physics::PhysicsPhase<'_>) -> Result<R>,
    ) -> Result<R> {
        self.with_kernel(|k| k.physics(run))
    }
    fn obstacle_bounds(&self, id: u32) -> Result<(f64, [f64; 3])> {
        self.with_kernel(|k| k.obstacle_bounds(id))
    }
    fn scene_sample_authored_motion(&self, scene: u32, node: u32, age: f64) -> Result<[f64; 16]> {
        self.with_kernel(|k| k.scene_sample_authored_motion(scene, node, age))
    }

    fn ray(&self, position: V, height: f64, depth: f64, world: bool) -> Result<Option<Hit>>;
    fn ground(&self, position: V) -> Result<V> {
        Ok(self
            .ray(position, 1., -1., false)?
            .map_or(V::default(), |h| h.normal))
    }
    fn contacts(
        &self,
        driver: &Driver,
        position: V,
        matrix: &[f64; 9],
    ) -> Result<(Vec<V>, Vec<(V, V)>)>;
}
impl<K: core::Kernel> AiQueries for Environment<'_, K> {
    type Kernel = K;
    fn with_kernel<R>(&self, run: impl FnOnce(&mut K) -> Result<R>) -> Result<R> {
        let mut kernel = self
            .kernel
            .try_borrow_mut()
            .map_err(|_| "Reentrant AI kernel query")?;
        run(&mut *kernel)
    }

    fn ray(&self, p: V, h: f64, d: f64, w: bool) -> Result<Option<Hit>> {
        Environment::ray(self, p, h, d, w)
    }
    fn contacts(&self, d: &Driver, p: V, m: &[f64; 9]) -> Result<(Vec<V>, Vec<(V, V)>)> {
        Environment::contacts(self, d, p, m)
    }
}
impl<'a, K: core::Kernel> Environment<'a, K> {
    pub fn validate_bindings(&self) -> Result<()> {
        self.physics(|p| p.validate_road_bindings(self.surfaces, self.moving))
    }
    fn project_hit(&self, hit: core::physics::RayHit, moving: bool) -> Result<Hit> {
        let road = if moving {
            self.physics(|p| p.moving_road_descriptor(hit.triangle))?
        } else {
            hit.road
        };
        let surface = self
            .surfaces
            .get(road)
            .cloned()
            .ok_or("Native AI road surface binding missing")?;
        Ok(Hit {
            normal: V::read(&hit.normal).ai(),
            surface,
            fraction: hit.fraction,
        })
    }
    pub fn static_ray(&self, origin: V, direction: V) -> Result<Option<Hit>> {
        self.with_kernel(|k| k.static_ray(origin.values(), direction.values()))?
            .map(|hit| self.project_hit(hit, false))
            .transpose()
    }
    pub fn dynamic_ray(&self, id: u32, origin: V, direction: V) -> Result<Option<Hit>> {
        self.with_kernel(|k| k.dynamic_ray(id, origin.values(), direction.values()))?
            .map(|hit| self.project_hit(hit, self.moving.contains(&id)))
            .transpose()
    }

    pub fn ray(&self, position: V, height: f64, depth: f64, world: bool) -> Result<Option<Hit>> {
        let origin = position.add(V::new(0., 0., height)).course();
        let direction = V::new(0., 0., depth).course();
        self.course_ray(origin, direction, world)
    }
    fn course_ray(&self, origin: V, direction: V, world: bool) -> Result<Option<Hit>> {
        let mut moving = None;
        for id in self.moving {
            if let Some(hit) = self.dynamic_ray(*id, origin, direction)? {
                if moving
                    .as_ref()
                    .is_none_or(|h: &Hit| hit.fraction <= h.fraction)
                {
                    moving = Some(hit);
                }
            }
        }
        let mut selected = if moving.is_some() {
            moving
        } else {
            self.static_ray(origin, direction)?
        };
        if world {
            for id in self.obstacles {
                if let Some(hit) = self.dynamic_ray(*id, origin, direction)? {
                    if selected.as_ref().is_none_or(|h| hit.fraction < h.fraction) {
                        selected = Some(hit);
                    }
                }
            }
        }
        Ok(selected)
    }
    pub fn box_values(&self, driver: &Driver, position: V, matrix: &[f64; 9]) -> [f64; 15] {
        let center = position.add(axis(matrix, 2)).course();
        let mut out = [0.; 15];
        out[..3].copy_from_slice(&center.values());
        for i in 0..3 {
            out[3 + i * 3..6 + i * 3].copy_from_slice(&axis(matrix, i).course().values());
        }
        out[12..15].copy_from_slice(&[f(driver.half_width), f(driver.half_length * 2.), 0.5]);
        out
    }
    pub fn dynamic_contacts(&self, id: u32, box_values: &[f64; 15]) -> Result<Vec<(V, V)>> {
        Ok(self
            .with_kernel(|k| k.dynamic_contacts(id, box_values))?
            .into_iter()
            .map(|contact| {
                (
                    V::read(&contact.normal).ai(),
                    V::read(&contact.velocity).ai(),
                )
            })
            .collect())
    }
    pub fn contacts(
        &self,
        driver: &Driver,
        position: V,
        matrix: &[f64; 9],
    ) -> Result<(Vec<V>, Vec<(V, V)>)> {
        let query = self.box_values(driver, position, matrix);
        let mut roads = vec![];
        for id in self.moving {
            roads.extend(self.dynamic_contacts(*id, &query)?.into_iter().map(|c| c.0));
        }
        roads.extend(
            self.with_kernel(|k| k.static_contacts(&query))?
                .into_iter()
                .map(|normal| V::read(&normal).ai()),
        );
        let mut obstacles = vec![];
        for id in &driver.obstacles {
            obstacles.extend(self.dynamic_contacts(*id, &query)?);
        }
        Ok((roads, obstacles))
    }
}
fn next_random(random: &mut u32) -> u32 {
    *random = random.wrapping_mul(214013).wrapping_add(2531011);
    (*random >> 16) & 32767
}
#[cfg(test)]
mod road_binding_tests {
    use super::*;
    use bevy_ecs::system::SystemState;
    fn assert_hits<K: core::Kernel>(kernel: K) {
        let surfaces = vec![String::new(), "JM000".into(), "DJ000".into()];
        let env = Environment {
            kernel: RefCell::new(kernel),
            moving: &[0],
            obstacles: &[1],
            surfaces: &surfaces,
        };
        env.validate_bindings().unwrap();
        let origin = V::new(0., 1., 0.);
        let direction = V::new(0., -2., 0.);
        let stationary = env.static_ray(origin, direction).unwrap().unwrap();
        assert_eq!(stationary.surface, "JM000");
        assert_eq!(stationary.fraction, 0.5);
        let moving = env.dynamic_ray(0, origin, direction).unwrap().unwrap();
        assert_eq!(moving.surface, "DJ000");
        assert_eq!(moving.fraction, 0.25);
        assert_eq!(
            env.course_ray(origin, direction, false)
                .unwrap()
                .unwrap()
                .surface,
            "DJ000"
        );
        let obstacle = env.course_ray(origin, direction, true).unwrap().unwrap();
        assert_eq!(obstacle.surface, "");
        assert_eq!(obstacle.fraction, 0.125);
    }
    #[test]
    fn both_kernel_paths_preserve_static_moving_and_obstacle_surface_identity() {
        let mut world = World::new();
        core::in_world(&mut world, || {
            core::prepare();
            assert_eq!(core::batch(&[1], &[1., 4.]).unwrap(), vec![0.]);
            core::buffer(
                0,
                0,
                0,
                0,
                12,
                Some(&[-100., 0., -100., 0., 0., 100., 100., 0., -100., 0., 1., 0.]),
            )
            .unwrap();
            assert_eq!(core::batch(&[43], &[]).unwrap(), vec![0.]);
            assert_eq!(core::batch(&[46], &[2., 3., 0.]).unwrap(), vec![0.]);
            core::buffer(2, 1, 0, 0, 8, Some(&[1., 0., 1., 0., 2., 0., 1., 0.])).unwrap();
            core::buffer(2, 0, 0, 40, 1, Some(&[1.])).unwrap();
            core::buffer(7, 0, 0, 0, 2, Some(&[1., 1.])).unwrap();
            assert_eq!(core::batch(&[6], &[2.]).unwrap(), vec![0.]);
            for (id, height) in [(0, 0.5), (1, 0.75)] {
                core::buffer(
                    5,
                    1,
                    id,
                    0,
                    18,
                    Some(&[
                        -100., height, -100., 0., height, 100., 100., height, -100., 0., 1., 0.,
                        0., 0., 0., 0., 0., 0.,
                    ]),
                )
                .unwrap();
            }
            assert_hits(core::LegacyKernel);
            let empty: Vec<String> = vec![];
            let unbound = Environment {
                kernel: RefCell::new(core::LegacyKernel),
                moving: &[],
                obstacles: &[],
                surfaces: &empty,
            };
            assert!(unbound.validate_bindings().is_err());
            assert!(matches!(
                unbound.static_ray(V::new(0., 1., 0.), V::new(0., -2., 0.)),
                Err("Native AI road surface binding missing")
            ));
        });
        let mut params = SystemState::<core::KernelParams>::new(&mut world);
        assert_hits(&mut params.get_mut(&mut world));
    }
}
impl Fleet {
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn new(config: Configuration) -> Result<Self> {
        let (mut fleet, rows) = Self::configure(config, &mut core::LegacyKernel)?;
        fleet.drivers = storage::Actors::from_values(rows);
        Ok(fleet)
    }

    pub fn new_in_world(world: &mut bevy_ecs::world::World, config: Configuration) -> Result<Self> {
        let (mut fleet, rows) = core::with_kernel(world, |kernel| Self::configure(config, kernel))?;
        fleet.drivers = storage::Actors::from_values_in(world, rows);
        Ok(fleet)
    }

    fn configure(
        mut config: Configuration,
        kernel: &mut impl core::Kernel,
    ) -> Result<(Self, Vec<Driver>)> {
        Environment {
            kernel: RefCell::new(&mut *kernel),
            moving: &config.moving_roads,
            obstacles: &config.obstacles,
            surfaces: &config.road_surfaces,
        }
        .validate_bindings()?;
        if let Some(mut source) = config.source.take() {
            if !config.drivers.is_empty()
                || config.paths.is_empty()
                || source.drivers.is_empty()
                || source.drivers.len() > 7
                || !source.now.is_finite()
            {
                return Err("Invalid source AI constructor configuration");
            }
            source.drivers.sort_by_key(|driver| driver.slot);
            let mut slots = BTreeSet::new();
            let env = Environment {
                kernel: RefCell::new(&mut *kernel),
                moving: &config.moving_roads,
                obstacles: &config.obstacles,
                surfaces: &config.road_surfaces,
            };
            let start = source.start;
            if [start.position, start.right, start.forward, start.up]
                .iter()
                .any(|v| v.values().iter().any(|n| !n.is_finite()))
            {
                return Err("Invalid source AI start pose");
            }
            for (index, driver) in source.drivers.into_iter().enumerate() {
                if driver.slot > 7 || !slots.insert(driver.slot) {
                    return Err("Source AI grid slot invalid");
                }
                let offset = f((if driver.slot & 1 != 0 {
                    -((driver.slot >> 1) as f64 + 1.)
                } else {
                    (driver.slot >> 1) as f64
                }) * f(2.));
                let mut position = start.position.add(start.right.scale(offset));
                let origin = V::new(position.x, f(position.y + 10.), position.z);
                let direction = V::new(0., -100., 0.);
                if let Some(hit) = env.course_ray(origin, direction, true)? {
                    position = origin.add(direction.scale(hit.fraction));
                }
                let matrix = [
                    start.right.x,
                    f(-start.forward.x),
                    start.up.x,
                    f(-start.right.z),
                    start.forward.z,
                    f(-start.up.z),
                    start.right.y,
                    f(-start.forward.y),
                    start.up.y,
                ];
                let path_number =
                    next_random(&mut config.random_seed) as usize % config.paths.len();
                config.drivers.push(Initial {
                    player_id: driver.player_id,
                    actor: index as u32 + 1,
                    parameters: driver.parameters,
                    position: position.ai(),
                    matrix,
                    up: start.up.ai(),
                    path_number,
                    now: core::number_word(source.now),
                    half_width: driver.half_width,
                    half_length: driver.half_length,
                });
            }
        }
        if config.paths.is_empty()
            || config
                .paths
                .iter()
                .any(|p| p.points.len() < 19 || p.points.len() > 65536)
            || config.drivers.is_empty()
            || config.drivers.len() > 7
            || config.total_laps == 0
        {
            return Err("AI fleet capacity/paths");
        }
        let mut actors = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut drivers = vec![];
        for d in config.drivers {
            if d.actor == 0
                || d.actor > 7
                || !actors.insert(d.actor)
                || !names.insert(d.player_id.clone())
                || d.path_number >= config.paths.len()
                || d.half_width <= 0.
                || d.half_length <= 0.
                || d.matrix.iter().any(|v| !v.is_finite())
            {
                return Err("Invalid AI fleet identity/pose");
            }
            kernel.route(|route| route.initialize(d.actor, d.position.course().values()))?;
            drivers.push(Driver::shared(d));
        }
        Ok((
            Self {
                paths: config.paths,
                drivers: storage::Actors::new(),
                item_team: config.item_team,
                random: config.random_seed,
                total_laps: config.total_laps,
                moving_roads: config.moving_roads,
                obstacles: config.obstacles,
                road_surfaces: config.road_surfaces,
                started_at: None,
                local_finished: None,
                gate_peer: None,
                gate_deadline: 0,
                pending: vec![],
                views: BTreeMap::new(),
            },
            drivers,
        ))
    }
    pub fn set_local_finish(&mut self, elapsed: Option<u32>) {
        self.local_finished = elapsed;
    }
    pub fn schedule_start(&mut self, time: u32) -> Result<()> {
        if self.started_at.is_some() {
            return Err("AI start already scheduled");
        }
        self.started_at = Some(time);
        Ok(())
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn hook(
        &mut self,
        phase: u32,
        time: u32,
        local_active: bool,
        local_half: [f64; 2],
    ) -> Result<()> {
        let mut rows = self.drivers.phase()?;
        self.hook_rows(
            &mut rows,
            core::LegacyKernel,
            phase,
            time,
            local_active,
            local_half,
        )
    }
    fn hook_rows<K: core::Kernel, D: DerefMut<Target = Driver>>(
        &mut self,
        drivers: &mut [D],
        kernel: K,
        phase: u32,
        time: u32,
        local_active: bool,
        local_half: [f64; 2],
    ) -> Result<()> {
        let environment = Environment {
            kernel: RefCell::new(kernel),
            moving: &self.moving_roads,
            obstacles: &self.obstacles,
            surfaces: &self.road_surfaces,
        };
        match phase {
            0 => {
                for index in 0..drivers.len() {
                    let rank = self.rank(index, drivers, &environment)?;
                    drivers[index].update(
                        &self.paths,
                        &environment,
                        &mut self.random,
                        self.started_at,
                        self.total_laps,
                        time,
                        rank,
                        self.item_team,
                    )?;
                }
            }
            1 => {
                for driver in drivers.iter_mut() {
                    driver.course_with(time, &environment)?;
                    let route = driver.route_with(&environment)?;
                    if let Some(start) = self.started_at {
                        if time >= start
                            && driver.finished.is_none()
                            && route[1] > self.total_laps as f64
                        {
                            let elapsed = time.wrapping_sub(start);
                            driver.finished = Some(elapsed);
                            self.pending.push(Finish {
                                player_id: driver.player_id.clone(),
                                elapsed_ms: elapsed,
                            });
                        }
                    }
                }
            }
            2 => {
                for driver in drivers.iter_mut() {
                    driver.contact_with(
                        time,
                        self.started_at,
                        self.total_laps,
                        local_active,
                        local_half,
                        &mut self.gate_peer,
                        &mut self.gate_deadline,
                        &environment,
                    )?;
                    driver.register_with(&self.obstacles, &environment)?;
                }
            }
            _ => return Err("Unknown AI coordinator hook"),
        }
        Ok(())
    }
    fn rank<D: Deref<Target = Driver>>(
        &self,
        index: usize,
        drivers: &[D],
        queries: &impl AiQueries,
    ) -> Result<usize> {
        let local = queries.route_state(0)?;
        let mut ranks = vec![(None, local[4], self.local_finished)];
        for (i, driver) in drivers.iter().enumerate() {
            ranks.push((Some(i), driver.route_with(queries)?[4], driver.finished));
        }
        ranks.sort_by(|a, b| {
            a.2.is_none()
                .cmp(&b.2.is_none())
                .then_with(|| match (a.2, b.2) {
                    (Some(a), Some(b)) => a.cmp(&b),
                    _ => std::cmp::Ordering::Equal,
                })
                .then_with(|| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal))
        });
        Ok(ranks.iter().position(|v| v.0 == Some(index)).unwrap())
    }
    pub fn finish_events(&mut self) -> Vec<Finish> {
        std::mem::take(&mut self.pending)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    fn legacy_environment(&self) -> Environment<'_, core::LegacyKernel> {
        Environment {
            kernel: RefCell::new(core::LegacyKernel),
            moving: &self.moving_roads,
            obstacles: &self.obstacles,
            surfaces: &self.road_surfaces,
        }
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn observe(&self) -> Result<Value> {
        let rows = self.drivers.phase()?;
        self.observe_rows(rows.iter().map(|row| &**row), &self.legacy_environment())
            .map(|rows| json!(rows))
    }

    fn observe_rows<'a>(
        &self,
        drivers: impl IntoIterator<Item = &'a Driver>,
        queries: &impl AiQueries,
    ) -> Result<Vec<AiObservation>> {
        drivers
            .into_iter()
            .map(|driver| {
                let route =
                    crate::scenario_ai::RouteObservation::read(&driver.route_with(queries)?);
                let state = &driver.state;
                let peer = AiPeer {
                    pose: AiPose {
                        position: state.position.course(),
                        right: axis(&state.matrix, 0).course(),
                        forward: axis(&state.matrix, 1).scale(-1.).course(),
                        up: axis(&state.matrix, 2).course(),
                        visual_scale: UnitScale { x: 1, y: 1, z: 1 },
                    },
                    progress: AiProgress {
                        distance: route.distance,
                        lap: route.lap,
                        finish_elapsed_ms: driver.finished,
                    },
                    visible: !state.hidden,
                    speed_kmh: f(state.speed * 3.6),
                };
                Ok(AiObservation {
                    actor: driver.actor,
                    player_id: driver.player_id.clone(),
                    peer,
                    route,
                    state: AiState {
                        physics: state.clone(),
                        item_active: state.eligible
                            && !state.hidden
                            && !driver.items.stunned(driver.last_tick),
                        visual_scale_mode: u8::from(driver.items.flattened(driver.last_tick)),
                    },
                    finish_elapsed_ms: driver.finished,
                })
            })
            .collect()
    }
    /// Network and minimap pose: Z-up position and basis columns
    /// `[right, backward, up]` in the rules Z-up coordinate basis.
    pub fn pose(
        &self,
        world: &bevy_ecs::prelude::World,
        actor: u32,
    ) -> Option<([f64; 3], [[f64; 3]; 3])> {
        let state = &self.drivers.iter(world).find(|d| d.actor == actor)?.state;
        Some((
            state.position.values(),
            [
                axis(&state.matrix, 0).values(),
                axis(&state.matrix, 1).values(),
                axis(&state.matrix, 2).values(),
            ],
        ))
    }
}
impl Driver {
    pub fn shared(d: Initial) -> Self {
        Self {
            player_id: d.player_id,
            actor: d.actor,
            parameters: d.parameters,
            state: State {
                position: d.position,
                previous_position: V::default(),
                matrix: d.matrix,
                up: d.up,
                velocity: V::default(),
                direction: V::default(),
                path_index: 0,
                speed: 0.,
                grounded: true,
                corner_factor: 1.,
                steering: 0.,
                lateral: 0.,
                lateral_decay: f(0.05),
                contacting: false,
                contact_deadline: 0,
                contact_direction: V::default(),
                contact_strength: 0.,
                force_stop: false,
                suppress_turn_status: false,
                turn: 0,
                turning: false,
                left: false,
                turn_started_at: 0,
                turn_counter: 0,
                status: 0,
                surface_deadline: 0,
                surface_factor: 1.,
                boosting: false,
                hidden: false,
                eligible: true,
                slope_accumulator: 6.,
                eased_factor: 1.,
                acceleration_eased_factor: 1.,
            },
            path: d.path_number,
            last_tick: d.now,
            stuck_at: 0,
            stuck_position: d.position,
            course_position: d.position.course(),
            booster_checked_at: 0,
            booster_started_at: 0,
            recovery_stage: 0,
            recovery_started_at: 0,
            recovery_count: 0,
            half_width: d.half_width,
            half_length: d.half_length,
            obstacles: BTreeSet::new(),
            last_clear: 0,
            finished: None,
            items: items::Items::default(),
        }
    }

    pub fn route_with(&self, queries: &impl AiQueries) -> Result<[f64; 9]> {
        queries.route_state(self.actor)
    }
    fn request_recovery(&mut self) {
        self.state.speed = 0.;
        self.state.status = 0;
        self.state.hidden = true;
        self.recovery_stage = 1;
        self.recovery_started_at = 0;
        self.recovery_count = (self.recovery_count + 1) % 6;
    }
    fn update(
        &mut self,
        paths: &[Path],
        world: &impl AiQueries,
        random: &mut u32,
        started: Option<u32>,
        total_laps: u32,
        now: u32,
        rank: usize,
        item_team: bool,
    ) -> Result<()> {
        if started.is_none_or(|t| now < t) {
            self.state.previous_position = self.state.position;
            self.state.speed = 0.;
            self.last_tick = now;
            self.stuck_at = now;
            self.stuck_position = self.state.position;
            self.booster_checked_at = now;
            return Ok(());
        }
        let start = started.unwrap();
        if item_team
            && self.update_item_motion(now, |scene, node, age| {
                world.scene_sample_authored_motion(scene, node, age)
            })?
        {
            return Ok(());
        }
        let item_held = item_team && self.update_item_controls(now);
        if (self.recovery_stage != 0 || !self.state.eligible) && start > 3000 {
            if self.recovery_stage == 1 && self.recovery_started_at == 0 {
                self.recovery_started_at = now;
            }
            if self.recovery_stage == 1 && now > self.recovery_started_at.wrapping_add(500) {
                self.relocate(paths, world, random, total_laps)?;
                self.recovery_stage = 2;
            }
            if self.recovery_stage == 2 && now > self.recovery_started_at.wrapping_add(1000) {
                self.state.hidden = false;
                self.recovery_stage = 3;
            }
            if self.recovery_stage == 3 && now > self.recovery_started_at.wrapping_add(3000) {
                self.state.eligible = true;
                self.recovery_stage = 0;
                self.recovery_started_at = 0;
            }
        }
        if self.state.hidden {
            self.state.previous_position = self.state.position;
            self.state.speed = 0.;
            self.state.boosting = false;
            self.last_tick = now;
            return Ok(());
        }
        let dt = f(f(now.wrapping_sub(self.last_tick) as f64) * f(0.001));
        self.last_tick = now;
        let finished = self.route_with(world)?[1] > total_laps as f64;
        if finished {
            self.state.speed = f(self.state.speed - f(self.parameters.acceleration * dt)).max(0.);
            if self.state.speed != 0. {
                self.move_path(&paths[self.path], world, f(self.state.speed * dt), dt, now)?;
            }
        } else {
            if now.wrapping_sub(start) >= 2000 && self.state.status == 1 {
                self.state.status = 0;
            }
            let hit = world.ray(self.state.position, 1., -12., true)?;
            self.state.grounded = hit.is_some();
            self.surface(now, hit.as_ref().map(|h| h.surface.as_str()), world)?;
            if !self.state.grounded && self.state.speed < 3. {
                self.request_recovery();
            }
            if self.stuck_at == 0 {
                self.stuck_at = now;
                self.stuck_position = self.state.position;
            }
            if now.wrapping_sub(self.stuck_at) > 3000 {
                if self.state.position.sub(self.stuck_position).length() < 2. {
                    self.request_recovery();
                }
                self.stuck_at = now;
                self.stuck_position = self.state.position;
            }
            let wrong = self.route_with(world)?[5] as u32;
            if wrong != 0 && wrong.wrapping_add(1000) < now {
                self.request_recovery();
            }
            if !item_held {
                self.accelerate(dt);
            }
            let distance = if item_held {
                0.
            } else {
                let distance = self.distance(dt);
                if item_team {
                    self.scaled_item_distance(distance, now)
                } else {
                    distance
                }
            };
            if distance != 0. {
                self.move_path(&paths[self.path], world, distance, dt, now)?;
            }
        }
        self.state.previous_position = self.state.position;
        if self.state.boosting {
            self.state.status = 3;
            self.state.surface_factor = 1.;
            if now.wrapping_sub(self.booster_started_at) > self.parameters.booster_duration
                && now > self.booster_started_at
            {
                self.state.boosting = false;
                self.state.status = 0;
            }
        }
        if now.wrapping_sub(self.last_clear) > 3000 {
            self.last_clear = now;
            self.obstacles.clear();
        }
        self.check_periodic_booster(random, now, rank, item_team, finished);

        Ok(())
    }
    fn check_periodic_booster(
        &mut self,
        random: &mut u32,
        now: u32,
        rank: usize,
        item_team: bool,
        finished: bool,
    ) {
        if !item_team
            && !finished
            && self.state.grounded
            && !self.state.suppress_turn_status
            && ![13, 14, 15].contains(&self.state.status)
            && now.wrapping_sub(self.booster_checked_at) >= self.parameters.booster_check_gap
        {
            self.booster_checked_at = now;
            next_random(random);
            if rank > self.parameters.target_rank {
                self.booster_started_at = now;
                self.state.boosting = true;
            }
        }
    }
    fn accelerate(&mut self, dt: f64) {
        let s = &mut self.state;
        let p = &self.parameters;
        let adjusted = f(p.acceleration);
        if s.eased_factor < 1. {
            s.eased_factor = f(f(dt * 5.) + s.eased_factor).min(1.);
        } else if s.eased_factor > 1. {
            s.eased_factor = f(s.eased_factor - f(dt * 5.)).max(1.);
        }
        s.acceleration_eased_factor = if s.acceleration_eased_factor < 1. {
            f(f(f(adjusted / 80.) * dt) + s.acceleration_eased_factor).min(1.)
        } else {
            1.
        };
        let mut maximum = f(f(p.base_speed) * f(s.corner_factor));
        if s.boosting || s.status == 1 {
            maximum = f(maximum
                * f(if s.status == 1 {
                    1.8
                } else if s.status == 2 {
                    1.2
                } else {
                    1.5
                }));
            if maximum > s.speed {
                s.speed = f(f(f(adjusted * f(p.booster_acceleration_multiplier)) * dt) + s.speed)
                    .min(maximum);
            }
        } else if maximum > s.speed {
            s.speed = f(f(adjusted * dt) + s.speed).min(maximum);
        } else if s.speed > maximum {
            s.speed = f(s.speed - f(f(p.acceleration) * dt));
        }
    }
    pub fn distance(&mut self, dt: f64) -> f64 {
        let s = &mut self.state;
        let p = &self.parameters;
        let base = f(f(p.base_speed) * f(s.corner_factor));
        let factors = [
            s.corner_factor,
            s.surface_factor,
            s.eased_factor,
            s.acceleration_eased_factor,
            1.,
            1.,
        ];
        let product = |value: f64| factors.iter().fold(value, |a, b| f(a * f(*b)));
        if s.direction.zero() {
            return f(f(dt * s.speed) * product(1.));
        }
        let slope = f(f(f(0.1) * dt) * s.slope_accumulator);
        let vertical = f(s.direction.z).abs();
        let incline = f(vertical + f(0.1));
        if vertical < f(0.1) {
            let adjustment = f(f(100. * dt) * incline);
            if s.slope_accumulator > 100. {
                s.slope_accumulator = f(s.slope_accumulator - adjustment);
            } else if s.slope_accumulator < 100. {
                s.slope_accumulator = f(adjustment + s.slope_accumulator);
            }
        } else if s.direction.z < 0. {
            s.slope_accumulator =
                f(s.slope_accumulator - f(f(dt * incline) * if s.grounded { 15. } else { 30. }));
            s.speed = f(s.speed
                - f(
                    f(f(p.acceleration) * dt) * f(vertical + f(if s.grounded { 0.1 } else { 0.2 }))
                ));
            if f(base / 2.) > s.speed {
                s.speed = f(base / 2.);
            }
        } else {
            s.slope_accumulator = f(f(f(dt * incline) * 100.) + s.slope_accumulator);
            if s.grounded {
                s.speed = f(f(f(f(f(p.acceleration) * 1.) * dt) * 0.5) + s.speed);
            }
            if s.speed > f(base * 2.) {
                s.speed = f(base * 2.);
            }
        }
        s.slope_accumulator = s.slope_accumulator.clamp(50., 200.);
        f(f(f(dt * s.speed) * product(1.)) + slope).max(f(f(product(s.speed) * dt) * f(0.2)))
    }
    pub fn surface(
        &mut self,
        now: u32,
        surface: Option<&str>,
        world: &impl AiQueries,
    ) -> Result<()> {
        let s = &mut self.state;
        if s.grounded && s.surface_deadline == 0 {
            if let Some(tag) = surface.filter(|v| !v.is_empty()) {
                if s.status != 14 && tag.len() >= 5 && tag.starts_with("JM") {
                    s.status = 14;
                    s.surface_deadline = now.wrapping_add(1500);
                    s.surface_factor = 1.5;
                    s.boosting = false;
                }
                if s.status != 13
                    && tag.len() == 5
                    && tag.starts_with("BS")
                    && tag.as_bytes()[3] == b'.'
                {
                    s.status = 13;
                    s.surface_deadline = now.wrapping_add(1500);
                    s.surface_factor = 1.5;
                    s.boosting = false;
                }
                if s.status != 15 && tag.starts_with("DJ") {
                    s.status = 15;
                    s.surface_deadline = now.wrapping_add(3000);
                    s.surface_factor = 2.;
                    s.boosting = false;
                }
            }
        }
        if s.surface_deadline == 0 && s.surface_factor != 1. {
            s.surface_factor = 1.;
        }
        let remaining = s.surface_deadline.wrapping_sub(now) as i32;
        if s.status == 15
            && remaining < 2500
            && s.surface_factor != 1.
            && world.ray(s.position, 1., -3.5, true)?.is_some()
        {
            s.surface_factor = 1.;
        }
        if s.surface_deadline != 0 && remaining <= 0 {
            s.surface_deadline = 0;
            s.status = 0;
            s.surface_factor = 1.;
        }
        Ok(())
    }
    pub fn move_path(
        &mut self,
        path: &Path,
        world: &impl AiQueries,
        distance: f64,
        dt: f64,
        now: u32,
    ) -> Result<()> {
        let distance = f(distance);
        let dt = f(dt);
        let forward = axis(&self.state.matrix, 1).scale(-1.);
        let index = nearby(path, self.state.position, self.state.path_index).max(15);
        let route = advance(
            path,
            &self.state,
            index,
            forward,
            distance,
            self.state.contacting,
        );
        let mut state = self.state.clone();
        state.direction = route.direction;
        state.steer(
            path,
            route.index,
            forward,
            dt,
            now,
            self.parameters.corner_low,
        );
        let mut position = route.position;
        let mut matrix = state.matrix;
        let mut up = state.up;
        orient(
            route.direction,
            &mut up,
            &mut matrix,
            distance,
            false,
            world.ground(position)?,
        );
        let velocity = if state.previous_position.zero() || distance == 0. || dt == 0. {
            V::default()
        } else {
            position
                .sub(state.previous_position)
                .unit_copy()
                .scale(f(distance / dt))
        };
        let speed = velocity.length();
        let mut active = state.contacting;
        let mut deadline = state.contact_deadline;
        let mut displacement = V::default();
        if speed >= 0. && speed <= 100. {
            if active {
                if deadline == 0 {
                    deadline = now.wrapping_add(1500);
                }
                if deadline < now {
                    deadline = 0;
                    active = false;
                }
            }
            if active && deadline != 0 {
                let remaining = f(deadline.wrapping_sub(now) as f64);
                let strength = f(
                    f(f(state.contact_strength) * f(self.parameters.collide_factor))
                        * f(f(remaining * f(1.3)) / 750.),
                );
                displacement = state.contact_direction.scale(strength).scale(dt);
            }
        }
        let pushed = displacement.length() > 0.;
        if pushed {
            let displaced = position.add(displacement);
            orient(
                displaced.sub(state.previous_position),
                &mut up,
                &mut matrix,
                distance,
                true,
                world.ground(displaced)?,
            );
        }
        let (roads, obstacles) = world.contacts(self, position, &matrix)?;
        let collision = resolve(
            &state,
            velocity,
            axis(&matrix, 1).scale(-1.),
            active,
            deadline,
            &roads,
            &obstacles,
        );
        if pushed {
            if collision.hard {
                position = state.previous_position;
                displacement = collision.displacement;
            } else {
                position = position.add(position.sub(state.previous_position).scale(f(0.3)));
                displacement = displacement.add(collision.displacement);
            }
        } else {
            displacement = collision.displacement;
        }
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
        state.direction = axis(&matrix, 1);
        state.speed = collision.speed;
        state.contacting = collision.contacting;
        state.contact_deadline = collision.deadline;
        state.lateral_decay = collision.lateral_decay;
        self.state = state;
        Ok(())
    }
    fn relocate(
        &mut self,
        paths: &[Path],
        world: &impl AiQueries,
        random: &mut u32,
        total_laps: u32,
    ) -> Result<()> {
        self.path = next_random(random) as usize % paths.len();
        self.relocate_selected(&paths[self.path], world, total_laps)
    }
    pub fn relocate_selected(
        &mut self,
        path: &Path,
        world: &impl AiQueries,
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
            if world.ray(point, 1., -6., true)?.is_some() {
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
    pub fn course_with(&mut self, time: u32, queries: &impl AiQueries) -> Result<()> {
        if self.items.stunned(time) {
            return Ok(());
        }
        let current = self.state.position.course();
        let job =
            queries.route_begin(self.actor, self.course_position.values(), current.values())?;
        loop {
            match queries.route_step(job) {
                Ok(core::route::RouteStep::Complete) => break,
                _ => {
                    let _ = queries.route_cancel(job);
                    return Err("AI route handler requires empty admitted surface");
                }
            }
        }
        self.course_position = current;
        self.wrong_way_with(time, queries)
    }
    pub fn wrong_way_with(&self, time: u32, queries: &impl AiQueries) -> Result<()> {
        let mut route = self.route_with(queries)?;
        let forward = axis(&self.state.matrix, 1).scale(-1.);
        let velocity = self.state.velocity;
        let directions = queries.route_directions(self.actor)?;
        let mut wrong = !directions.is_empty();
        for (next, prev) in directions {
            let next = V::read(&next).ai();
            let prev = V::read(&prev).ai();
            let direction = next.sub(prev).unit_copy();
            if direction.dot(forward) > -0.5
                || velocity.dot(velocity) < 5.
                || direction.dot(velocity.unit_copy()) > -0.5
            {
                wrong = false;
            }
        }
        if !wrong {
            if route[5] != 0. {
                route[8] = time as f64;
            }
            route[5] = 0.;
            route[6] = 0.;
        } else if route[6] == 0. {
            route[6] = time as f64;
        } else if route[5] == 0. && time.wrapping_sub(route[6] as u32) > 1000 {
            let anchor = if route[8] != 0. && time.wrapping_sub(route[8] as u32) < 5000 {
                time.wrapping_sub((route[8] as u32).wrapping_sub(route[7] as u32))
            } else {
                time
            };
            route[5] = anchor as f64;
            route[7] = anchor as f64;
        }
        queries.route_replace(self.actor, route)
    }
    pub fn register_with(&mut self, ids: &[u32], queries: &impl AiQueries) -> Result<()> {
        for id in ids {
            let (radius, center) = queries.obstacle_bounds(*id)?;
            let center = V::read(&center).ai();
            let range = f(f(radius * 4.) + 2.);
            let delta = self.state.position.sub(center);
            if delta.dot(delta) < f(range * range) {
                self.obstacles.insert(*id);
            }
        }
        Ok(())
    }
    fn contact_with(
        &mut self,
        now: u32,
        start: Option<u32>,
        total_laps: u32,
        local_active: bool,
        half: [f64; 2],
        peer: &mut Option<u32>,
        deadline: &mut u32,
        queries: &impl AiQueries,
    ) -> Result<()> {
        if start.is_none_or(|t| now < t)
            || !local_active
            || self.items.stunned(now)
            || !self.state.eligible
            || self.state.hidden
            || self.route_with(queries)?[1] > total_laps as f64
        {
            return Ok(());
        }
        let body = queries.physics(|phase| Ok(phase.body()))?;
        let position = V::read(&body.position).ai();
        let velocity = V::read(&body.velocity).ai();
        if !(self.state.position.sub(position).length() < f(self.half_width + self.half_length)) {
            return Ok(());
        }
        let human_axes = [
            V::read(&body.right).ai(),
            V::read(&body.forward).scale(-1.).ai(),
            V::read(&body.up).ai(),
        ];
        let ai_axes = [
            axis(&self.state.matrix, 0),
            axis(&self.state.matrix, 1),
            axis(&self.state.matrix, 2),
        ];
        if !boxes_overlap(
            position,
            &human_axes,
            [half[0], half[1], 1.],
            self.state.position,
            &ai_axes,
            [f(self.half_width * f(1.1)), f(self.half_length * 2.), 1.],
        ) || *peer == Some(self.actor)
        {
            if *deadline < now {
                *peer = None;
                *deadline = 0;
            }
            return Ok(());
        }
        let human_direction = position.sub(self.state.position).unit();
        let human_velocity = velocity.dot(human_direction);
        let ai_speed = self.state.velocity.dot(human_direction).abs();
        let direction = self.state.position.sub(position).unit();
        let strength = collision_delta(
            self.state.velocity.dot(direction),
            velocity.dot(direction).abs(),
            100.,
        );
        self.state.contacting = true;
        self.state.contact_deadline = 0;
        self.state.contact_direction = direction;
        self.state.contact_strength = strength;
        self.state.speed = f(self.state.speed * self.parameters.collide_speed_down);
        let delta = human_direction
            .scale(collision_delta(
                human_velocity,
                ai_speed,
                self.parameters.collide_mass,
            ))
            .course();
        let result = V::read(&body.velocity).add(delta);
        queries.physics(|phase| {
            phase.set_velocity(result.values());
            Ok(())
        })?;
        *peer = Some(self.actor);
        *deadline = now.wrapping_add(300);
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
