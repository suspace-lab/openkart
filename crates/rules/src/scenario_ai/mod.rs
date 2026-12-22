//! Scenario AI kart fleet in the existing App/core World. Source configuration
//! is retained once; coordinator hooks never transfer per-actor state.
mod actor;
mod collision;
mod command;
use crate::ai::{
    self as shared, axis, basis, f, AiQueries, Driver as PathDriver, Environment, Hit, Initial,
    Parameters, Path, V,
};
pub use collision::*;
use openkart_simulation::app_runtime as core;
use serde::{Deserialize, Serialize};
#[cfg(any(test, feature = "test-fixtures"))]
use serde_json::json;
use serde_json::Value;
use std::collections::{BTreeSet, VecDeque};
mod view;
use view::{ActorBody, ScenarioPose, ScenarioSample, ScenarioState};
pub use view::{RouteObservation, ScenarioInfo, ScenarioObservation};
type Result<T, E = &'static str> = std::result::Result<T, E>;

pub trait ScenarioItems {
    fn apply_force_zone(&mut self, actor: usize, at: f64, life: f64) -> Result<()>;
    fn road_tag(&mut self, actor: usize) -> Result<String>;
    fn placements(&mut self, actor: usize, kind: PlacementKind) -> Result<ItemPlacements>;
    fn take_school_road_cast(&mut self) -> Result<Option<SchoolRoadCast>>;
    fn assign_traps(&mut self, actors: [usize; 4]) -> Result<()>;
    fn claim_trap(&mut self, actor: usize) -> Result<Option<TrapClaim>>;
    fn clear_support_slowdown(&mut self, owner: &str) -> Result<()>;
}

#[derive(Clone, Copy)]
pub enum PlacementKind {
    Ground,
    Mines,
}

#[derive(Clone, Copy)]
pub enum SchoolRoadItem {
    TimeBomb,
    Ufo,
    Mines,
    Banana,
}

pub(crate) enum SchoolRoadAction {
    Cast(SchoolRoadItem),
    Boost,
}

impl SchoolRoadAction {
    pub(crate) fn from_surface(tag: &str) -> Option<Self> {
        let label = tag.strip_prefix("event:").unwrap_or(tag);
        let item = match label {
            "swaterbomb" => SchoolRoadItem::TimeBomb,
            "ufo" => SchoolRoadItem::Ufo,
            "trap1" => SchoolRoadItem::Mines,
            label if label.starts_with("trap") || label.starts_with("banana") => {
                SchoolRoadItem::Banana
            }
            label if label.starts_with("boostAI") => return Some(Self::Boost),
            _ => return None,
        };
        Some(Self::Cast(item))
    }
}

#[derive(Clone)]
pub struct SchoolRoadCast {
    pub item: SchoolRoadItem,
    pub at: u32,
    pub positions: VecDeque<[f64; 3]>,
}

#[derive(Clone, Copy)]
struct SchoolRoadEntry {
    item: SchoolRoadItem,
    at: u32,
    position: V,
    matrix: [f64; 9],
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum ItemPlacements {
    Ground(Option<[f64; 3]>),
    Mines([Option<[f64; 3]>; 3]),
}

impl ItemPlacements {
    pub fn into_points(self) -> Result<Vec<[f64; 3]>> {
        let points: Vec<_> = match self {
            Self::Ground(point) => point.into_iter().collect(),
            Self::Mines(points) => points.into_iter().flatten().collect(),
        };
        if points.iter().flatten().any(|value| !value.is_finite()) {
            return Err("Invalid scenario item placement");
        }
        Ok(points)
    }
}

#[derive(Serialize)]
pub struct TrapClaim {
    pub choices: u32,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActorSource {
    pub speed: f64,
    pub accel: f64,
    pub start_tick: i32,
    #[serde(default)]
    pub start_slot: Option<usize>,
    #[serde(default)]
    pub team: u32,
    pub mass: f64,
    pub half_width: f64,
    pub half_length: f64,
    #[serde(default)]
    pub ex: bool,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Configuration {
    pub drivers: Vec<ActorSource>,
    pub total_laps: u32,
    pub start: Start,
    #[serde(default)]
    pub paths: Vec<Path>,
    #[serde(default)]
    pub moving_roads: Vec<u32>,
    #[serde(default)]
    pub obstacles: Vec<u32>,
    #[serde(default)]
    pub road_surfaces: Vec<String>,
    #[serde(default)]
    pub surfaces: Vec<String>,
    #[serde(default)]
    pub exam: String,
}
impl Configuration {
    fn school_team(&self) -> bool {
        matches!(self.exam.as_str(), "school-15" | "school-26")
    }
}
#[derive(Clone, Deserialize)]
pub struct Start {
    pub position: V,
    pub forward: V,
    pub up: V,
}
pub struct Actor {
    source: ActorSource,
    shared: PathDriver,
    last: Option<u32>,
    boost: Option<u32>,
    boost_ms: u32,
    pull: Option<V>,
    school_roads: VecDeque<SchoolRoadEntry>,
    recovery: Option<u32>,
    stuck: Option<u32>,
    stuck_position: V,
    previous: V,
    fall_speed: f64,
    contact: Option<u32>,
    contact_direction: V,
    contact_strength: f64,
    contact_peer: Option<usize>,
    slow_until: u32,
    shrink_until: u32,
    stun_until: u32,
    /// Active item target-slowdown factors (UFO, area UFO, oil contact), keyed
    /// by effect label.
    item_factors: Vec<(String, u32)>,
    oil_until: u32,
    oil_factor: f64,
    force_zone: Option<(f64, f64, V)>,
    effect: Option<Effect>,
    affect_basis: Option<[f64; 16]>,
    affect_seen: bool,
    view: shared::RenderView,
    // Extended-scenario actors retain a path state separately from the outer
    // actor pose.
    ex_observed: Option<shared::State>,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Effect {
    at: u32,
    until: u32,
    scene: u32,
    node: u32,
    banana: bool,
    #[serde(default)]
    fall: bool,
    anchor: [f64; 16],
}
struct ConfigurationPatch {
    obstacles: Option<Result<Vec<u32>>>,
    moving_roads: Option<Result<Vec<u32>>>,
    road_surfaces: Option<Result<Vec<String>>>,
    surfaces: Option<Result<Vec<String>>>,
}

impl ConfigurationPatch {
    fn read(value: &Value) -> Self {
        fn field<T: serde::de::DeserializeOwned>(
            value: &Value,
            key: &str,
            message: &'static str,
        ) -> Option<Result<T>> {
            value
                .get(key)
                .map(|value| serde_json::from_value(value.clone()).map_err(|_| message))
        }
        Self {
            obstacles: field(value, "obstacles", "Invalid scenario obstacles"),
            moving_roads: field(value, "movingRoads", "Invalid scenario roads"),
            road_surfaces: field(value, "roadSurfaces", "Invalid scenario road tags"),
            surfaces: field(value, "surfaces", "Invalid scenario route tags"),
        }
    }
}

enum ReceiveAction {
    Hit,
    Blocked,
    Other,
}

enum ScenarioItemState {
    HeadBand,
    Area,
    Other,
}

// Keep decoding failures with each field so admission and validation still
// report errors in command order.
enum ScenarioCommand<'a> {
    Configure(ConfigurationPatch),
    Initialize,
    Reset,
    Info,
    Observe,
    Receive {
        action: ReceiveAction,
        item: Option<u32>,
        targets: Vec<&'a str>,
    },
    ClearedUfo,
    Finish {
        now: Result<u32>,
        local: bool,
    },
    StoryTick(Result<u32>),
    DiagnosticHook {
        time: Result<u32>,
        base: Result<u32>,
        stage: Result<u64>,
        stop: bool,
    },
    ObservePose(Result<usize>),
    Sample {
        actor: Result<usize>,
        time: Result<u32>,
    },
    Boost {
        actor: Result<usize>,
        time: Result<u32>,
        life: u32,
    },
    Pull {
        actor: Result<usize>,
        velocity: Result<V>,
    },
    Slow {
        actor: Result<usize>,
        until: Result<u32>,
    },
    Item {
        actor: Result<usize>,
        item: Result<u32>,
        until: Result<u32>,
        at: Option<u32>,
        state: ScenarioItemState,
        event: i64,
    },
    ClearItem {
        actor: Result<usize>,
        item: Result<u32>,
    },
    Affect {
        actor: Result<usize>,
        effect: Result<Effect>,
    },
    ForceZone {
        actor: Result<usize>,
        at: Result<f64>,
        life: Result<f64>,
    },
    Pose {
        actor: Result<usize>,
        position: Result<V>,
    },
    RouteTag(Result<usize>),
    Placement {
        actor: Result<usize>,
        ground_item: bool,
    },
    TrapAssignments(Option<Result<[usize; 4]>>),
    Trap {
        actor: Result<usize>,
        active: bool,
    },
    Support {
        owner: &'a str,
        clears_slowdown: bool,
    },
    Target {
        owner: &'a str,
        item: Option<u32>,
        requested: &'a str,
    },
    Team(&'a str),
    Unknown,
}

#[derive(Serialize)]
#[serde(untagged)]
enum ScenarioReply {
    Empty,
    Info(ScenarioInfo),
    Observations(Vec<ScenarioObservation>),
    Pose(ScenarioPose),
    Sample(ScenarioSample),
    RouteTag(String),
    Placements(ItemPlacements),
    TrapAssigned(bool),
    Trap(Option<TrapClaim>),
    Support(Vec<String>),
    Target(Option<String>),
    Team(Option<u32>),
}

/// Runtime descriptor decoded before entering a scenario actor scope.
pub struct ScenarioRequest<'a>(ScenarioCommand<'a>);

impl<'a> ScenarioRequest<'a> {
    pub fn from_wire(value: &'a Value) -> Self {
        Self(ScenarioCommand::read(value))
    }
}

#[derive(Serialize)]
#[serde(transparent)]
pub struct ScenarioResponse(ScenarioReply);

struct ScenarioTarget {
    id: String,
    team: u32,
    lap: f64,
    progress: f64,
}

impl ScenarioTarget {
    fn read(id: String, team: u32, route: [f64; 9]) -> Self {
        Self {
            id,
            team,
            lap: route[1],
            progress: route[4],
        }
    }
}

impl<'a> ScenarioCommand<'a> {
    fn initializes_actors(&self) -> bool {
        matches!(
            self,
            Self::Initialize
                | Self::StoryTick(_)
                | Self::DiagnosticHook { .. }
                | Self::ObservePose(_)
                | Self::Sample { .. }
                | Self::Boost { .. }
                | Self::Pull { .. }
                | Self::Slow { .. }
                | Self::Item { .. }
                | Self::ClearItem { .. }
                | Self::Affect { .. }
                | Self::Pose { .. }
        )
    }

    fn read(command: &'a Value) -> Self {
        let op = command["op"].as_str().unwrap_or("");
        let index = |error: &'static str| {
            crate::json_number::u32(&command["index"])
                .map(|index| index as usize)
                .ok_or(error)
        };
        let actor = || index("Missing scenario actor");
        let item = || crate::json_number::u32(&command["item"]);
        let time = || checked_time(command, "time");
        let until = || checked_time(command, "until");
        match op {
            "configure" => Self::Configure(ConfigurationPatch::read(&command["config"])),
            "initialize" => Self::Initialize,
            "reset" => Self::Reset,
            "info" => Self::Info,
            "observe" => Self::Observe,
            "receive" => Self::Receive {
                action: match command["action"].as_str() {
                    Some("hit") => ReceiveAction::Hit,
                    Some("blocked") => ReceiveAction::Blocked,
                    _ => ReceiveAction::Other,
                },
                item: item(),
                targets: command["targets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect(),
            },
            "cleared-ufo" => Self::ClearedUfo,
            "finish" => Self::Finish {
                now: time(),
                local: command["local"] == true,
            },
            "story-tick" => Self::StoryTick(time()),
            "diagnostic-hook" => Self::DiagnosticHook {
                time: time(),
                base: checked_time(command, "base"),
                stage: command["stage"]
                    .as_u64()
                    .ok_or("Missing scenario diagnostic stage"),
                stop: command["stop"] == true,
            },
            "observe-pose" => Self::ObservePose(actor()),
            "sample" => Self::Sample {
                actor: actor(),
                time: time(),
            },
            "boost" => Self::Boost {
                life: command["life"]
                    .as_u64()
                    .and_then(|n| n.try_into().ok())
                    .unwrap_or(3000),
                actor: actor(),
                time: time(),
            },
            "pull" => Self::Pull {
                actor: actor(),
                velocity: vector(&command["velocity"]),
            },
            "slow" => Self::Slow {
                actor: actor(),
                until: until(),
            },
            "item" => Self::Item {
                actor: actor(),
                item: item().ok_or("Missing scenario item"),
                until: until(),
                at: crate::json_number::u32(&command["at"]),
                state: match command["state"].as_str() {
                    Some("HeadBandAffect") => ScenarioItemState::HeadBand,
                    Some("AreaAffect") => ScenarioItemState::Area,
                    _ => ScenarioItemState::Other,
                },
                event: command["eventId"].as_i64().unwrap_or(-1),
            },
            "clear-item" => Self::ClearItem {
                actor: actor(),
                item: item().ok_or("Missing scenario item"),
            },
            "affect" => Self::Affect {
                actor: actor(),
                effect: serde_json::from_value(command["effect"].clone())
                    .map_err(|_| "Invalid scenario affect"),
            },
            "force-zone" => Self::ForceZone {
                actor: index("Invalid force-zone actor"),
                at: command["at"].as_f64().ok_or("Missing force-zone time"),
                life: command["life"]
                    .as_f64()
                    .filter(|value| *value > 0.)
                    .ok_or("Invalid force-zone life"),
            },
            "pose" => Self::Pose {
                actor: actor(),
                position: vector(&command["position"]),
            },
            "route-tag" => Self::RouteTag(index("Invalid route-tag actor")),
            "mine-placements" | "ground-item-placement" => Self::Placement {
                actor: index("Invalid mine actor"),
                ground_item: op == "ground-item-placement",
            },
            "trap-assignments" => {
                Self::TrapAssignments((!command["actors"].is_null()).then(|| {
                    serde_json::from_value(command["actors"].clone())
                        .map_err(|_| "Invalid L1 trap assignments")
                }))
            }
            "trap" => Self::Trap {
                actor: index("Invalid trap actor"),
                active: command["phase"] == 2,
            },
            "support" => Self::Support {
                owner: command["owner"].as_str().unwrap_or("local"),
                clears_slowdown: command["item"] == 12,
            },
            "target" => Self::Target {
                owner: command["actorId"].as_str().unwrap_or(""),
                item: item(),
                requested: command["targetId"].as_str().unwrap_or(""),
            },
            "team" => Self::Team(command["id"].as_str().unwrap_or("")),
            _ => Self::Unknown,
        }
    }
}

pub struct ScenarioFleet {
    config: std::sync::Arc<Configuration>,
    actors: shared::storage::Actors<Actor>,
    ready: bool,
    pub contacts: u32,
    peer_at: Option<u32>,
    human_at: Vec<Option<u32>>,
    finishes: Vec<(String, u32)>,
    hits: BTreeSet<String>,
    protected: bool,
    cleared_ufo: bool,
    winner: Option<String>,
    trap_actors: Option<[usize; 4]>,
}
pub type ScenarioActor = shared::storage::ActorColumns<Actor>;
#[derive(bevy_ecs::system::SystemParam)]
pub struct ScenarioParams<'w, 's> {
    actors: shared::storage::ActorParams<'w, 's, Actor>,
}
impl ScenarioParams<'_, '_> {
    pub fn actor_input(
        &mut self,
        fleet: &ScenarioFleet,
        actor: u32,
        time: u32,
        affect: Option<[f64; 16]>,
    ) -> Option<[f64; 64]> {
        let mut rows = self.actors.phase(&fleet.actors).ok()?;
        let row = &mut **rows.get_mut(actor.checked_sub(1)? as usize)?;
        let status = if row.boosted(time) { 1 } else { 0 };
        let affect = row.item_basis(time, affect);
        Some(
            row.view
                .input_with_affect(&row.shared.state, time, status, affect),
        )
    }
    pub fn pose(&self, fleet: &ScenarioFleet, actor: u32) -> Option<([f64; 3], [[f64; 3]; 3])> {
        let state = &self
            .actors
            .get(&fleet.actors, actor.checked_sub(1)? as usize)?
            .shared
            .state;
        Some((
            state.position.values(),
            std::array::from_fn(|i| axis(&state.matrix, i).values()),
        ))
    }
    pub fn hook<K: core::Kernel>(
        &mut self,
        fleet: &mut ScenarioFleet,
        stage: u32,
        now: u32,
        base: u32,
        phase: u32,
        passed: Option<bool>,
        driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
    ) -> Result<()> {
        let config = fleet.config.clone();
        let interaction = driver.interaction;
        fleet.hook_with(
            &mut self.actors,
            &world_with(&config, driver.kernel()),
            stage,
            now,
            base,
            phase,
            passed,
            interaction,
        )
    }
    pub fn info<K: core::Kernel>(
        &mut self,
        fleet: &ScenarioFleet,
        kernel: &mut K,
    ) -> Result<ScenarioInfo> {
        fleet.info_with(&mut self.actors, &world_with(&fleet.config, kernel))
    }
    pub fn observe<K: core::Kernel>(
        &mut self,
        fleet: &ScenarioFleet,
        kernel: &mut K,
    ) -> Result<Vec<ScenarioObservation>> {
        fleet.observe_with(&mut self.actors, &world_with(&fleet.config, kernel))
    }
    pub fn restart<K: core::Kernel>(
        &mut self,
        fleet: &mut ScenarioFleet,
        kernel: &mut K,
    ) -> Result<Vec<ScenarioObservation>> {
        let mut actors = self.actors.phase(&fleet.actors)?;
        if !fleet.ready || actors.len() != fleet.config.drivers.len() {
            return Err("Scenario actors require cold initialization");
        }
        let starts = fleet.starting_actors(&world_with(&fleet.config, &mut *kernel))?;
        for (actor, start) in actors.iter_mut().zip(starts) {
            **actor = start;
        }
        drop(actors);
        fleet.reset_results();
        self.observe(fleet, kernel)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn command<K: core::Kernel>(
        &mut self,
        fleet: &mut ScenarioFleet,
        kernel: &mut K,
        cmd: &Value,
    ) -> Result<Value> {
        self.command_decoded(fleet, kernel, ScenarioCommand::read(cmd))
            .map(|reply| json!(reply))
    }

    fn command_decoded<K: core::Kernel>(
        &mut self,
        fleet: &mut ScenarioFleet,
        kernel: &mut K,
        command: ScenarioCommand<'_>,
    ) -> Result<ScenarioReply> {
        let config = fleet.config.clone();
        fleet.command_with(&mut self.actors, &world_with(&config, kernel), command)
    }

    pub fn with_items<K: core::Kernel, T>(
        &mut self,
        fleet: &mut ScenarioFleet,
        kernel: &mut K,
        run: impl FnOnce(&mut dyn ScenarioItems) -> Result<T>,
    ) -> Result<T> {
        let config = fleet.config.clone();
        run(&mut ScenarioItemAccess {
            fleet,
            access: &mut self.actors,
            world: &world_with(&config, kernel),
        })
    }
}

fn with_scenario_kernel<T>(
    world: &mut bevy_ecs::world::World,
    run: impl FnOnce(&mut ScenarioParams<'_, '_>, &mut core::KernelParams<'_, '_>) -> Result<T>,
) -> Result<T> {
    let mut state =
        bevy_ecs::system::SystemState::<(ScenarioParams, core::KernelParams)>::new(world);
    let (mut params, mut kernel) = state.get_mut(world);
    run(&mut params, &mut kernel)
}

struct ScenarioItemAccess<'f, 'w, A, K: core::Kernel> {
    fleet: &'f mut ScenarioFleet,
    access: &'f mut A,
    world: &'f ScenarioWorld<'w, K>,
}

impl<A: shared::storage::Access<Actor>, K: core::Kernel> ScenarioItems
    for ScenarioItemAccess<'_, '_, A, K>
{
    fn apply_force_zone(&mut self, actor: usize, at: f64, life: f64) -> Result<()> {
        self.fleet.apply_force_zone(self.access, actor, at, life)
    }

    fn road_tag(&mut self, actor: usize) -> Result<String> {
        self.fleet.item_road_tag(self.access, self.world, Ok(actor))
    }

    fn placements(&mut self, actor: usize, kind: PlacementKind) -> Result<ItemPlacements> {
        self.fleet
            .item_placements(self.access, self.world, actor, kind)
    }
    fn take_school_road_cast(&mut self) -> Result<Option<SchoolRoadCast>> {
        self.fleet.take_school_road_cast(self.access, self.world)
    }

    fn assign_traps(&mut self, actors: [usize; 4]) -> Result<()> {
        self.fleet.assign_traps(actors)
    }

    fn claim_trap(&mut self, actor: usize) -> Result<Option<TrapClaim>> {
        self.fleet.claim_trap(self.access, self.world, actor, true)
    }

    fn clear_support_slowdown(&mut self, owner: &str) -> Result<()> {
        self.fleet.support(self.access, owner, true).map(drop)
    }
}
// Retain authored moving/static ordering, nearest fraction ties, source normals
// and shared scratch. Batched queries can change collision/ground selection;
// validate dynamic ray/OBB behavior and isolated CPU tails first.
struct ScenarioWorld<'a, K: core::Kernel> {
    base: Environment<'a, K>,
}
impl<K: core::Kernel> ScenarioWorld<'_, K> {
    fn course_ray(&self, origin: V, direction: V) -> Result<Option<Hit>> {
        let mut selected = self.base.static_ray(origin, direction)?;
        for id in self.base.moving {
            if let Some(hit) = self.base.dynamic_ray(*id, origin, direction)? {
                if selected.as_ref().is_none_or(|s| hit.fraction <= s.fraction) {
                    selected = Some(hit)
                }
            }
        }
        for id in self.base.obstacles {
            if let Some(hit) = self.base.dynamic_ray(*id, origin, direction)? {
                if selected.as_ref().is_none_or(|s| hit.fraction < s.fraction) {
                    selected = Some(hit);
                }
            }
        }
        Ok(selected)
    }
}
impl<K: core::Kernel> AiQueries for ScenarioWorld<'_, K> {
    type Kernel = K;
    fn with_kernel<R>(&self, run: impl FnOnce(&mut K) -> Result<R>) -> Result<R> {
        self.base.with_kernel(run)
    }

    fn ray(&self, p: V, h: f64, d: f64, _world: bool) -> Result<Option<Hit>> {
        self.course_ray(
            p.add(V::new(0., 0., h)).course(),
            V::new(0., 0., d).course(),
        )
    }
    fn contacts(&self, driver: &PathDriver, p: V, m: &[f64; 9]) -> Result<(Vec<V>, Vec<(V, V)>)> {
        self.base.contacts(driver, p, m)
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
fn world(config: &Configuration) -> ScenarioWorld<'_, core::LegacyKernel> {
    world_with(config, core::LegacyKernel)
}
fn world_with<K: core::Kernel>(config: &Configuration, kernel: K) -> ScenarioWorld<'_, K> {
    ScenarioWorld {
        base: Environment {
            kernel: std::cell::RefCell::new(kernel),
            moving: &config.moving_roads,
            obstacles: &config.obstacles,
            surfaces: &config.road_surfaces,
        },
    }
}
fn slot(index: usize) -> f64 {
    f(if index & 1 != 0 {
        -(((index >> 1) + 1) as f64)
    } else {
        (index >> 1) as f64
    } * f(2.))
}
fn checked_time(v: &Value, key: &str) -> Result<u32> {
    v[key]
        .as_u64()
        .filter(|n| *n <= u32::MAX as u64)
        .map(|n| n as u32)
        .ok_or("Invalid AI clock")
}
fn vector(v: &Value) -> Result<V> {
    serde_json::from_value(v.clone()).map_err(|_| "Invalid AI vector")
}
impl ScenarioFleet {
    pub fn new(config: Configuration) -> Result<Self> {
        if config.drivers.is_empty()
            || config.drivers.len() > 7
            || config.total_laps == 0
            || config
                .paths
                .iter()
                .any(|p| p.points.len() < 19 || p.points.len() > 65536)
            || config.drivers.iter().any(|d| {
                ![d.speed, d.accel, d.mass, d.half_width, d.half_length]
                    .iter()
                    .all(|v| v.is_finite() && *v > 0.)
                    || d.ex && config.paths.is_empty()
            })
            || config
                .drivers
                .iter()
                .enumerate()
                .try_fold(0u8, |slots, (index, driver)| {
                    let bit =
                        1u8.checked_shl(driver.start_slot.unwrap_or(index).try_into().ok()?)?;
                    (slots & bit == 0).then_some(slots | bit)
                })
                .is_none()
        {
            return Err("Invalid scenario AI source");
        }
        let count = config.drivers.len();
        Ok(Self {
            config: std::sync::Arc::new(config),
            actors: shared::storage::Actors::new(),
            ready: false,
            contacts: 0,
            peer_at: None,
            human_at: vec![None; count],
            finishes: vec![],
            hits: BTreeSet::new(),
            protected: false,
            cleared_ufo: false,
            winner: None,
            trap_actors: None,
        })
    }
    fn configure_patch(&mut self, patch: ConfigurationPatch) -> Result<()> {
        if self.ready {
            return Err("Scenario configuration already admitted");
        }
        let config = std::sync::Arc::make_mut(&mut self.config);
        if let Some(obstacles) = patch.obstacles {
            config.obstacles = obstacles?;
        }
        if let Some(roads) = patch.moving_roads {
            config.moving_roads = roads?;
        }
        if let Some(tags) = patch.road_surfaces {
            config.road_surfaces = tags?;
        }
        if let Some(tags) = patch.surfaces {
            config.surfaces = tags?;
        }
        Ok(())
    }
    pub fn accepts_surface(tag: &str) -> bool {
        tag.strip_prefix("boostAI")
            .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
    }
    pub fn surface(&mut self, tag: &str, _time: u32) -> Result<bool> {
        Ok(Self::accepts_surface(tag.split(':').next().unwrap_or("")))
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn initialize(&mut self) -> Result<()> {
        if self.ready {
            return Ok(());
        }
        for actor in self.admission_rows(&world(&self.config))? {
            self.actors.push(actor);
        }
        self.ready = true;
        Ok(())
    }

    fn initialize_in_world(&mut self, world: &mut bevy_ecs::world::World) -> Result<()> {
        self.actors.check_world(world)?;
        if self.ready {
            return Ok(());
        }
        let rows = core::with_kernel(world, |kernel| {
            self.admission_rows(&world_with(&self.config, kernel))
        })?;
        for actor in rows {
            self.actors.push_in(world, actor);
        }
        self.ready = true;
        Ok(())
    }

    fn admission_rows<K: core::Kernel>(
        &self,
        queries: &ScenarioWorld<'_, K>,
    ) -> Result<Vec<Actor>> {
        queries.with_kernel(|k| {
            k.route(|phase| phase.validate_surface_bindings(&self.config.surfaces))
        })?;
        queries.base.validate_bindings()?;
        self.starting_actors(queries)
    }

    fn starting_actors<K: core::Kernel>(&self, w: &ScenarioWorld<'_, K>) -> Result<Vec<Actor>> {
        let start = &self.config.start;
        let forward = start.forward.ai();
        let up = start.up.ai();
        let right = forward.cross(up).scale(-1.);
        let matrix = basis(right, forward.scale(-1.), up);
        let mut actors = Vec::with_capacity(self.config.drivers.len());
        for (index, source) in self.config.drivers.iter().cloned().enumerate() {
            // Use the authored grid slot with alternating two-metre spacing.
            let grid = start.position.add(
                right
                    .course()
                    .scale(slot(source.start_slot.unwrap_or(index))),
            );
            let origin = V::new(grid.x, f(grid.y + 10.), grid.z);
            let direction = V::new(0., -100., 0.);
            let position = if let Some(hit) = w.course_ray(origin, direction)? {
                origin.add(direction.scale(hit.fraction)).ai()
            } else {
                grid.ai()
            };
            let actor = index as u32 + 1;
            w.with_kernel(|k| {
                k.route(|phase| phase.initialize(actor, position.course().values()))
            })?;
            let mut shared = PathDriver::shared(Initial {
                player_id: format!("ai-{index}"),
                actor,
                parameters: Parameters {
                    acceleration: source.accel,
                    base_speed: source.speed,
                    booster_acceleration_multiplier: 1.,
                    booster_check_gap: 0,
                    booster_duration: 3000,
                    target_rank: 0,
                    corner_low: f(0.7),
                    collide_factor: 1.,
                    collide_speed_down: 1.,
                    collide_mass: source.mass,
                },
                position,
                matrix,
                up: V::new(0., 0., 1.),
                path_number: if self.config.paths.is_empty() {
                    0
                } else {
                    index % self.config.paths.len()
                },
                now: 0,
                half_width: source.half_width,
                half_length: source.half_length,
            });
            shared.state.previous_position = position;
            let ex_observed = source.ex.then(|| shared.state.clone());
            actors.push(Actor {
                source,
                shared,
                last: None,
                boost: None,
                boost_ms: 3000,
                pull: None,
                school_roads: VecDeque::new(),
                recovery: None,
                stuck: None,
                stuck_position: position,
                previous: position.course(),
                fall_speed: 0.,
                contact: None,
                contact_direction: V::default(),
                contact_strength: 0.,
                contact_peer: None,
                slow_until: 0,
                shrink_until: 0,
                stun_until: 0,
                item_factors: Vec::new(),
                oil_until: 0,
                oil_factor: 1.,
                force_zone: None,
                effect: None,
                affect_basis: None,
                affect_seen: false,
                view: shared::RenderView::default(),
                ex_observed,
            });
        }
        Ok(actors)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn reset(&mut self) -> Result<()> {
        core::with_ecs_world(|world| self.reset_in_world(world))
    }
    fn reset_in_world(&mut self, world: &mut bevy_ecs::world::World) -> Result<()> {
        self.actors.clear_in(world)?;
        self.ready = false;
        self.reset_results();
        Ok(())
    }
    fn reset_results(&mut self) {
        self.contacts = 0;
        self.peer_at = None;
        self.human_at.fill(None);
        self.finishes.clear();
        self.hits.clear();
        self.protected = false;
        self.cleared_ufo = false;
        self.winner = None;
        self.trap_actors = None;
    }
    fn admit<A: shared::storage::Access<Actor>>(&mut self, access: &A) -> Result<()> {
        if self.ready {
            return Ok(());
        }
        // Actor creation/reset is an explicit cold admission API. Scheduled
        // hooks only run after that admission, never loan a World via TLS.
        if access.native() {
            return Err("Scenario actors require cold initialization");
        }
        #[cfg(any(test, feature = "test-fixtures"))]
        return self.initialize();
        #[cfg(not(any(test, feature = "test-fixtures")))]
        Err("Scenario actors require cold initialization")
    }
    fn hook_with<A: shared::storage::Access<Actor>, K: core::Kernel>(
        &mut self,
        access: &mut A,
        w: &ScenarioWorld<'_, K>,
        stage: u32,
        now: u32,
        base: u32,
        phase: u32,
        passed: Option<bool>,
        interaction: bool,
    ) -> Result<()> {
        self.admit(access)?;
        let mut actors = access.phase(&self.actors)?;
        match stage {
            0 => {
                if (1..=3).contains(&phase) {
                    for (index, actor) in actors.iter_mut().enumerate() {
                        actor.update(
                            &self.config,
                            w,
                            index,
                            now,
                            base,
                            phase == 3 && passed == Some(false),
                        )?
                    }
                }
            }
            1 => {
                for actor in actors.iter_mut() {
                    actor.course(&self.config, now, w)?
                }
            }
            2 => {
                for (index, actor) in actors.iter_mut().enumerate() {
                    if phase == 2
                        && now as f64 >= base as f64 - actor.source.start_tick as f64
                        && self.human_at[index] != Some(now)
                    {
                        self.human_at[index] = Some(now);
                        if actor.contact_human(now, self.config.total_laps, interaction, w)? {
                            self.contacts = self.contacts.wrapping_add(1)
                        }
                    }
                }
                if phase == 2
                    && self.peer_at != Some(now)
                    && actors
                        .iter()
                        .any(|a| now as f64 >= base as f64 - a.source.start_tick as f64)
                {
                    self.peer_at = Some(now);
                    for i in 0..actors.len() {
                        for j in i + 1..actors.len() {
                            let (left, right) = actors.split_at_mut(j);
                            if now as f64 >= base as f64 - left[i].source.start_tick as f64
                                && now as f64 >= base as f64 - right[0].source.start_tick as f64
                            {
                                peer(
                                    &mut left[i],
                                    i,
                                    &mut right[0],
                                    j,
                                    now,
                                    self.config.total_laps,
                                    w,
                                )?;
                            }
                        }
                    }
                }
                for actor in actors.iter_mut() {
                    actor.shared.register_with(&self.config.obstacles, w)?;
                    actor.previous = actor.shared.state.position.course();
                }
            }
            _ => return Err("Invalid scenario hook"),
        }
        drop(actors);
        if stage == 2
            && phase == 2
            && (self.config.school_team()
                || matches!(self.config.exam.as_str(), "33" | "34" | "42" | "school-22"))
        {
            let finished = w.route_state(0)?[1] > self.config.total_laps as f64;
            self.command_with(
                access,
                w,
                ScenarioCommand::Finish {
                    now: Ok(now),
                    local: finished,
                },
            )?;
        }
        Ok(())
    }
    #[cfg(test)]
    pub fn actor_input(&mut self, actor: u32, time: u32) -> Option<[f64; 64]> {
        let mut actors = self.actors.phase().ok()?;
        let a = &mut **actors.get_mut(actor.checked_sub(1)? as usize)?;
        let status = if a.boosted(time) { 1 } else { 0 };
        let affect = a.item_basis(time, None);
        Some(
            a.view
                .input_with_affect(&a.shared.state, time, status, affect),
        )
    }
    pub fn pose(
        &self,
        world: &bevy_ecs::prelude::World,
        actor: u32,
    ) -> Option<(V, [[f64; 3]; 3], V)> {
        let a = self.actors.get(world, actor.checked_sub(1)? as usize)?;
        let s = &a.shared.state;
        Some((
            s.position,
            [
                axis(&s.matrix, 0).values(),
                axis(&s.matrix, 1).values(),
                axis(&s.matrix, 2).values(),
            ],
            s.velocity,
        ))
    }
    pub fn stats(&self, world: &bevy_ecs::prelude::World) -> [f64; 6] {
        [
            self.actors.len() as f64,
            self.config.paths.len() as f64,
            self.actors
                .iter(world)
                .filter(|a| a.effect.is_some())
                .count() as f64,
            self.finishes.len() as f64,
            self.trap_actors
                .map_or(0, |slots| slots.iter().filter(|&&slot| slot == 0).count())
                as f64,
            self.hits.len() as f64,
        ]
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn info(&self) -> Result<ScenarioInfo> {
        self.info_with(&mut shared::storage::LegacyAccess, &world(&self.config))
    }
    fn info_with<A: shared::storage::Access<Actor>>(
        &self,
        access: &mut A,
        w: &impl AiQueries,
    ) -> Result<ScenarioInfo> {
        let actors = access.phase(&self.actors)?;
        let finished = actors
            .iter()
            .map(|a| Ok(a.shared.route_with(w)?[1] > self.config.total_laps as f64))
            .collect::<Result<Vec<_>>>()?;
        let goals = match self.config.exam.as_str() {
            "33" => self.hits.contains("ai-0"),
            "34" => self.protected && self.cleared_ufo,
            // Latch local first place independently of the rocket hit events.
            "school-22" => self.winner.as_deref() == Some("local"),
            // Only roster entry 1 can set the first-place latch.
            "school-15" | "school-26" => self.winner.as_deref() == Some("ai-0"),
            "42" => self
                .winner
                .as_deref()
                .is_some_and(|id| self.team(id) == Some(0)),
            _ => true,
        };
        let failed = match self.config.exam.as_str() {
            "33" => self.finishes.iter().any(|(id, _)| id == "ai-0") && !self.hits.contains("ai-0"),
            "school-22" => self.winner.as_deref() == Some("ai-0"),
            "school-15" | "school-26" => self.winner.as_deref().is_some_and(|id| id != "ai-0"),
            "42" => self
                .winner
                .as_deref()
                .is_some_and(|id| self.team(id) != Some(0)),
            _ => finished.iter().any(|v| *v),
        };
        Ok(ScenarioInfo {
            contacts: self.contacts,
            failed,
            goals_met: goals,
            protected: self.protected,
            cleared_ufo: self.cleared_ufo,
            winner: self.winner.clone(),
            finishes: self.finishes.clone(),
            hits: self.hits.clone(),
        })
    }
    fn team(&self, id: &str) -> Option<u32> {
        if id == "local" {
            Some(0)
        } else {
            id.strip_prefix("ai-")?
                .parse::<usize>()
                .ok()
                .and_then(|i| self.config.drivers.get(i).map(|d| d.team))
        }
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn observe(&self) -> Result<Vec<ScenarioObservation>> {
        self.observe_with(&mut shared::storage::LegacyAccess, &world(&self.config))
    }
    fn observe_with<A: shared::storage::Access<Actor>>(
        &self,
        access: &mut A,
        w: &impl AiQueries,
    ) -> Result<Vec<ScenarioObservation>> {
        let actors = access.phase(&self.actors)?;
        let mut rows = vec![];
        for (index, a) in actors.iter().enumerate() {
            let s = &a.shared.state;
            let r = a.shared.route_with(w)?;
            let item_basis = openkart_simulation::kart_basis::basis(s.presentation_quaternion());
            rows.push(ScenarioObservation {
                index,
                position: s.position,
                rotation: [
                    V::read(&s.matrix),
                    V::read(&s.matrix[3..]),
                    V::read(&s.matrix[6..]),
                ],
                velocity: s.velocity,
                speed: s.speed,
                state: ScenarioState {
                    extended: a.ex_observed.clone(),
                    affect_basis: a.affect_seen.then_some(a.affect_basis),
                },
                boost_at: a.boost,
                slow_until: a.slow_until,
                previous_position: a.previous,
                contact_at: a.contact,
                force_stop: s.force_stop,
                item_right: [item_basis[0][0], item_basis[1][0], item_basis[2][0]],
                item_up: [item_basis[0][2], item_basis[1][2], item_basis[2][2]],
                item_active: a.effect.is_none() && a.last.unwrap_or_default() >= a.stun_until,
                route_actor: a.shared.actor,
                body: ActorBody {
                    position: s.position.values(),
                    matrix: s.matrix,
                    half: [a.source.half_width, a.source.half_length, 1.],
                },
                route: RouteObservation::read(&r),
            });
        }
        Ok(rows)
    }
    pub fn apply_in_world(
        &mut self,
        world: &mut bevy_ecs::world::World,
        request: ScenarioRequest<'_>,
    ) -> Result<ScenarioResponse> {
        let ScenarioRequest(command) = request;
        if matches!(command, ScenarioCommand::Reset) {
            self.reset_in_world(world)?;
            return Ok(ScenarioResponse(ScenarioReply::Empty));
        }
        if command.initializes_actors() {
            self.initialize_in_world(world)?;
        }
        with_scenario_kernel(world, |params, kernel| {
            params.command_decoded(self, kernel, command)
        })
        .map(ScenarioResponse)
    }

    #[cfg(test)]
    fn command_in_world(
        &mut self,
        world: &mut bevy_ecs::world::World,
        value: &Value,
    ) -> Result<Value> {
        self.apply_in_world(world, ScenarioRequest::from_wire(value))
            .map(|response| json!(response))
    }

    pub fn info_in_world(&self, world: &mut bevy_ecs::world::World) -> Result<ScenarioInfo> {
        with_scenario_kernel(world, |params, kernel| params.info(self, kernel))
    }

    pub fn observe_in_world(
        &self,
        world: &mut bevy_ecs::world::World,
    ) -> Result<Vec<ScenarioObservation>> {
        with_scenario_kernel(world, |params, kernel| params.observe(self, kernel))
    }

    pub fn with_items_in_world<T>(
        &mut self,
        world: &mut bevy_ecs::world::World,
        run: impl FnOnce(&mut dyn ScenarioItems) -> Result<T>,
    ) -> Result<T> {
        with_scenario_kernel(world, |params, kernel| params.with_items(self, kernel, run))
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn command(&mut self, c: &Value) -> Result<Value> {
        let config = self.config.clone();
        self.command_with(
            &mut shared::storage::LegacyAccess,
            &world(&config),
            ScenarioCommand::read(c),
        )
        .map(|reply| json!(reply))
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn with_items<T>(
        &mut self,
        run: impl FnOnce(&mut dyn ScenarioItems) -> Result<T>,
    ) -> Result<T> {
        let config = self.config.clone();
        run(&mut ScenarioItemAccess {
            fleet: self,
            access: &mut shared::storage::LegacyAccess,
            world: &world(&config),
        })
    }

    fn apply_force_zone<A: shared::storage::Access<Actor>>(
        &mut self,
        access: &mut A,
        index: usize,
        at: f64,
        life: f64,
    ) -> Result<()> {
        if !at.is_finite() {
            return Err("Missing force-zone time");
        }
        if !life.is_finite() || life <= 0. {
            return Err("Invalid force-zone life");
        }
        let mut actors = access.phase(&self.actors)?;
        let actor = actors.get_mut(index).ok_or("Foreign force-zone actor")?;
        let force = core::force_zone_vector(actor.shared.state.velocity.values());
        actor.force_zone = Some((at, at + life, V::read(&force)));
        Ok(())
    }

    fn item_road_tag<A: shared::storage::Access<Actor>, K: core::Kernel>(
        &self,
        access: &mut A,
        world: &ScenarioWorld<'_, K>,
        index: Result<usize>,
    ) -> Result<String> {
        let actors = access.phase(&self.actors)?;
        let actor = actors.get(index?).ok_or("Foreign route-tag actor")?;
        route_tag(&self.config, &actor.shared, world)
    }

    fn item_placements<A: shared::storage::Access<Actor>, K: core::Kernel>(
        &self,
        access: &mut A,
        world: &ScenarioWorld<'_, K>,
        index: usize,
        kind: PlacementKind,
    ) -> Result<ItemPlacements> {
        use crate::item_authority::geometry;
        let actors = access.phase(&self.actors)?;
        let actor = actors.get(index).ok_or("Foreign mine actor")?;
        let state = &actor.shared.state;
        let road_ray = |origin: [f64; 3], direction: [f64; 3]| {
            let hit = world
                .base
                .ray(V::read(&origin).ai(), 0., direction[1], false)?;
            Ok(hit.map(|hit| std::array::from_fn(|i| f(origin[i] + direction[i] * hit.fraction))))
        };
        let position = state.position.course().values();
        match kind {
            PlacementKind::Ground => Ok(ItemPlacements::Ground(
                geometry::ground_item_point(position, road_ray)?
                    .map(|point| V::read(&point).ai().values()),
            )),
            PlacementKind::Mines => Ok(ItemPlacements::Mines(geometry::mine_placements(
                position,
                axis(&state.matrix, 0).course().values(),
                axis(&state.matrix, 2).course().values(),
                road_ray,
            )?)),
        }
    }

    fn take_school_road_cast<A: shared::storage::Access<Actor>, K: core::Kernel>(
        &self,
        access: &mut A,
        world: &ScenarioWorld<'_, K>,
    ) -> Result<Option<SchoolRoadCast>> {
        use crate::item_authority::geometry;
        let mut actors = access.phase(&self.actors)?;
        let partner = actors.first_mut().ok_or("Missing school teammate")?;
        let Some(entry) = partner.school_roads.front().copied() else {
            return Ok(None);
        };
        let road_ray = |origin: [f64; 3], direction: [f64; 3]| {
            let hit = world
                .base
                .ray(V::read(&origin).ai(), 0., direction[1], false)?;
            Ok(hit.map(|hit| std::array::from_fn(|i| f(origin[i] + direction[i] * hit.fraction))))
        };
        let positions = match entry.item {
            SchoolRoadItem::Mines => ItemPlacements::Mines(geometry::school_mine_placements(
                entry.position.course().values(),
                axis(&entry.matrix, 0).course().values(),
                axis(&entry.matrix, 2).course().values(),
                road_ray,
            )?)
            .into_points()?,
            SchoolRoadItem::Banana => {
                geometry::ground_item_point(entry.position.course().values(), road_ray)?
                    .into_iter()
                    .map(|point| V::read(&point).ai().values())
                    .collect()
            }
            SchoolRoadItem::TimeBomb | SchoolRoadItem::Ufo => vec![entry.position.values()],
        };
        partner.school_roads.pop_front();
        Ok(Some(SchoolRoadCast {
            item: entry.item,
            at: entry.at,
            positions: positions.into(),
        }))
    }

    fn assign_traps(&mut self, slots: [usize; 4]) -> Result<()> {
        if slots.iter().any(|&index| {
            ![1, 2].contains(&index)
                || self
                    .config
                    .drivers
                    .get(index)
                    .is_none_or(|actor| actor.team != 1)
        }) {
            return Err("Invalid L1 trap actor");
        }
        self.trap_actors.get_or_insert(slots);
        Ok(())
    }

    fn claim_trap<A: shared::storage::Access<Actor>, K: core::Kernel>(
        &mut self,
        access: &mut A,
        world: &ScenarioWorld<'_, K>,
        index: usize,
        active: bool,
    ) -> Result<Option<TrapClaim>> {
        let actors = access.phase(&self.actors)?;
        let actor = actors.get(index).ok_or("Foreign trap actor")?;
        let tag = route_tag(&self.config, &actor.shared, world)?;
        let Some(ordinal) = tag
            .strip_prefix("trap")
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|ordinal| (1..=4).contains(ordinal))
        else {
            return Ok(None);
        };
        let Some(slots) = self.trap_actors.as_mut() else {
            return Ok(None);
        };
        if !active
            || index == 0
            || actor.shared.route_with(world)?[1] > self.config.total_laps as f64
            || slots[ordinal - 1] != index
        {
            return Ok(None);
        }
        slots[ordinal - 1] = 0;
        Ok(Some(TrapClaim {
            choices: if ordinal == 4 { 4 } else { 3 },
        }))
    }

    fn support<A: shared::storage::Access<Actor>>(
        &self,
        access: &mut A,
        owner: &str,
        clears_slowdown: bool,
    ) -> Result<Vec<String>> {
        let team = self.team(owner);
        let mut ids = vec![];
        if team == Some(0) {
            ids.push("local".to_owned());
        }
        for (index, actor) in self.config.drivers.iter().enumerate() {
            if Some(actor.team) == team {
                ids.push(format!("ai-{index}"));
            }
        }
        if clears_slowdown {
            let mut actors = access.phase(&self.actors)?;
            for (index, actor) in actors.iter_mut().enumerate() {
                if ids.contains(&format!("ai-{index}")) {
                    actor.slow_until = 0;
                }
            }
        }
        Ok(ids)
    }
}
fn route_tag(config: &Configuration, a: &PathDriver, w: &impl AiQueries) -> Result<String> {
    let r = a.route_with(w)?;
    let index = w.route_section(r[0] as u32)?;
    config
        .surfaces
        .get(index)
        .cloned()
        .ok_or("Scenario route surface binding missing")
}
fn peer(
    a: &mut Actor,
    ai: usize,
    b: &mut Actor,
    bi: usize,
    now: u32,
    laps: u32,
    w: &impl AiQueries,
) -> Result<bool> {
    if a.effect.is_some()
        || b.effect.is_some()
        || a.shared.route_with(w)?[1] > laps as f64
        || b.shared.route_with(w)?[1] > laps as f64
        || !overlap(&a.pair_body(), &b.pair_body())
    {
        return Ok(false);
    }
    let impulse = |actor: &mut Actor, other_position: V, other_velocity: V, id: usize| {
        if actor.contact_peer == Some(id)
            && actor
                .contact
                .is_some_and(|at| now as f64 - at as f64 <= 500.)
        {
            return;
        }
        actor.contact_peer = Some(id);
        actor.contact = Some(now);
        actor.contact_direction = actor.shared.state.position.sub(other_position).unit();
        actor.contact_strength =
            f(f(actor.shared.state.velocity.sub(other_velocity).length() / 2.) + 15.);
    };
    impulse(a, b.shared.state.position, b.shared.state.velocity, bi);
    impulse(b, a.shared.state.position, a.shared.state.velocity, ai);
    Ok(true)
}
#[cfg(test)]
mod context_tests;
#[cfg(any(test, feature = "test-fixtures"))]
pub mod test_fixtures;
