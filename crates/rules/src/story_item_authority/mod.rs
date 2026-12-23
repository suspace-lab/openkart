//! Original Web P872 single-player item service authority, resident in Main
//! World. host callbacks deliver effects/entropy only, one continuation at a
//! time, preserving listener mutation and nested service calls.
// Optimization note (story-entropy): preserve the supplied platform/test entropy
// callback stream and callback count. Candidate seeded native RNG changes
// authored service decisions; require entropy/order/reentry oracles and CPU
// tails before choosing another generator; NOT_MEASURED.
// Optimization note (story-json-control): semantic control/config uses existing
// serde_json; participant arithmetic stays in the same World. Candidate typed
// byte commands risk listener patches/optional fields/negative zero; require
// callback and module A/B plus isolated CPU tails; NOT_MEASURED.
mod license;
mod protection;
mod slots;
use protection::*;
mod configuration;
use configuration::*;
mod decision;
use decision::*;
mod classification;
mod collision_body;
mod effect_wire;
mod enchant_rules;
mod equipment_rules;
mod item_definitions;
use super::special_slot::{Skill, SkillEvent, SkillSource};
use collision_body::CollisionBody;
pub use context::{ItemContext, TargetFlags, TargetObservation};
mod context;
use effect_wire::{
    CastEffects, EventEffects, GearEffect, LegacyEventEffects, OpaqueReply, ShotEffects,
};
use equipment_rules::{CubeProfile, CubeRank, CubeWeight, Equipment};
use item_definitions::{GearDefinitions, ItemDefinition, ItemState};
mod modern;
mod rules;
use openkart_simulation::app_runtime as core;
pub(crate) use rules::area_ufo_outside;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const MAX_STORY_SLOTS: usize = 3;

fn err(s: impl ToString) -> String {
    s.to_string()
}
fn finite3(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    if a.len() != 3 {
        return None;
    }
    let out = [a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?];
    finite_vector(out)
}
fn finite_vector(value: [f64; 3]) -> Option<[f64; 3]> {
    value.iter().all(|word| word.is_finite()).then_some(value)
}
fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    core::hypot3(std::array::from_fn(|i| a[i] - b[i]))
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Player {
    id: String,
    #[serde(default)]
    team: Option<u32>,
    position: [f64; 3],
    progress: f64,
    finished: bool,
    // Keep validating the legacy diagnostic input.
    #[serde(default, rename = "right")]
    _diagnostic_right: Option<[f64; 3]>,
    #[serde(default)]
    equipment: Equipment,
    #[serde(default)]
    up: Option<[f64; 3]>,
    #[serde(default)]
    active: Option<bool>,
    #[serde(default)]
    moving: bool,
    #[serde(default)]
    water_bomb_position: Option<[f64; 3]>,
    #[serde(default)]
    body: CollisionBody,
    #[serde(default)]
    route_actor: Option<u32>,
}
#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum StageLauncher {
    Target,
    Kart,
    None,
}
#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StageItemSource {
    launcher: StageLauncher,
    anchor_player_id: String,
}
#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
enum ItemOwner {
    Kart(String),
    Stage(StageItemSource),
}
impl From<String> for ItemOwner {
    fn from(id: String) -> Self {
        Self::Kart(id)
    }
}
impl From<&str> for ItemOwner {
    fn from(id: &str) -> Self {
        Self::Kart(id.into())
    }
}
impl From<&String> for ItemOwner {
    fn from(id: &String) -> Self {
        Self::Kart(id.clone())
    }
}
impl ItemOwner {
    fn stage(launcher: StageLauncher, anchor: &str) -> Self {
        Self::Stage(StageItemSource {
            launcher,
            anchor_player_id: anchor.into(),
        })
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum StoryAction {
    Aim,
    Blocked,
    BombResolved,
    Cast,
    Collect,
    Escape,
    Explode,
    Gain,
    Hit,
    Misfire,
    Reorder,
    Sync,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct StoryEvent {
    action: StoryAction,
    item: i32,
    targets: Vec<String>,
    position: [f64; 3],
    cube: i32,
    event_id: f64,
    owner: ItemOwner,
    #[serde(flatten)]
    effects: EventEffects,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EventFields<Action, Targets, Effects> {
    action: Action,
    item: i64,
    targets: Targets,
    position: [f64; 3],
    cube: i64,
    event_id: f64,
    #[serde(flatten)]
    effects: Effects,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EventHeader {
    #[serde(rename = "type")]
    kind: &'static str,
    room_id: &'static str,
    race_id: &'static str,
    player_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stage_source: Option<StageItemSource>,
    sequence: u64,
    at_ms: f64,
    attempt_slot_changer_count: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PublishedEvent<Fields, Slots, Ready> {
    #[serde(flatten)]
    header: EventHeader,
    slots: Slots,
    slot_ready_at: Ready,
    #[serde(flatten)]
    fields: Fields,
}

type NativeEventFields = EventFields<StoryAction, Vec<String>, EventEffects>;
type LegacyEventFields<'a> = EventFields<&'a str, &'a [Value], LegacyEventEffects<'a>>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EventTransaction<'a> {
    transaction_id: &'a str,
    transaction_accepted: bool,
}

#[derive(Serialize)]
struct LegacyPublishedEvent<'a> {
    #[serde(flatten)]
    event: PublishedEvent<LegacyEventFields<'a>, &'a [i32], &'a [f64]>,
    #[serde(flatten)]
    transaction: Option<EventTransaction<'a>>,
}

#[derive(Serialize)]
#[serde(transparent)]
pub struct NativeItemEvent(PublishedEvent<NativeEventFields, Vec<i32>, Vec<f64>>);

impl NativeItemEvent {
    /// Deterministic native event used by cross-crate observation fixtures.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn test_fixture() -> Self {
        Self(PublishedEvent {
            header: EventHeader {
                kind: "p872-item",
                room_id: "story",
                race_id: "story",
                player_id: Some("local".into()),
                stage_source: None,
                sequence: 1,
                at_ms: 1234.,
                attempt_slot_changer_count: None,
            },
            slots: vec![7],
            slot_ready_at: vec![0.],
            fields: EventFields {
                action: StoryAction::Cast,
                item: 17,
                targets: vec!["local".into()],
                position: [0., 0., 0.],
                cube: -1,
                event_id: 1.,
                effects: EventEffects::default(),
            },
        })
    }
}

#[derive(Serialize)]
struct LicenseSurface {
    accepted: bool,
    events: Vec<NativeItemEvent>,
}

impl LicenseSurface {
    fn empty(accepted: bool) -> Self {
        Self {
            accepted,
            events: Vec::new(),
        }
    }
}

#[derive(Clone, Copy)]
pub struct ItemDriver {
    pub interaction: bool,
    pub scales: [f64; 3],
}

pub struct LicenseSurfaceInput<'a> {
    pub tag: &'a str,
    pub phase: u32,
    pub position: [f64; 3],
    pub stage: StageSurfaceSample,
    pub driver: ItemDriver,
}

#[derive(Clone, Copy)]
pub struct StageSurfaceSample {
    pub at: f64,
    pub start_position: [f64; 3],
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Shot {
    item: i32,
    targets: Vec<String>,
    position: [f64; 3],
    event_id: f64,
    due: f64,
    until: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner: Option<ItemOwner>,
    #[serde(default, skip_serializing_if = "is_false")]
    area: bool,
    #[serde(default, flatten)]
    extra: ShotEffects,
}
impl Shot {
    fn owner(&self) -> ItemOwner {
        self.owner.clone().unwrap_or_else(|| "local".into())
    }

    fn kart_owner(&self) -> Option<&str> {
        match &self.owner {
            Some(ItemOwner::Stage(_)) => None,
            Some(ItemOwner::Kart(player)) => Some(player),
            None => Some("local"),
        }
    }

    fn anchor(&self) -> &str {
        match &self.owner {
            Some(ItemOwner::Stage(stage)) => &stage.anchor_player_id,
            Some(ItemOwner::Kart(player)) => player,
            None => "local",
        }
    }
}
struct CubeCooldown {
    cube: usize,
    ready_at: f64,
}

impl Serialize for CubeCooldown {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        (self.cube, self.ready_at).serialize(serializer)
    }
}

struct SurfaceEntry {
    tag: String,
    at: f64,
}

fn is_false(v: &bool) -> bool {
    !*v
}
#[derive(Clone, Copy)]
enum CollectPhase {
    Select,
    Transform(i32),
    Award(i32),
    Done,
}

#[derive(Clone)]
struct CollectInput {
    cube: usize,
    empty: usize,
    group: CubeRank,
    rows: CubeProfile,
    total: u32,
    kart: i32,
}

#[derive(Clone)]
struct Collect {
    input: CollectInput,
    phase: CollectPhase,
}

#[derive(Clone)]
enum NativeTask {
    Collect(Collect),
    Cast(Cast),
    MapHit(MapHit),
    ReceivedGift(ReceivedGift),
    Roads(Roads),
    Events {
        events: Vec<StoryEvent>,
        cursor: usize,
    },
    Event {
        event: Option<StoryEvent>,
        next: Option<ReceivedGift>,
        transaction_id: Option<String>,
    },
}

#[derive(Clone)]
struct Roads {
    cursor: usize,
    phase: RoadPhase,
}

#[derive(Clone)]
enum RoadPhase {
    FindTrap,
    SchoolCast(crate::scenario_ai::SchoolRoadCast),
    Choose {
        choices: u32,
    },
    Emit {
        item: i32,
        positions: std::collections::VecDeque<[f64; 3]>,
    },
}

#[derive(Clone)]
struct MapHit {
    source: rules::MapContact,
    index: usize,
    protection: Option<rules::Defense>,
}

#[derive(Clone)]
struct ReceivedGift {
    item: i32,
    event_id: f64,
    pending: bool,
    contact_reply: Option<ContinuationReply>,
}

#[derive(Clone, Copy)]
enum CastPhase {
    Equipment,
    Emit,
    Done,
}

#[derive(Clone)]
struct Cast {
    item: i32,
    npc: Option<String>,
    equipment_kart: i32,
    targets: Vec<String>,
    positions: Vec<Option<[f64; 3]>>,
    missing_oil_placement: bool,
    effects: CastEffects,
    cursor: usize,
    phase: CastPhase,
    emitted: bool,
}

#[derive(Clone)]
enum UpdatePhase {
    SelectShot,
    ResolveCarrier,
    FindTargets,
    CheckTarget,
    ApplyProtection,
    ApplyMitigation,
    ApplyGear,
    AwardCoins,
    ReportBlocked,
    RetainShot,
    GiveGifts {
        players: Vec<String>,
        cursor: usize,
    },
    EmitEvents {
        events: Vec<StoryEvent>,
        cursor: usize,
    },
}

#[derive(Clone, Default)]
struct ImpactResults {
    targets: Vec<String>,
    target_cursor: usize,
    coin_cursor: usize,
    hit: Vec<String>,
    blocked: Vec<String>,
    defenses: BTreeMap<String, rules::Defense>,
    gear: BTreeMap<String, GearEffect>,
    responses: BTreeMap<String, rules::EquipmentResponse>,
    hit_responses: BTreeMap<String, rules::EquipmentResponse>,
    bonuses: BTreeMap<String, f64>,
}

#[derive(Clone)]
struct ShotUpdate {
    queue: Vec<Shot>,
    keep: Vec<Shot>,
    cursor: usize,
    generation: u64,
    shot: Option<Shot>,
    phase: UpdatePhase,
    impact: ImpactResults,
}

impl ShotUpdate {
    fn new(queue: Vec<Shot>, generation: u64) -> Self {
        Self {
            queue,
            keep: Vec::new(),
            cursor: 0,
            generation,
            shot: None,
            phase: UpdatePhase::SelectShot,
            impact: ImpactResults::default(),
        }
    }

    fn next_shot(&mut self) {
        self.cursor += 1;
        self.phase = UpdatePhase::SelectShot;
    }

    fn next_target(&mut self) {
        self.impact.target_cursor += 1;
        self.phase = UpdatePhase::CheckTarget;
    }

    fn processing_shots(&self) -> bool {
        !matches!(self.phase, UpdatePhase::EmitEvents { .. })
    }
}

#[derive(Clone)]
enum Program {
    Native {
        task: NativeTask,
        draws: Vec<u32>,
    },
    Updating {
        task: Box<ShotUpdate>,
        draws: Vec<u32>,
    },
    Done,
    ScheduleUpdate {
        time: f64,
        ai_done: bool,
    },
    Decision {
        decision: Decision,
        update: bool,
    },
}

impl Program {
    fn native(task: NativeTask) -> Self {
        Self::Native {
            task,
            draws: vec![],
        }
    }

    fn shot_update(&mut self) -> Option<&mut ShotUpdate> {
        match self {
            Self::Updating { task, .. } if task.processing_shots() => Some(task),
            _ => None,
        }
    }

    fn transaction_id(&self) -> Option<&str> {
        match self {
            Self::Native {
                task: NativeTask::Event { transaction_id, .. },
                ..
            } => transaction_id.as_deref(),
            _ => None,
        }
    }
}
#[derive(Clone, Serialize)]
#[serde(untagged)]
enum ContinuationValue {
    Listener(OpaqueReply),
    Decision(Option<DecisionResult>),
}

#[derive(Clone, Serialize)]
#[serde(transparent)]
struct ContinuationReply {
    value: ContinuationValue,
    #[serde(skip)]
    nested: bool,
}

impl ContinuationReply {
    fn retain(value: &Value) -> Self {
        Self {
            value: ContinuationValue::Listener(OpaqueReply::retain(value)),
            nested: value.get("$nested").is_some_and(|v| *v == true),
        }
    }

    fn decision(value: Option<DecisionResult>) -> Self {
        Self {
            value: ContinuationValue::Decision(value),
            nested: false,
        }
    }

    fn initial(nested: bool) -> Self {
        if nested {
            Self::retain(&json!({"$nested":true}))
        } else {
            Self::retain(&Value::Null)
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(untagged)]
enum ReorderAcknowledgment {
    Decision(bool),
    Extension(OpaqueReply),
}

#[derive(Clone, Serialize)]
#[serde(transparent)]
struct ReorderReceipt {
    value: OpaqueReply,
    #[serde(skip)]
    acknowledgment: Option<ReorderAcknowledgment>,
}

impl ReorderReceipt {
    fn retain(value: &Value) -> Self {
        let acknowledgment = value.get("transactionAccepted").map(|value| {
            if let Some(decision) = value.as_bool() {
                ReorderAcknowledgment::Decision(decision)
            } else {
                ReorderAcknowledgment::Extension(OpaqueReply::retain(value))
            }
        });
        Self {
            value: OpaqueReply::retain(value),
            acknowledgment,
        }
    }
}

enum ContinuationInput {
    Random(Option<f64>),
    Reply {
        result: Option<ContinuationReply>,
        receipt: Option<ReorderReceipt>,
    },
}

enum BeginAction<'a> {
    Request(modern::ItemRequest<'a>),
    Npc {
        item: Option<i32>,
        actor: &'a str,
        target: &'a str,
    },
    Roads,
    TeamScript(&'a str),
    Decision(Decision),
    Update(f64),
}

impl<'a> BeginAction<'a> {
    fn read(kind: &str, args: &'a Value) -> Result<Self, String> {
        Ok(match kind {
            "request" => Self::Request(modern::ItemRequest::from_wire(args)),
            "npc" => Self::Npc {
                item: modern::exact_item(&args["item"]),
                actor: args["actorId"].as_str().unwrap_or(""),
                target: args["targetId"].as_str().unwrap_or(""),
            },
            "roads" => Self::Roads,
            "team-script" => Self::TeamScript(args["tag"].as_str().unwrap_or("")),
            "decision" => Self::Decision(Decision::from_wire(args)?),
            "update" => Self::Update(args["time"].as_f64().unwrap_or(0.)),
            _ => return Err(err("Unknown story item action")),
        })
    }
}

#[derive(Clone)]
struct Run {
    context: u64,
    program: Program,
    draw_total: Option<u32>,
    integer_draw: bool,
    result: ContinuationReply,
}

enum ContinuationEffect {
    Random { total: u32, integer: Option<bool> },
    Event(StoryEvent),
    Done(ContinuationReply),
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum ListenerCall {
    Random,
    Event,
}

#[derive(Serialize)]
#[serde(untagged)]
enum ContinuationMessage {
    Random {
        call: ListenerCall,
        total: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        integer: Option<bool>,
        context: u64,
    },
    Event {
        call: ListenerCall,
        args: StoryEvent,
        context: u64,
    },
    Done {
        done: bool,
        result: ContinuationReply,
        context: u64,
    },
}

impl ContinuationEffect {
    fn into_wire(self, context: u64) -> ContinuationMessage {
        match self {
            Self::Random { total, integer } => ContinuationMessage::Random {
                call: ListenerCall::Random,
                total,
                integer,
                context,
            },
            Self::Event(args) => ContinuationMessage::Event {
                call: ListenerCall::Event,
                args,
                context,
            },
            Self::Done(result) => ContinuationMessage::Done {
                done: true,
                result,
                context,
            },
        }
    }
}

pub struct StoryRequest<'a> {
    context: u64,
    resumes: bool,
    cleanup_on_error: bool,
    diagnostic: Option<Result<Vec<Player>, String>>,
    phase: Option<u32>,
    ai: Option<ScheduledAi>,
    command: Result<StoryCommand<'a>, String>,
}

#[derive(Serialize)]
#[serde(transparent)]
pub struct StoryResponse(StoryReply);

#[derive(Serialize)]
#[serde(untagged)]
enum StoryReply {
    Empty,
    Item(i32),
    Cube(Option<u32>),
    Flag(bool),
    Pick(f64),
    Target(Option<String>),
    Participants(Vec<String>),
    Loadout {
        cube: Vec<i32>,
        initial: Vec<i32>,
    },
    LicenseFlags(LicenseFlags),
    LicenseSurface(LicenseSurface),
    MissingItemState {
        life: u32,
    },
    ItemState(OpaqueReply),
    ListenerEvent(Value),
    Snapshot(Value),
    Acknowledgment(Option<ReorderAcknowledgment>),
    DuplicateReceipt {
        done: bool,
        result: ReorderReceipt,
        context: u64,
    },
    Continuation(ContinuationMessage),
}

pub struct Owner {
    config: StoryConfig,
    modern: rules::State,
    local_driver: Option<ItemDriver>,
    slots: Vec<i32>,
    eaten: Vec<CubeCooldown>,
    shots: Vec<Shot>,
    shot_generation: u64,
    shields: Vec<ProtectionDeadline>,
    angels: Vec<ProtectionDeadline>,
    now: f64,
    sequence: u64,
    last_ai: Option<f64>,
    ai: ScheduledAi,
    dead: bool,
    runs: Vec<Run>,
    next_context: u64,
    item_uses: Vec<i32>,
    shield_blocked: bool,
    school_devil_count: u8,
    school_water_stage: license::WaterStage,
    entered: Vec<SurfaceEntry>,
    steering: bool,
    diagnostic: Option<Vec<Player>>,
    attempt_slot_changer_allowance: Option<u32>,
    slot_changer_count: Option<u32>,
    reorder_receipts: BTreeMap<String, ReorderReceipt>,
}
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LicenseFlags {
    pub targets: Vec<Option<TargetFlags>>,
    pub item_uses: Vec<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shield_blocked: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub devil_encountered: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub water_sequence_entered: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_changed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slots_reordered: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StorySnapshot<'a> {
    slots: &'a [i32],
    eaten: &'a [CubeCooldown],
    shots: &'a [Shot],
    shields: &'a [ProtectionDeadline],
    angels: &'a [ProtectionDeadline],
    now: f64,
    sequence: u64,
    last_ai: Option<f64>,
    dead: bool,
    shots_generation: u64,
    steering: bool,
    slot_ready_at: &'a [f64],
    attempt_slot_changer_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kit_count: Option<u8>,
}

pub struct StorySetup {
    config: StoryConfig,
    slots: usize,
    allowance: Option<u32>,
}

impl StorySetup {
    pub fn from_wire(v: &Value) -> Result<Self, String> {
        if v["players"]
            .as_array()
            .is_some_and(|rows| rows.is_empty() || rows.len() > 8)
        {
            return Err(err("Invalid story item roster"));
        }
        let slots = v["slots"].as_f64().unwrap_or(0.) as usize;
        if !(1..=MAX_STORY_SLOTS).contains(&slots) {
            return Err(err("Invalid story item capacity"));
        }
        let allowance = match v
            .get("attemptSlotChangerAllowance")
            .filter(|v| !v.is_null())
        {
            Some(value) => Some(
                value
                    .as_u64()
                    .filter(|v| *v <= u32::MAX as u64)
                    .ok_or_else(|| err("Invalid attempt slot changer allowance"))?
                    as u32,
            ),
            None => None,
        };
        Ok(Self {
            config: StoryConfig::deserialize(v).map_err(err)?,
            slots,
            allowance,
        })
    }
}

impl Owner {
    pub fn new(setup: StorySetup) -> Self {
        let StorySetup {
            config,
            slots,
            allowance,
        } = setup;
        Self {
            config,
            local_driver: None,
            modern: rules::State::with_slots(slots),
            slots: vec![-1; slots],
            eaten: vec![],
            shots: vec![],
            shot_generation: 0,
            shields: vec![],
            angels: vec![],
            now: 0.,
            sequence: 0,
            last_ai: None,
            ai: ScheduledAi::read(&Value::Null),
            dead: false,
            runs: vec![],
            next_context: 0,
            item_uses: vec![],
            shield_blocked: false,
            school_devil_count: 0,
            school_water_stage: Default::default(),
            entered: vec![],
            steering: false,
            diagnostic: None,
            attempt_slot_changer_allowance: allowance,
            slot_changer_count: allowance,
            reorder_receipts: Default::default(),
        }
    }

    fn push_shot(&mut self, shot: Shot) {
        for update in self
            .runs
            .iter_mut()
            .filter_map(|run| run.program.shot_update())
        {
            if update.generation == self.shot_generation {
                update.queue.push(shot.clone());
            }
        }
        self.shots.push(shot);
    }

    fn special_life(&self, skill: Skill, state: &str) -> f64 {
        self.config
            .rules
            .skills
            .get(&u8::from(skill))
            .and_then(|definition| definition.state(state))
            .map_or(0., |state| state.life)
    }

    fn cast_special_kit(&mut self, players: &[Player]) -> Option<StoryEvent> {
        let mode = self.config.ai_team_special.as_ref()?;
        let skill = mode.equipped_kit.filter(|&skill| skill != Skill::Press)?;
        let count = self.modern.kit_count?.checked_sub(1)?;
        if self.shots.len() >= 64 || !self.config.rules.skills.contains_key(&u8::from(skill)) {
            return None;
        }
        let local = &players[0];
        let shield = skill == Skill::Shield;
        let targets = if shield {
            vec![local.id.clone()]
        } else {
            players
                .iter()
                .filter(|player| !player.finished && mode.opponents.contains(&player.id))
                .map(|player| player.id.clone())
                .collect::<Vec<_>>()
        };
        if targets.is_empty() {
            return None;
        }
        let event = (self.sequence + 1) as f64;
        let skill_event = SkillEvent {
            special_id: skill,
            skill_source: SkillSource::Kit,
            kit_count: Some(count),
        };
        self.modern.kit_count = Some(count);
        if shield {
            let life = self.special_life(skill, "Affect");
            self.modern
                .protect(local.id.clone(), 40, event, self.now, life);
        } else {
            self.push_shot(Shot {
                item: -1,
                targets: targets.clone(),
                position: local.position,
                event_id: event,
                due: self.now + self.special_life(skill, "Use") + self.special_life(skill, "Set"),
                until: 0.,
                owner: Some(local.id.clone().into()),
                area: false,
                extra: ShotEffects::special(skill_event.after_cast()),
            });
        }
        let mut cast = Self::event_args(
            StoryAction::Cast,
            -1,
            targets,
            local.position,
            -1,
            event,
            Some(local.id.clone().into()),
        );
        cast.effects = EventEffects::default().with_skill(Some(skill_event));
        Some(cast)
    }

    pub fn stats(&self) -> [f64; 6] {
        [
            self.shots.len() as f64,
            self.eaten.len() as f64,
            self.shields.len() as f64,
            self.angels.len() as f64,
            self.runs.len() as f64,
            self.slots.len() as f64,
        ]
    }
    pub fn snapshot(&self) -> Value {
        json!(StorySnapshot {
            slots: &self.slots,
            eaten: &self.eaten,
            shots: &self.shots,
            shields: &self.shields,
            angels: &self.angels,
            now: self.now,
            sequence: self.sequence,
            last_ai: self.last_ai,
            dead: self.dead,
            shots_generation: self.shot_generation,
            steering: self.steering,
            slot_ready_at: &self.modern.ready,
            attempt_slot_changer_count: self
                .attempt_slot_changer_allowance
                .map(|_| self.slot_changer_count.unwrap_or(0)),
            kit_count: self.modern.kit_count,
        })
    }
    fn item_state(&self, item: &str, name: &str) -> Option<&ItemState> {
        self.config
            .rules
            .definitions
            .get(item)
            .and_then(|definition| definition.state(name))
    }
    fn state_size(&self, item: &str, name: &str) -> f64 {
        self.item_state(item, name).map_or(0., |state| state.size)
    }
    fn item_id(&self, name: &str) -> Result<i32, String> {
        self.config
            .rules
            .definitions
            .values()
            .find(|v| {
                v.name
                    .as_deref()
                    .is_some_and(|n| n.to_lowercase() == name.to_lowercase())
            })
            .and_then(|v| v.id)
            .ok_or_else(|| err(format!("Original license item identity missing: {name}")))
    }
    fn life(&self, item: i32, name: &str) -> f64 {
        self.item_state(&item.to_string(), name)
            .map_or(0., |state| state.life)
    }
    pub fn license_flags<C: ItemContext>(&self, world: &C) -> Result<LicenseFlags, String> {
        let mut targets = vec![];
        for source in self.config.players.iter().skip(1) {
            let handle = source.target_handle;
            if handle == 0 {
                continue;
            }
            targets.push(world.license_target_flags(handle, source.target_index as usize)?);
        }
        let change = self.config.school_change_item().is_some();
        let card_spent = self
            .attempt_slot_changer_allowance
            .zip(self.slot_changer_count)
            .map(|(issued, remaining)| remaining < issued);
        Ok(LicenseFlags {
            targets,
            item_uses: self.item_uses.clone(),
            shield_blocked: self
                .config
                .school_shield_lesson()
                .then_some(self.shield_blocked),
            devil_encountered: self
                .config
                .school_devil_lesson()
                .then_some(self.school_devil_count != 0),
            water_sequence_entered: self
                .config
                .school_water_lesson()
                .then_some(self.school_water_stage == license::WaterStage::Fly),
            item_changed: card_spent.filter(|_| change),
            slots_reordered: card_spent.filter(|_| !change),
        })
    }
    fn phase<C: ItemContext>(&self, world: &mut C) -> Result<u32, String> {
        let handle = self.config.rule_handle;
        if handle != 0 {
            world.rule_phase(handle)
        } else {
            Ok(self.config.phase)
        }
    }
    fn players<C: ItemContext>(&self, world: &mut C) -> Result<Vec<Player>, String> {
        if let Some(rows) = &self.diagnostic {
            return Ok(rows.clone());
        }
        let rule = self.config.rule_handle;
        let fleet = self.config.scenario_handle;
        if rule == 0 {
            return Err(err("Story item service lacks native rule"));
        }
        let phase = self.phase(world)?;
        let body = world.buffer(1, 0, 0, 0, 18, None).map_err(err)?;
        let route = world.buffer(3, 6, 0, 0, 9, None).map_err(err)?;
        let ids = &self.config.players;
        let (interaction, scales) = if let Some(driver) = self.local_driver {
            (driver.interaction, driver.scales)
        } else {
            world.item_driver_state(self.config.session, self.config.race)?
        };
        let active = interaction && world.buffer(1, 1, 0, 14, 1, None).map_err(err)?[0] == 0.;
        let local = ids
            .first()
            .ok_or_else(|| err("Missing local story item actor"))?;
        let mut players = vec![Player {
            id: local.id.clone(),
            team: local.team,
            position: [body[0], -body[2], body[1]],
            progress: route[4],
            finished: phase >= 3,
            _diagnostic_right: None,
            equipment: local.equipment,
            up: Some([body[15], -body[17], body[16]]),
            active: Some(active),
            moving: false,
            water_bomb_position: None,
            route_actor: Some(0),
            body: CollisionBody::from_native(
                [body[0], -body[2], body[1]],
                [
                    body[9], -body[12], body[15], -body[11], body[14], -body[17], body[10],
                    -body[13], body[16],
                ],
                [
                    world.buffer(1, 0, 0, 257, 1, None).map_err(err)?[0] * scales[0],
                    world.buffer(1, 0, 0, 258, 1, None).map_err(err)?[0] * scales[1],
                    1.,
                ],
            ),
        }];
        let rows = if fleet != 0 {
            world.scenario_observation(fleet)?
        } else {
            Vec::new()
        };
        // The compatibility snapshot normalized non-finite numeric words
        // before reading participants. Preserve that when using the typed row.
        let finite_or_zero = |value: f64| if value.is_finite() { value } else { 0. };
        for id in ids.iter().skip(1) {
            let target = id.target_handle;
            if target != 0 {
                let row = world.license_target_observation(target, id.target_index as usize)?;
                players.push(Player {
                    id: id.id.clone(),
                    team: id.team,
                    position: finite_vector(row.position)
                        .ok_or_else(|| err("Invalid native target position"))?,
                    progress: finite_or_zero(row.progress),
                    finished: row.finished,
                    _diagnostic_right: None,
                    equipment: id.equipment,
                    up: finite_vector(row.up),
                    active: Some(true),
                    moving: false,
                    water_bomb_position: None,
                    body: CollisionBody::default(),
                    route_actor: None,
                });
                continue;
            }
            let row = (id.actor as usize)
                .checked_sub(1)
                .and_then(|index| rows.get(index))
                .ok_or_else(|| err("Story item participant has no native pose owner"))?;
            players.push(Player {
                id: id.id.clone(),
                team: id.team,
                position: row.position.values().map(finite_or_zero),
                progress: finite_or_zero(row.route.distance),
                finished: finite_or_zero(row.route.lap) > self.config.total_laps,
                _diagnostic_right: None,
                equipment: id.equipment,
                up: finite_vector(row.item_up),
                active: Some(row.item_active),
                moving: finite_or_zero(row.speed) > 0.,
                water_bomb_position: None,
                body: CollisionBody::from_native(row.body.position, row.body.matrix, row.body.half),
                route_actor: Some(row.route_actor),
            });
        }
        Ok(players)
    }
    fn order<C: ItemContext>(&self, world: &mut C) -> Result<Vec<Player>, String> {
        let mut rows = self
            .players(world)?
            .into_iter()
            .filter(|p| !p.finished)
            .collect::<Vec<_>>();
        rows.sort_by(|a, b| b.progress.total_cmp(&a.progress));
        Ok(rows)
    }
    fn event_args(
        action: StoryAction,
        item: i32,
        targets: Vec<String>,
        position: [f64; 3],
        cube: i32,
        event_id: f64,
        owner: Option<ItemOwner>,
    ) -> StoryEvent {
        StoryEvent {
            action,
            item,
            targets,
            position,
            cube,
            event_id,
            owner: owner.unwrap_or_else(|| "local".into()),
            effects: EventEffects::default(),
        }
    }
    fn event<C: ItemContext>(&mut self, world: &mut C, c: &Value) -> Result<Value, String> {
        let position = if c.get("position").is_some() {
            finite3(&c["position"]).ok_or_else(|| err("Invalid item event position"))?
        } else {
            self.players(world)?[0].position
        };
        let owner: ItemOwner = if c["owner"].is_null() {
            "local".into()
        } else {
            ItemOwner::deserialize(&c["owner"]).map_err(err)?
        };
        let fields = LegacyEventFields {
            action: c["action"].as_str().unwrap_or(""),
            item: c["item"].as_i64().unwrap_or(-1),
            targets: c["targets"].as_array().map_or(&[][..], Vec::as_slice),
            position,
            cube: c["cube"].as_i64().unwrap_or(-1),
            event_id: c["eventId"].as_f64().unwrap_or(0.),
            effects: LegacyEventEffects::from_wire(c),
        };
        self.publish_legacy_event(world, owner, fields)
    }

    fn publish_legacy_event<C: ItemContext>(
        &mut self,
        world: &mut C,
        owner: ItemOwner,
        fields: LegacyEventFields<'_>,
    ) -> Result<Value, String> {
        let header = self.publish_event_header(world, owner)?;
        let transaction = self
            .runs
            .last()
            .and_then(|run| run.program.transaction_id())
            .filter(|_| matches!(fields.action, "sync" | "reorder"))
            .map(|id| EventTransaction {
                transaction_id: id,
                transaction_accepted: fields.action == "reorder",
            });
        let publication = LegacyPublishedEvent {
            event: PublishedEvent {
                header,
                slots: &self.slots,
                slot_ready_at: &self.modern.ready,
                fields,
            },
            transaction,
        };
        let out = serde_json::to_value(&publication).map_err(err)?;
        // Store the receipt before a listener can reenter with the same ID.
        if let Some(transaction) = publication.transaction {
            self.reorder_receipts.insert(
                transaction.transaction_id.to_owned(),
                ReorderReceipt::retain(&out),
            );
        }
        Ok(out)
    }

    fn publish_event_header<C: ItemContext>(
        &mut self,
        world: &mut C,
        owner: ItemOwner,
    ) -> Result<EventHeader, String> {
        let (player_id, stage_source) = match owner {
            ItemOwner::Kart(id) => (Some(id), None),
            ItemOwner::Stage(source) => {
                if !self
                    .players(world)?
                    .iter()
                    .any(|p| p.id == source.anchor_player_id)
                {
                    return Err(err("Stage item anchor is absent from the race roster"));
                }
                (None, Some(source))
            }
        };
        self.sequence += 1;
        Ok(EventHeader {
            kind: "p872-item",
            room_id: "story",
            race_id: "story",
            player_id,
            stage_source,
            sequence: self.sequence,
            at_ms: self.now,
            attempt_slot_changer_count: self
                .attempt_slot_changer_allowance
                .map(|_| self.slot_changer_count.unwrap_or(0)),
        })
    }

    fn push(&mut self, program: Program, nested: bool) {
        let context = if nested {
            self.runs.last().map_or(self.next_context, |r| r.context)
        } else {
            self.next_context += 1;
            self.next_context
        };
        self.runs.push(Run {
            context,
            program,
            draw_total: None,
            integer_draw: false,
            result: ContinuationReply::initial(nested),
        })
    }
    fn continuation_input(&self, wire: &Value) -> Option<ContinuationInput> {
        let pending = self.runs.last()?;
        Some(if pending.draw_total.is_some() {
            ContinuationInput::Random(wire.as_f64())
        } else {
            ContinuationInput::Reply {
                result: (!pending.result.nested).then(|| ContinuationReply::retain(wire)),
                receipt: pending
                    .program
                    .transaction_id()
                    .map(|_| ReorderReceipt::retain(wire)),
            }
        })
    }

    fn drive<C: ItemContext>(
        &mut self,
        world: &mut C,
        response: Option<ContinuationInput>,
    ) -> Result<ContinuationEffect, String> {
        let mut response = response;
        for _ in 0..2048 {
            let mut run = self
                .runs
                .pop()
                .ok_or_else(|| err("Missing item continuation"))?;
            let nested = run.result.nested;
            let roll = if let Some(total) = run.draw_total.take() {
                let Some(ContinuationInput::Random(Some(value))) = response.take() else {
                    return Err(err("Missing story item random value"));
                };
                let roll = if run.integer_draw {
                    value
                } else {
                    if !value.is_finite() || value < 0. || value >= 1. {
                        return Err(err("Invalid story item random value"));
                    }
                    (value * total as f64).floor()
                };
                if roll.fract() != 0. || roll < 0. || roll >= total as f64 {
                    return Err(err("Invalid story item random modulus"));
                }
                Some(roll as u32)
            } else {
                None
            };
            if let Some(ContinuationInput::Reply { result, receipt }) = response.take() {
                if let Some((transaction, receipt)) = run.program.transaction_id().zip(receipt) {
                    self.reorder_receipts.insert(transaction.into(), receipt);
                }
                if let Some(result) = result {
                    run.result = result;
                }
            }
            match std::mem::replace(&mut run.program, Program::Done) {
                Program::Updating {
                    mut task,
                    mut draws,
                } => {
                    if let Some(roll) = roll {
                        draws.push(roll);
                    }
                    let mut entropy = rules::Entropy {
                        values: &draws,
                        cursor: 0,
                    };
                    let step = self.update_shot_step(world, &mut task, &mut entropy)?;
                    if !matches!(step, modern::Step::Draw(_)) {
                        draws.clear();
                    }
                    if matches!(step, modern::Step::Event(_) | modern::Step::Draw(_))
                        && task.processing_shots()
                        && task.generation == self.shot_generation
                    {
                        if let Some(current) = &task.shot {
                            if let Some(shot) = self.shots.iter_mut().find(|shot| {
                                shot.event_id == current.event_id && shot.owner == current.owner
                            }) {
                                *shot = current.clone();
                            }
                        }
                    }
                    run.program = Program::Updating { task, draws };
                    match step {
                        modern::Step::Done => {
                            run.program = Program::Done;
                            self.runs.push(run);
                        }
                        modern::Step::Continue => self.runs.push(run),
                        modern::Step::Draw(total) => {
                            run.draw_total = Some(total);
                            self.runs.push(run);
                            return Ok(ContinuationEffect::Random {
                                total,
                                integer: None,
                            });
                        }
                        modern::Step::Event(args) => {
                            self.runs.push(run);
                            return Ok(ContinuationEffect::Event(args));
                        }
                    }
                }
                Program::Native {
                    mut task,
                    mut draws,
                } => {
                    if let Some(roll) = roll {
                        draws.push(roll);
                    }
                    let mut entropy = rules::Entropy {
                        values: &draws,
                        cursor: 0,
                    };
                    let step = self.native_step(world, &mut task, &mut entropy, &run.result)?;
                    if !matches!(step, modern::Step::Draw(_)) {
                        draws.clear();
                    }
                    match step {
                        modern::Step::Done => {
                            if let NativeTask::ReceivedGift(gift) = task {
                                if let Some(reply) = gift.contact_reply {
                                    run.result = reply;
                                }
                            }
                            run.program = Program::Done;
                            self.runs.push(run);
                        }
                        modern::Step::Continue => {
                            run.program = Program::Native { task, draws };
                            self.runs.push(run);
                        }
                        modern::Step::Draw(total) => {
                            run.program = Program::Native { task, draws };
                            run.draw_total = Some(total);
                            self.runs.push(run);
                            return Ok(ContinuationEffect::Random {
                                total,
                                integer: None,
                            });
                        }
                        modern::Step::Event(args) => {
                            run.program = Program::Native { task, draws };
                            self.runs.push(run);
                            return Ok(ContinuationEffect::Event(args));
                        }
                    }
                }
                Program::Done => {
                    if nested {
                        continue;
                    }
                    return Ok(ContinuationEffect::Done(run.result));
                }
                Program::Decision {
                    mut decision,
                    update,
                } => match decision.advance(roll)? {
                    Draw::Pick(total) => {
                        run.program = Program::Decision { decision, update };
                        run.draw_total = Some(total);
                        let integer = run.integer_draw;
                        self.runs.push(run);
                        return Ok(ContinuationEffect::Random {
                            total,
                            integer: Some(integer),
                        });
                    }
                    Draw::Done(value) => {
                        if !update {
                            run.program = Program::Done;
                            if !nested {
                                run.result = ContinuationReply::decision(value);
                            }
                            self.runs.push(run);
                        } else {
                            let program = match value {
                                Some(value) => self.modern_npc(
                                    world,
                                    Some(value.item),
                                    value.actor_id.as_player(),
                                    value.target_id.as_player(),
                                )?,
                                None => Program::Done,
                            };
                            run.program = program;
                            self.runs.push(run);
                        }
                    }
                },
                Program::ScheduleUpdate { time, ai_done } => {
                    if !ai_done {
                        run.program = Program::ScheduleUpdate {
                            time,
                            ai_done: true,
                        };
                        self.runs.push(run);
                        if self.ai.enabled {
                            let last = *self.last_ai.get_or_insert(time);
                            if time - last > 3000. {
                                self.last_ai = Some(time);
                                let ordered = self.order(world)?;
                                let rows = self
                                    .players(world)?
                                    .into_iter()
                                    .map(|player| {
                                        let rank =
                                            ordered.iter().position(|row| row.id == player.id)?;
                                        Some(DecisionPlayer {
                                            id: DecisionIdentity::Player(player.id),
                                            team: player.team.map(|team| team as usize),
                                            progress: player.progress,
                                            rank: rank as f64,
                                        })
                                    })
                                    .collect::<Option<Vec<_>>>();
                                if let Some(rows) = rows {
                                    self.push(
                                        Program::Decision {
                                            decision: Decision::from_native(
                                                {
                                                    let mut parameters =
                                                        self.ai.parameters.map_err(err)?;
                                                    parameters.team_mode = self.config.team_mode;
                                                    parameters
                                                },
                                                rows,
                                            )?,
                                            update: true,
                                        },
                                        true,
                                    )
                                }
                            }
                        }
                        continue;
                    }
                    let queue = self.shots.clone();
                    run.program = Program::Updating {
                        task: Box::new(ShotUpdate::new(queue, self.shot_generation)),
                        draws: vec![],
                    };
                    self.runs.push(run);
                }
            }
        }
        Err(err("Story item continuation budget"))
    }

    fn begin<C: ItemContext>(
        &mut self,
        world: &mut C,
        action: BeginAction<'_>,
    ) -> Result<ContinuationEffect, String> {
        let integer_draw = matches!(&action, BeginAction::Decision(_));
        let program = match action {
            BeginAction::Request(request) => Program::native(self.request_modern(world, request)?),
            BeginAction::Npc {
                item,
                actor,
                target,
            } => self.modern_npc(world, item, actor, target)?,
            BeginAction::Roads => Program::native(NativeTask::Roads(Roads {
                cursor: 1,
                phase: RoadPhase::FindTrap,
            })),
            BeginAction::TeamScript(tag) => self
                .team_script(world, tag)?
                .map_or(Program::Done, |event| {
                    Program::native(NativeTask::emit(event))
                }),
            BeginAction::Decision(decision) => Program::Decision {
                decision,
                update: false,
            },
            BeginAction::Update(_) if self.dead => Program::Done,
            BeginAction::Update(now) => {
                if !now.is_finite()
                    || now.fract() != 0.
                    || now < self.now
                    || now > 9007199254740991.
                {
                    return Err(err("Invalid story item clock"));
                }
                self.now = now;
                self.modern.siren_update(now);
                match self.phase(world)? {
                    1 if self.scenario_cubes_enabled() => {
                        let players = self.players(world)?;
                        let events = self.collect_scenario_cubes(&players, true);
                        Program::native(NativeTask::Events { events, cursor: 0 })
                    }
                    2 => Program::ScheduleUpdate {
                        time: now,
                        ai_done: false,
                    },
                    _ => Program::Done,
                }
            }
        };
        self.push(program, false);
        self.runs.last_mut().unwrap().integer_draw = integer_draw;
        self.drive(world, None)
    }

    pub fn decode_command<'a>(&self, wire: &'a Value) -> StoryRequest<'a> {
        let op = wire["op"].as_str().unwrap_or("");
        StoryRequest {
            context: if matches!(op, "begin" | "license-surface") {
                self.next_context + 1
            } else {
                wire["context"].as_f64().unwrap_or(0.) as u64
            },
            resumes: op == "next",
            cleanup_on_error: matches!(op, "begin" | "next" | "license-surface"),
            diagnostic: wire
                .get("diagnosticPlayers")
                .map(|rows| Vec::<Player>::deserialize(rows).map_err(err)),
            phase: wire
                .get("phase")
                .map(|phase| phase.as_f64().unwrap_or(0.) as u32),
            ai: wire.get("ai").map(ScheduledAi::read),
            command: StoryCommand::from_wire(
                op,
                wire,
                self.config.rule_handle != 0,
                self.slots.len(),
            ),
        }
    }

    pub fn apply<C: ItemContext>(
        &mut self,
        world: &mut C,
        request: StoryRequest<'_>,
    ) -> Result<StoryResponse, String> {
        let StoryRequest {
            context,
            resumes,
            cleanup_on_error,
            diagnostic,
            phase,
            ai,
            command,
        } = request;
        if resumes && self.runs.last().is_none_or(|run| run.context != context) {
            return Err(err("Stale story item continuation"));
        }
        let result = (|| {
            if let Some(rows) = diagnostic {
                self.diagnostic = Some(rows?);
            }
            if let Some(phase) = phase {
                self.config.phase = phase;
            }
            if let Some(ai) = ai {
                self.ai = ai;
            }
            self.apply_command(world, command?, context)
                .map(StoryResponse)
        })();
        if result.is_err() && context != 0 && cleanup_on_error {
            self.runs.retain(|run| run.context != context);
        }
        result
    }

    #[cfg(test)]
    fn command<C: ItemContext>(&mut self, world: &mut C, wire: &Value) -> Result<Value, String> {
        let request = self.decode_command(wire);
        serde_json::to_value(self.apply(world, request)?).map_err(err)
    }

    fn apply_command<C: ItemContext>(
        &mut self,
        world: &mut C,
        command: StoryCommand<'_>,
        context: u64,
    ) -> Result<StoryReply, String> {
        match command {
            StoryCommand::FindItem(name) => Ok(StoryReply::Item(self.item_id(name)?)),
            StoryCommand::CubeOrdinal(cube) => Ok(StoryReply::Cube(
                cube.and_then(|cube| self.cube_ordinal(cube)),
            )),
            StoryCommand::LicenseConfig(loadout) => {
                let mut cube = vec![];
                for name in loadout.cube_items.split(',').filter(|v| !v.is_empty()) {
                    cube.push(self.item_id(name)?);
                }
                let mut initial = vec![];
                for name in loadout.initial_items() {
                    initial.push(self.item_id(name)?);
                }
                Ok(StoryReply::Loadout { cube, initial })
            }
            StoryCommand::LicenseAcceptsSurface(tag) => {
                Ok(StoryReply::Flag(self.accepts_license_surface(tag)))
            }
            StoryCommand::LicenseSurface {
                tag,
                phase,
                position,
            } => self
                .license_surface(world, tag, phase, position, None)
                .map(StoryReply::LicenseSurface),
            StoryCommand::LicenseSteering => Ok(StoryReply::Flag(self.steering)),
            StoryCommand::LicenseReset => {
                if let Some(allowance) = self.attempt_slot_changer_allowance {
                    self.slot_changer_count = Some(allowance);
                }
                self.reorder_receipts.clear();
                self.modern = rules::State::with_slots(self.slots.len());
                self.slots.fill(-1);
                for (index, name) in self
                    .config
                    .license_exam
                    .iter()
                    .flat_map(|exam| exam.parameters.initial_items())
                    .enumerate()
                {
                    if index >= self.slots.len() {
                        return Err(err("Original license initial inventory capacity"));
                    }
                    self.slots[index] = self.item_id(name)?;
                }
                self.eaten.clear();
                self.shots.clear();
                for update in self
                    .runs
                    .iter_mut()
                    .filter_map(|run| run.program.shot_update())
                {
                    update.queue.clear();
                }
                self.shields.clear();
                self.angels.clear();
                self.last_ai = None;
                self.entered.clear();
                self.steering = false;
                self.item_uses.clear();
                self.shield_blocked = false;
                self.school_devil_count = 0;
                self.school_water_stage = Default::default();
                Ok(StoryReply::Empty)
            }
            StoryCommand::Flags => self.license_flags(world).map(StoryReply::LicenseFlags),
            StoryCommand::LicenseEvent {
                local_cast,
                hit_targets,
            } => self
                .apply_license_event(world, local_cast, hit_targets.into_iter())
                .map(StoryReply::LicenseFlags),
            StoryCommand::Pick { raw, total } => {
                if !raw.is_finite() || raw < 0. || raw >= 1. {
                    return Err(err("Invalid story item random value"));
                }
                Ok(StoryReply::Pick((raw * total).floor()))
            }
            StoryCommand::NpcTarget {
                item,
                actor,
                target,
            } => {
                let players = self.players(world)?;
                let Some(actor) = players.iter().find(|p| p.id == actor) else {
                    return Ok(StoryReply::Empty);
                };
                if [6, 10, 11, 12, 13].contains(&item) {
                    return Ok(StoryReply::Target(Some(actor.id.clone())));
                }
                let eligible = |p: &&Player| self.opponent(&actor.id, p, &players);
                if let Some(requested) = players.iter().filter(eligible).find(|p| p.id == target) {
                    return Ok(StoryReply::Target(Some(requested.id.clone())));
                }
                let mut rows = players.iter().filter(eligible).collect::<Vec<_>>();
                rows.sort_by(|a, b| {
                    (a.progress - actor.progress)
                        .abs()
                        .total_cmp(&(b.progress - actor.progress).abs())
                });
                Ok(StoryReply::Target(rows.first().map(|p| p.id.clone())))
            }
            StoryCommand::Support { item, owner } => {
                let players = self.players(world)?;
                let team = players.iter().find(|p| p.id == owner).and_then(|p| p.team);
                let ids = players
                    .iter()
                    .filter(|p| p.team == team)
                    .map(|p| p.id.clone())
                    .collect::<Vec<_>>();
                if item == 11 {
                    let deadline = self.now + self.life(item, "Affect");
                    for id in &ids {
                        set_protection_deadline(&mut self.angels, id.clone(), deadline);
                        self.modern.protect(
                            id.clone(),
                            11,
                            self.sequence as f64 + 1.,
                            self.now,
                            self.life(11, "Affect"),
                        );
                    }
                }
                if item == 12 {
                    self.cancel_ufo(&ids);
                    let fleet = self.config.scenario_handle;
                    if fleet != 0 {
                        world.scenario_items(fleet, |scenario| {
                            scenario.clear_support_slowdown(owner)
                        })?;
                    }
                }
                Ok(StoryReply::Participants(ids))
            }
            StoryCommand::EmpActive { use_requested } => {
                if !use_requested || self.slots.first() != Some(&12) {
                    return Ok(StoryReply::Flag(false));
                }
                let mut active = self
                    .shots
                    .iter()
                    .any(|shot| shot.item == 3 && shot.targets.iter().any(|id| id == "ai-0"));
                let fleet = self.config.scenario_handle;
                if fleet != 0 {
                    let rows = world.scenario_observation(fleet)?;
                    active |= rows
                        .first()
                        .is_some_and(|row| f64::from(row.slow_until) > self.now);
                }
                Ok(StoryReply::Flag(active))
            }
            StoryCommand::Event(wire) => self.event(world, wire).map(StoryReply::ListenerEvent),
            StoryCommand::State { item, name } => Ok(self
                .item_state(item, name)
                .map_or(StoryReply::MissingItemState { life: 0 }, |state| {
                    StoryReply::ItemState(state.wire.clone())
                })),
            StoryCommand::Order => Ok(StoryReply::Participants(
                self.order(world)?.iter().map(|p| p.id.clone()).collect(),
            )),
            StoryCommand::Configure { edits, ai } => {
                self.config.apply_edits(edits);
                if let Some(ai) = ai {
                    self.ai = ai;
                }
                Ok(StoryReply::Empty)
            }
            StoryCommand::Bind(edits) => {
                self.config.apply_edits(edits);
                Ok(StoryReply::Empty)
            }
            StoryCommand::ResetSlots(initial) => {
                if let Some(allowance) = self.attempt_slot_changer_allowance {
                    self.slot_changer_count = Some(allowance);
                }
                self.reorder_receipts.clear();
                self.modern.ready.fill(0.);
                self.modern.held = None;
                let capacity = self.slots.len();
                self.slots.copy_from_slice(&initial.items[..capacity]);
                Ok(StoryReply::Empty)
            }
            StoryCommand::LicenseRoadsReset => {
                self.modern.road_tags.clear();
                self.modern.license_traps_initialized = false;
                Ok(StoryReply::Empty)
            }
            StoryCommand::Snapshot => Ok(StoryReply::Snapshot(self.snapshot())),
            StoryCommand::ItemReceipt(transaction) => Ok(StoryReply::Acknowledgment(
                self.reorder_receipts
                    .get(transaction)
                    .and_then(|value| value.acknowledgment.clone()),
            )),
            StoryCommand::Abort => {
                self.runs.retain(|r| r.context != context);
                Ok(StoryReply::Empty)
            }
            StoryCommand::Stop => {
                self.dead = true;
                self.shots.clear();
                self.shot_generation += 1;
                Ok(StoryReply::Empty)
            }
            StoryCommand::Drop => {
                self.dead = true;
                self.modern = Default::default();
                self.shields.clear();
                self.angels.clear();
                self.eaten.clear();
                self.shots.clear();
                self.runs.clear();
                Ok(StoryReply::Empty)
            }
            StoryCommand::Begin { kind, args } => {
                if self.runs.len() >= 32 {
                    return Err(err("Story item callback recursion budget"));
                }
                if kind == "request" && args["action"].as_str().unwrap_or("") == "reorder" {
                    if let Some(receipt) = self
                        .reorder_receipts
                        .get(args["transactionId"].as_str().unwrap_or(""))
                    {
                        return Ok(StoryReply::DuplicateReceipt {
                            done: true,
                            result: receipt.clone(),
                            context,
                        });
                    }
                }
                let action = BeginAction::read(kind, args)?;
                self.begin(world, action)
                    .map(|effect| StoryReply::Continuation(effect.into_wire(context)))
            }
            StoryCommand::Next(value) => {
                let input = value.and_then(|wire| self.continuation_input(wire));
                self.drive(world, input)
                    .map(|effect| StoryReply::Continuation(effect.into_wire(context)))
            }
        }
    }
}
#[cfg(test)]
mod tests;
