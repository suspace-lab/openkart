//! Scenario AI kart fleet in the existing App/core World. Source configuration
//! is retained once; coordinator hooks never transfer per-actor state.
mod actor;
mod collision;
mod command;
mod contact;
use crate::ai::{self as shared, axis, basis, f, Driver as PathDriver, Environment, Path, V};
pub use collision::*;
use contact::Contact;
use openkart_simulation::app_runtime as core;
use serde::{Deserialize, Serialize};
#[cfg(any(test, feature = "test-fixtures"))]
use serde_json::json;
use serde_json::Value;
use std::collections::BTreeSet;
mod view;
use view::{ActorBody, ScenarioState};
pub use view::{RouteObservation, ScenarioInfo, ScenarioObservation};
type Result<T, E = &'static str> = std::result::Result<T, E>;

#[derive(Clone, Copy)]
pub enum PlacementKind {
    Ground,
    Mines,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum ItemPlacements {
    Ground(Option<[f64; 3]>),
    Mines([Option<[f64; 3]>; 3]),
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
#[derive(Clone, Copy, PartialEq, Eq)]
enum SpeedSource {
    RouteLimit { item: u32, event: i64 },
    Drag { item: u32, event: i64 },
    PauseAcceleration { item: u32, event: i64 },
    AreaUfo,
    Contact,
}

impl SpeedSource {
    fn from_item(item: u32, event: i64, area: bool, ex: bool) -> Option<Self> {
        match item {
            // These items write player physics fields that ordinary route
            // driving never consumes. Keep the cast in the race item clock.
            26 | 104 | 117 if !ex => None,
            26 if area => Some(Self::AreaUfo),
            26 => Some(Self::Drag { item, event }),
            3 | 99 | 108 | 112 | 131 | 132 | 136 => Some(if ex {
                Self::Drag { item, event }
            } else {
                Self::RouteLimit { item, event }
            }),
            // Only AffectSub reaches the item command for these rockets.
            104 | 117 => Some(Self::PauseAcceleration { item, event }),
            _ => None,
        }
    }

    fn item(self) -> Option<u32> {
        match self {
            Self::RouteLimit { item, .. }
            | Self::Drag { item, .. }
            | Self::PauseAcceleration { item, .. } => Some(item),
            Self::AreaUfo => Some(26),
            Self::Contact => None,
        }
    }
}

#[derive(Clone, Copy)]
enum Recovery {
    Pending,
    Waiting(u32),
    Relocated(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Boost {
    started: u32,
    duration: u32,
}

pub struct Actor {
    source: ActorSource,
    shared: PathDriver,
    last: Option<u32>,
    ex_started_at: Option<u32>,
    boost: Option<Boost>,
    pull: Option<V>,
    recovery: Option<Recovery>,
    stuck: Option<u32>,
    stuck_position: V,
    previous: V,
    fall_speed: f64,
    contact: Option<Contact>,
    fallback_stop_until: u32,
    shrink_until: u32,
    stun_until: u32,
    speed_effects: Vec<(SpeedSource, u32)>,
    route_limit: Option<f64>,
    route_limit_changed: bool,
    force_zone: Option<(f64, f64, V)>,
    effect: Option<Effect>,
    affect_basis: Option<[f64; 16]>,
    affect_seen: bool,
    view: shared::RenderView,
    // Ex path position before direct contact displacement or item animation.
    path_position: V,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Effect {
    pub at: u32,
    pub until: u32,
    pub scene: u32,
    pub node: u32,
    pub banana: bool,
    #[serde(default)]
    pub fall: bool,
    pub anchor: [f64; 16],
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
    StoryTick {
        time: Result<u32>,
        racing: bool,
        interaction: bool,
    },
    Boost {
        actor: Result<usize>,
        time: Result<u32>,
        life: u32,
    },
    Pull {
        actor: Result<usize>,
        force: Result<V>,
    },
    ContactDrag {
        actor: Result<usize>,
        until: Result<u32>,
    },
    Stop {
        actor: Result<usize>,
        item: Result<u32>,
        at: Result<u32>,
        until: Result<u32>,
    },
    Item {
        actor: Result<usize>,
        item: Result<u32>,
        until: Result<u32>,
        at: Option<u32>,
        area: bool,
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
    Placement {
        actor: Result<usize>,
        ground_item: bool,
    },
    TrapAssignments(Option<Result<[usize; 4]>>),
    Trap {
        actor: Result<usize>,
        active: bool,
    },
    Unknown,
}

#[derive(Serialize)]
#[serde(untagged)]
enum ScenarioReply {
    Empty,
    Info(ScenarioInfo),
    Observations(Vec<ScenarioObservation>),
    Placements(ItemPlacements),
    TrapAssigned(bool),
    Trap(Option<TrapClaim>),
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

impl ScenarioResponse {
    pub fn into_observations(self) -> Result<Vec<ScenarioObservation>> {
        match self.0 {
            ScenarioReply::Observations(rows) => Ok(rows),
            _ => Err("Expected scenario observations"),
        }
    }
}

// Live missions already have typed inputs. Use the same commands and actor
// admission as the wire decoder without serializing a request or a reply.
impl ScenarioRequest<'static> {
    pub fn story_tick(time: u32, racing: bool, interaction: bool) -> Self {
        Self(ScenarioCommand::StoryTick {
            time: Ok(time),
            racing,
            interaction,
        })
    }

    pub fn observe() -> Self {
        Self(ScenarioCommand::Observe)
    }

    pub fn boost(actor: usize, time: u32, life: u32) -> Self {
        Self(ScenarioCommand::Boost {
            actor: Ok(actor),
            time: Ok(time),
            life,
        })
    }

    pub fn pull(actor: usize, force: [f64; 3]) -> Self {
        Self(ScenarioCommand::Pull {
            actor: Ok(actor),
            force: Ok(V::read(&force)),
        })
    }

    pub fn contact_drag(actor: usize, until: u32) -> Self {
        Self(ScenarioCommand::ContactDrag {
            actor: Ok(actor),
            until: Ok(until),
        })
    }

    pub fn stop(actor: usize, item: u32, at: u32, until: u32) -> Self {
        Self(ScenarioCommand::Stop {
            actor: Ok(actor),
            item: Ok(item),
            at: Ok(at),
            until: Ok(until),
        })
    }

    pub fn item(actor: usize, item: u32, at: u32, until: u32, area: bool, event: u64) -> Self {
        Self(ScenarioCommand::Item {
            actor: Ok(actor),
            item: Ok(item),
            at: Some(at),
            until: Ok(until),
            area,
            event: i64::try_from(event).unwrap_or(-1),
        })
    }

    pub fn clear_item(actor: usize, item: u32) -> Self {
        Self(ScenarioCommand::ClearItem {
            actor: Ok(actor),
            item: Ok(item),
        })
    }

    pub fn affect(actor: usize, effect: Effect) -> Self {
        Self(ScenarioCommand::Affect {
            actor: Ok(actor),
            effect: Ok(effect),
        })
    }

    pub fn force_zone(actor: usize, at: u32, life: u32) -> Self {
        Self(ScenarioCommand::ForceZone {
            actor: Ok(actor),
            at: Ok(at.into()),
            life: Ok(life.into()),
        })
    }
}

impl<'a> ScenarioCommand<'a> {
    fn initializes_actors(&self) -> bool {
        matches!(
            self,
            Self::Initialize
                | Self::StoryTick { .. }
                | Self::Boost { .. }
                | Self::Pull { .. }
                | Self::Stop { .. }
                | Self::ContactDrag { .. }
                | Self::Item { .. }
                | Self::ClearItem { .. }
                | Self::Affect { .. }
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
            "story-tick" => Self::StoryTick {
                time: time(),
                racing: command["racing"] == true,
                interaction: command["interaction"] == true,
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
                force: vector(&command["force"]),
            },
            "contact-drag" => Self::ContactDrag {
                actor: actor(),
                until: until(),
            },
            "stop" => Self::Stop {
                actor: actor(),
                item: item().ok_or("Missing scenario item"),
                at: crate::json_number::u32(&command["at"]).ok_or("Missing scenario stop time"),
                until: until(),
            },
            "item" => Self::Item {
                actor: actor(),
                item: item().ok_or("Missing scenario item"),
                until: until(),
                at: crate::json_number::u32(&command["at"]),
                area: command["phase"] == "area",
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
            _ => Self::Unknown,
        }
    }
}

pub struct ScenarioFleet {
    config: std::sync::Arc<Configuration>,
    actors: shared::storage::Actors<Actor>,
    ready: bool,
    pub contacts: u32,
    contacts_at: Option<u32>,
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
        let actor = self
            .actors
            .get(&fleet.actors, actor.checked_sub(1)? as usize)?;
        Some(actor.pose())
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
        let (_, interaction) = driver.story_interaction();
        fleet.hook_with(
            &mut self.actors,
            &mut world_with(&config, driver.kernel()),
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
        fleet.info_with(&mut self.actors, &mut world_with(&fleet.config, kernel))
    }
    pub fn observe<K: core::Kernel>(
        &mut self,
        fleet: &ScenarioFleet,
        kernel: &mut K,
    ) -> Result<Vec<ScenarioObservation>> {
        fleet.observe_with(&mut self.actors, &mut world_with(&fleet.config, kernel))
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
        let starts = fleet.starting_actors(&mut world_with(&fleet.config, &mut *kernel))?;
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
        fleet.command_with(&mut self.actors, &mut world_with(&config, kernel), command)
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

fn world_with<K: core::Kernel>(config: &Configuration, kernel: K) -> Environment<'_, K> {
    Environment {
        kernel,
        moving: &config.moving_roads,
        obstacles: &config.obstacles,
        surfaces: &config.road_surfaces,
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
const MAX_DRIVERS: usize = 7;

impl ScenarioFleet {
    pub fn new(config: Configuration) -> Result<Self> {
        if config.drivers.is_empty()
            || config.drivers.len() > MAX_DRIVERS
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
        Ok(Self {
            config: std::sync::Arc::new(config),
            actors: shared::storage::Actors::new(),
            ready: false,
            contacts: 0,
            contacts_at: None,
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
        core::with_ecs_world(|world| self.initialize_in_world(world))
    }

    fn initialize_in_world(&mut self, world: &mut bevy_ecs::world::World) -> Result<()> {
        self.actors.check_world(world)?;
        if self.ready {
            return Ok(());
        }
        let rows = core::with_kernel(world, |kernel| {
            self.admission_rows(&mut world_with(&self.config, kernel))
        })?;
        for actor in rows {
            self.actors.push_in(world, actor);
        }
        self.ready = true;
        Ok(())
    }

    fn admission_rows<K: core::Kernel>(
        &self,
        queries: &mut Environment<'_, K>,
    ) -> Result<Vec<Actor>> {
        queries
            .kernel
            .route(|phase| phase.validate_surface_bindings(&self.config.surfaces))?;
        queries.validate_bindings()?;
        self.starting_actors(queries)
    }

    fn starting_actors<K: core::Kernel>(&self, w: &mut Environment<'_, K>) -> Result<Vec<Actor>> {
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
            let position = if let Some(hit) = w.road_ray(origin, direction)? {
                origin.add(direction.scale(hit.fraction)).ai()
            } else {
                grid.ai()
            };
            let actor = index as u32 + 1;
            w.kernel
                .route(|phase| phase.initialize(actor, position.course().values()))?;
            let path = index % self.config.paths.len().max(1);
            let shared = PathDriver::new(
                actor,
                path,
                position,
                matrix,
                source.half_width,
                source.half_length,
            );
            actors.push(Actor {
                source,
                shared,
                last: None,
                ex_started_at: None,
                boost: None,
                pull: None,
                recovery: None,
                stuck: None,
                stuck_position: position,
                previous: position.course(),
                fall_speed: 0.,
                contact: None,
                fallback_stop_until: 0,
                shrink_until: 0,
                stun_until: 0,
                speed_effects: Vec::new(),
                route_limit: None,
                route_limit_changed: false,
                force_zone: None,
                effect: None,
                affect_basis: None,
                affect_seen: false,
                view: shared::RenderView::default(),
                path_position: position,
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
        self.contacts_at = None;
        self.finishes.clear();
        self.hits.clear();
        self.protected = false;
        self.cleared_ufo = false;
        self.winner = None;
        self.trap_actors = None;
    }
    fn require_ready(&self) -> Result<()> {
        if self.ready {
            Ok(())
        } else {
            Err("Scenario actors require cold initialization")
        }
    }
    fn drive_all<K: core::Kernel>(
        &self,
        actors: &mut [shared::storage::ActorBorrow<'_, Actor>],
        w: &mut Environment<'_, K>,
        now: u32,
        base: u32,
        stop: bool,
    ) -> Result<()> {
        for (index, actor) in actors.iter_mut().enumerate() {
            actor.update(&self.config, w, index, now, base, stop)?;
        }
        Ok(())
    }

    fn update_courses<K: core::Kernel>(
        &self,
        actors: &mut [shared::storage::ActorBorrow<'_, Actor>],
        w: &mut Environment<'_, K>,
        now: u32,
    ) -> Result<()> {
        for actor in actors.iter_mut() {
            actor.course(&self.config, now, w)?;
        }
        Ok(())
    }

    fn finish_step<K: core::Kernel>(
        &mut self,
        actors: &mut [shared::storage::ActorBorrow<'_, Actor>],
        w: &mut Environment<'_, K>,
        now: u32,
        base: u32,
        racing: bool,
        interaction: bool,
    ) -> Result<()> {
        if racing && self.contacts_at != Some(now) {
            self.contacts_at = Some(now);
            let mut peers = [false; MAX_DRIVERS];
            for (i, actor) in actors.iter_mut().enumerate() {
                if !actor.can_contact(now, base, self.config.total_laps, w)? {
                    continue;
                }
                if interaction && actor.contact_human(w)? {
                    self.contacts = self.contacts.wrapping_add(1);
                }
                peers[i] = actor.source.ex;
            }
            // Player protection never disables contact between two Ex cars.
            for j in 1..actors.len() {
                if peers[j] {
                    let (left, right) = actors.split_at_mut(j);
                    for (i, a) in left.iter_mut().enumerate() {
                        if peers[i] {
                            contact::ex_pair(a, &mut right[0]);
                        }
                    }
                }
            }
        }
        for actor in actors.iter_mut() {
            actor.shared.register_obstacles(w)?;
            actor.previous = actor.shared.state.position.course();
        }
        Ok(())
    }

    fn hook_with<K: core::Kernel>(
        &mut self,
        access: &mut shared::storage::ActorParams<'_, '_, Actor>,
        w: &mut Environment<'_, K>,
        stage: u32,
        now: u32,
        base: u32,
        phase: u32,
        passed: Option<bool>,
        interaction: bool,
    ) -> Result<()> {
        self.require_ready()?;
        let mut actors = access.phase(&self.actors)?;
        match stage {
            0 if (1..=3).contains(&phase) => {
                self.drive_all(
                    &mut actors,
                    w,
                    now,
                    base,
                    phase == 3 && passed == Some(false),
                )?;
            }
            0 => (),
            1 => self.update_courses(&mut actors, w, now)?,
            2 => self.finish_step(&mut actors, w, now, base, phase == 2, interaction)?,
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
    pub fn pose(
        &self,
        world: &bevy_ecs::prelude::World,
        actor: u32,
    ) -> Option<([f64; 3], [[f64; 3]; 3])> {
        let actor = self.actors.get(world, actor.checked_sub(1)? as usize)?;
        Some(actor.pose())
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
        core::with_ecs_world(|world| self.info_in_world(world))
    }
    fn info_with(
        &self,
        access: &mut shared::storage::ActorParams<'_, '_, Actor>,
        w: &mut Environment<'_, impl core::Kernel>,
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
        core::with_ecs_world(|world| {
            with_scenario_kernel(world, |params, kernel| params.observe(self, kernel))
        })
    }
    fn observe_with(
        &self,
        access: &mut shared::storage::ActorParams<'_, '_, Actor>,
        w: &mut Environment<'_, impl core::Kernel>,
    ) -> Result<Vec<ScenarioObservation>> {
        let actors = access.phase(&self.actors)?;
        let mut rows = Vec::with_capacity(actors.len());
        for (index, a) in actors.iter().enumerate() {
            let s = &a.shared.state;
            let r = a.shared.route_with(w)?;
            let item_basis = openkart_simulation::kart_basis::basis(s.presentation_quaternion());
            rows.push(ScenarioObservation {
                index,
                ex: a.source.ex,
                position: s.position,
                rotation: [
                    V::read(&s.matrix),
                    V::read(&s.matrix[3..]),
                    V::read(&s.matrix[6..]),
                ],
                velocity: s.velocity,
                speed: s.speed,
                state: ScenarioState {
                    extended: a.source.ex.then(|| shared::State {
                        position: a.path_position,
                        ..s.clone()
                    }),
                    boosting: a.boost.is_some(),
                    contact: a.contact,
                    affect_basis: a.affect_seen.then_some(a.affect_basis),
                },
                boost_at: a.boost.map(|b| b.started),
                previous_position: a.previous,
                contact_at: a.contact.map(|c| c.started),
                force_stop: s.force_stop,
                item_right: [item_basis[0][0], item_basis[1][0], item_basis[2][0]],
                item_up: [item_basis[0][2], item_basis[1][2], item_basis[2][2]],
                item_active: a.item_active(),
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

    #[cfg(any(test, feature = "test-fixtures"))]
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

    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn command(&mut self, c: &Value) -> Result<Value> {
        core::with_ecs_world(|world| self.command_in_world(world, c))
    }

    fn apply_force_zone(
        &mut self,
        access: &mut shared::storage::ActorParams<'_, '_, Actor>,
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

    fn item_placements<K: core::Kernel>(
        &self,
        access: &mut shared::storage::ActorParams<'_, '_, Actor>,
        world: &mut Environment<'_, K>,
        index: usize,
        kind: PlacementKind,
    ) -> Result<ItemPlacements> {
        use crate::race_items::geometry;
        let actors = access.phase(&self.actors)?;
        let actor = actors.get(index).ok_or("Foreign mine actor")?;
        let state = &actor.shared.state;
        let road_ray = |origin: [f64; 3], direction: [f64; 3]| {
            let hit = world.item_road_ray(V::read(&origin).ai(), direction[1])?;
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

    fn claim_trap<K: core::Kernel>(
        &mut self,
        access: &mut shared::storage::ActorParams<'_, '_, Actor>,
        world: &mut Environment<'_, K>,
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
}
fn route_tag<'a>(
    config: &'a Configuration,
    a: &PathDriver,
    w: &mut Environment<'_, impl core::Kernel>,
) -> Result<&'a str> {
    let r = a.route_with(w)?;
    let index = w.route_section(r[0] as u32)?;
    config
        .surfaces
        .get(index)
        .map(String::as_str)
        .ok_or("Scenario route surface binding missing")
}
#[cfg(test)]
mod context_tests;
#[cfg(any(test, feature = "test-fixtures"))]
pub mod test_fixtures;
