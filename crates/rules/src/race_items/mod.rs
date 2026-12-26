//! One item clock for the whole field. The caller supplies poses, team IDs and
//! button edges. Story stages can also issue direct NPC casts.
use crate::item_presentation::{identity_mat4, place_world_matrix, FlightKind, ItemFlightState};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[cfg(test)]
mod acquisition;
pub(crate) mod area_ufo;
mod cloud;
#[cfg(test)]
mod coins;
pub use cloud::{Cloud, Goggles};
mod devil;
mod draw;
#[cfg(test)]
mod enchant;
pub mod geometry;
mod identity;
mod mine;
pub use mine::MineMotion;
pub mod recovery;
mod rocket;
mod slot_lock;
use slot_lock::SlotLocks;
mod story_ai;
pub use story_ai::StoryAi;
mod talisman;
pub use talisman::Talisman;
#[cfg(any(test, feature = "test-fixtures"))]
pub mod test_fixtures;
#[cfg(test)]
mod tests;
pub mod validation;
mod view;
pub use draw::Draws;
pub use identity::{slot_icon, Item};
pub use view::{ItemView, LockArt, SlotLockView, Visible};
pub type Point = [f64; 3];
use crate::TICK_MS;

// Ordinary room pickups and all inventory gifts use the same race clock.
pub(crate) const ITEM_DELAY_MS: u32 = 500;

fn item_usable_at(now: u32) -> u32 {
    now.saturating_add(ITEM_DELAY_MS)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum ItemMode {
    #[default]
    Ordinary,
    CrossoverIndi,
    DeathMatchTeam,
}

/// Prepared input to the shared clock. No asset paths, playback or scene handles.
pub struct ItemRules {
    pub mode: ItemMode,
    pub cubes: Vec<Point>,
    pub cube_ms: u32,
    pub radius: f64,
    pub balloon: Option<(u32, u32)>,
    pub balloon_lives: [u32; 2],
    pub defs: BTreeMap<String, Definition>,
    pub bonuses: BTreeMap<u16, Bonus>,
    pub karts: Vec<u16>,
    pub gear: Vec<Accessories>,
    pub draws: Draws,
}
/// Resolved once from the prepared kart, before any mission or room is attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct ItemParameters {
    pub capacity: usize,
    pub boost_ms: u32,
    pub animal_ms: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    story_ex: bool,
}
impl ItemParameters {
    /// No inventory on the stage command path. Neither duration
    /// comes from a kart. AnimalBooster is not a stage candidate.
    pub const STORY_NPC: Self = Self {
        capacity: 0,
        boost_ms: 3000,
        animal_ms: 0,
        story_ex: false,
    };

    pub fn story_npc(ex: bool) -> Self {
        Self {
            story_ex: ex,
            ..Self::STORY_NPC
        }
    }

    pub fn contact_drag(self, item: Item) -> bool {
        self.story_ex
            && matches!(
                item,
                Item::Banana | Item::Oil | Item::Siren | Item::SirenShield
            )
    }

    pub fn new(slots: f64, boost: f64, animal: f64) -> Result<Self, &'static str> {
        // A zero animal duration means the kart uses its ordinary item boost.
        let animal = if animal == 0. { boost } else { animal };
        if ![1., 2., 3.].contains(&slots)
            || [boost, animal]
                .iter()
                .any(|v| !(1.0..=f64::from(u32::MAX)).contains(v))
        {
            return Err("Invalid kart item capacity or booster duration");
        }
        Ok(Self {
            capacity: slots as usize,
            boost_ms: boost as u32,
            animal_ms: animal as u32,
            story_ex: false,
        })
    }
}

#[derive(Default)]
pub struct Definition {
    pub use_ms: u32,
    pub affect_ms: u32,
    pub small_ms: Option<u32>,
    pub duration: BTreeMap<&'static str, u32>,
    pub radius: f64,
    pub blast: f64,
}
impl Definition {
    pub fn life(&self, phase: &str) -> u32 {
        self.duration.get(phase).copied().unwrap_or_default()
    }
}
#[derive(Default, Serialize)]
pub struct Bonus {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub opening: Vec<Item>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud_alpha: Option<f32>,
    pub firing: BTreeMap<String, (String, u32)>,
    pub fired: BTreeMap<String, (String, u32)>,
    pub transforms: BTreeMap<String, (String, u32)>,
    pub chance: BTreeMap<String, u32>,
}
impl Bonus {
    // Only a plain mine has the character bonus gate. Missing columns
    // consume no rolls, and the two egg columns cover the whole family.
    fn eat_mine(&self, item: Item, gear: Accessories, rng: &mut u32) -> Option<&'static str> {
        let check =
            |key: &str, rng: &mut u32| self.chance.get(key).is_some_and(|p| roll(rng, 100) < *p);
        if item == Item::Mine && check("eatMine", rng) && roll(rng, 100) < gear.lucci_mine {
            return Some("eatBonus");
        }
        ((item == Item::Mine && check("mine", rng))
            || check("mineWithKindOfEgg", rng)
            || check("mineWithEggMine", rng))
        .then_some("eat")
    }

    pub fn resists(&self, name: &str, roll: u32) -> bool {
        self.applies(
            match name {
                "waterFly" => "waterfly",
                "waterBomb" => "onlyWaterBomb",
                _ => name,
            },
            roll,
        )
    }
    pub fn applies(&self, key: &str, roll: u32) -> bool {
        self.chance.get(key).is_some_and(|p| roll < *p)
    }
    /// A fly that gets past the receiver's defenses can arm a timer on
    /// that kart. The broader column takes precedence, even at zero.
    pub fn fly_timer(&self, item: Item) -> Option<(Item, u32)> {
        let all = self.chance.get("allflyToAllBomb");
        let (bomb, chance) = match item {
            Item::WaterFly => (
                Item::TimeBomb,
                all.or_else(|| self.chance.get("waterflyToWaterBomb"))?,
            ),
            Item::WaterbombFly => (Item::TimeBomb, all?),
            Item::InfectedWaterFly => (Item::TimeInfectedBomb, all?),
            Item::SnowWaterFly => (Item::TimeSnowBomb, all?),
            _ => return None,
        };
        Some((bomb, *chance))
    }

    pub fn convert(&self, item: &str, roll: u32) -> String {
        self.transforms
            .get(item)
            .filter(|(_, p)| roll < *p)
            .map_or_else(|| item.to_owned(), |(v, _)| v.clone())
    }
}
fn no_guards(mask: &u8) -> bool {
    *mask == 0
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Cast {
    pub id: u64,
    pub warned: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub headband_pending: bool,
    pub launched: bool,
    pub impact_anchor: Option<[f64; 16]>,
    pub contacts: u8,
    /// Suppress duplicate guard cues while the same protection is active.
    #[serde(skip_serializing_if = "no_guards")]
    pub siren_guarded: u8,
    pub phase: &'static str,
    pub flight: Option<ItemFlightState>,
    pub owner: usize,
    #[serde(rename = "name", serialize_with = "Item::serialize_name")]
    pub item: Item,
    pub start: u32,
    pub from: Point,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_trigger_at: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mine_up: Option<Point>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mine_launch: Option<Box<MineMotion>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub banana_pose: Option<Box<[f64; 16]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud: Option<Box<Cloud>>,
    pub target: usize,
    pub impact: u32,
    pub end: u32,
    pub hit: bool,
}

impl Cast {
    /// Only hits with a kart pose can release the stun when they end.
    pub fn is_anchored_hit(&self) -> bool {
        self.hit && self.impact_anchor.is_some()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct Accessories {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goggles: Option<Goggles>,
    pub headband: u32,
    /// An equipped ordinary pet gets a separate draw after the kart fails.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pet_devil: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pet_rocket: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pet_water_bomb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pet_snow_bomb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pet_water_fly: Option<u32>,
    pub lucci_ufo: u32,
    pub lucci_mine: u32,
    pub lucci_force_zone: u32,
}

pub fn diff(a: Point, b: Point) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f64>()
}
// Shared draw order, including gear rolls on karts without bonuses.
fn roll(seed: &mut u32, n: u32) -> u32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    ((*seed as u64 * n as u64) >> 32) as u32
}
fn draw(seed: &mut u32, n: u32) -> (usize, u32) {
    (roll(seed, n) as usize, roll(seed, 100))
}
fn impact_rolls(seed: &mut u32) -> (u32, u32) {
    (roll(seed, 100), roll(seed, 100))
}
fn shield_blocks(until: u64, now: u64) -> bool {
    until > now
}
pub fn should_warn(cast: &Cast, now: u32) -> bool {
    // The standard fly and rocket clips are about one second long. Compare
    // an interval so a skipped display frame cannot lose or duplicate the cue.
    // Lightning has a separately timed Warning state parallel to Use.
    cast.item != Item::Thunderbolt
        && !cast.warned
        && !cast.hit
        && now >= cast.start
        && now < cast.impact
        && cast.impact - now <= 1_000
        && cast.item != Item::LionMaskRocket
        && (cast.flight.is_some() || cast.item == Item::Snowman)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Impact {
    Other,
    Drag,
    LockdownDrag,
    ClearLockdown,
    Shrink,
    Stun,
    Spin,
    Reverse(bool),
    Push,
    ClearUfo,
}

// Keep this exhaustive. Adding an item to the pool requires choosing its
// on-contact behaviour even when its only effect is handled by the item clock.
fn impact(item: Item) -> Impact {
    use Item::*;
    match item {
        Shield | Magnet | Angel | Booster | GoldShield | ProtectShield | SuperShield
        | AnimalBooster | Oil | Cloud | RainbowCloud | DarkCloud | Cloud2 | DarkCloud2
        | RainbowCloud2 | TigerGhost | Scanning | SlotLock => Impact::Other,
        Emp => Impact::ClearUfo,
        ForceZone => Impact::Push,
        Devil | NewDevil => Impact::Reverse(item == NewDevil),
        Ufo | AreaUfo | TigerRocket | DeliveryRocket | DinoClawRocket | PantherRocket
        | HoneyBee => Impact::Drag,
        Snowman => Impact::Shrink,
        Siren | SirenShield | LionMaskRocket | Banana | BigBanana => Impact::Spin,
        Rocket | WaterFly | WaterBomb | CandyRocket | CokeBomb | CokeRocket
        | CokeRocketWorldCup | DinoEggRocket | FoxTailRocket | GoldRocket | InfectedBomb
        | InfectedWaterFly | LockdownRocket | BlockRocket | PrisonBomb | PumpkinBomb | SnowBomb
        | SnowWaterFly | SuperMagnet | Talisman | Thunderbolt | WaterbombFly | GuideRocket
        | Mine | WaterMine | DuckMine | GoldEggMine | EggMine | SpringMine | CogWheelMine
        | Barricade | AbyssBarricade | TimeBomb | TimeCokeBomb | TimeInfectedBomb
        | TimeSnowBomb | RandomRocket => Impact::Stun,
    }
}

pub fn phase_impact(item: Item, phase: &str) -> Impact {
    match phase {
        "sub" if item.lockdown() => Impact::LockdownDrag,
        "empSpecial" if item.lockdown() => Impact::ClearLockdown,
        _ => impact(item),
    }
}

pub fn stuns(item: Item) -> bool {
    matches!(impact(item), Impact::Stun | Impact::Spin)
}

impl Item {
    /// Cola, guided and random projectiles report a regular rocket to the recipient's
    /// reward table, including on a balloon-reduced hit.
    pub fn recipient_key(self) -> &'static str {
        match self {
            Self::CokeRocket
            | Self::CokeRocketWorldCup
            | Self::GuideRocket
            | Self::RandomRocket => Self::Rocket.name(),
            _ => self.name(),
        }
    }

    /// Both variants arm an EMP field after the projectile reaches its target.
    pub fn lockdown(self) -> bool {
        matches!(self, Self::LockdownRocket | Self::BlockRocket)
    }

    fn balloon_rocket(self) -> bool {
        self.lockdown()
            || matches!(
                self,
                Self::Rocket
                    | Self::GuideRocket
                    | Self::CokeRocket
                    | Self::CokeRocketWorldCup
                    | Self::RandomRocket
            )
    }
    fn persistent(self) -> bool {
        matches!(self, Self::Angel | Self::GoldShield | Self::ProtectShield)
    }
    fn defense(self) -> bool {
        matches!(
            self,
            Self::Shield | Self::Angel | Self::GoldShield | Self::SuperShield | Self::ProtectShield
        )
    }
    fn siren(self) -> bool {
        matches!(self, Self::Siren | Self::SirenShield)
    }
    fn magnet(self) -> bool {
        matches!(self, Self::Magnet | Self::SuperMagnet)
    }
    pub fn booster(self) -> bool {
        matches!(self, Self::Booster | Self::AnimalBooster)
    }
    pub fn timer(self) -> bool {
        self.name().starts_with("time")
    }
    pub fn bomb(self) -> bool {
        self.name().ends_with("Bomb") && !self.timer()
    }
    pub fn barrier(self) -> bool {
        matches!(self, Self::Barricade | Self::AbyssBarricade)
    }
    pub fn cloud(self) -> bool {
        matches!(
            self,
            Self::Cloud2
                | Self::DarkCloud2
                | Self::RainbowCloud2
                | Self::DarkCloud
                | Self::Cloud
                | Self::RainbowCloud
        )
    }
    fn allows_water_angel(self) -> bool {
        matches!(
            self,
            Self::WaterBomb | Self::PrisonBomb | Self::WaterFly | Self::WaterMine
        )
    }
    // These traps still check active shields and configured hit rewards.
    // Neither uses ordinary banana resistance or a rolled impact modifier.
    fn skips_defense_rolls(self) -> bool {
        matches!(self, Self::BigBanana | Self::Oil)
    }
    pub fn placed_mine(self) -> bool {
        matches!(
            self,
            Self::Mine
                | Self::DuckMine
                | Self::EggMine
                | Self::GoldEggMine
                | Self::SpringMine
                | Self::CogWheelMine
        )
    }
    pub fn ground(self) -> bool {
        self.placed_mine()
            || self == Self::WaterMine
            || self.cloud()
            || self.barrier()
            || matches!(
                self,
                Self::Oil | Self::ForceZone | Self::Banana | Self::BigBanana
            )
    }
    fn allies(self) -> bool {
        matches!(self, Self::Angel | Self::Emp | Self::Scanning)
    }
    fn curse(self) -> bool {
        matches!(self, Self::Devil | Self::NewDevil | Self::SlotLock)
    }
    fn fly(self) -> bool {
        self.name().ends_with("Fly") || self == Self::HoneyBee
    }
    fn aimed(self) -> bool {
        self.magnet()
            || self == Self::Snowman
            || (self.flight() == Some(FlightKind::Rocket)
                && !matches!(self, Self::GuideRocket | Self::RandomRocket))
    }
    fn destination(
        self,
        owner: usize,
        field: &[Racer],
    ) -> Result<Option<(usize, f64)>, &'static str> {
        if self.bomb() {
            Ok(Some((owner, 200.)))
        } else if self.barrier() {
            let (index, _) = Racer::leader(field).ok_or("Missing active race leader")?;
            Ok(Some((index, 70.)))
        } else {
            Ok(None)
        }
    }
    pub fn flight(self) -> Option<FlightKind> {
        if self.bomb() {
            Some(FlightKind::WaterBomb)
        } else if self.fly() {
            Some(FlightKind::WaterFly)
        } else if self.name().ends_with("Rocket")
            || matches!(self, Self::Rocket | Self::CokeRocketWorldCup)
        {
            Some(FlightKind::Rocket)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum Outcome {
    Pickup(u32),
    Cast,
    Hit,
    Blocked,
    Miss,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct ItemEvent {
    pub id: u64,
    pub owner: u8,
    pub target: u8,
    pub item: Item,
    pub outcome: Outcome,
    pub cast: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
pub struct Inventory {
    pub aim: Aim,
    // Held separately so pickups and the next slot survive release.
    #[serde(skip_serializing_if = "Option::is_none")]
    held_item: Option<Item>,
    pub slot: Option<Item>,
    reserve: [Option<Item>; 2],
    // Absolute race times in queue order, independent of a held shot.
    #[serde(skip_serializing_if = "Inventory::no_pending_pickups")]
    usable_at: [u32; 3],
    pub shield_until: u64,
    // A siren shield can overlap an ordinary one. Only the ordinary
    // shield protects against an incoming siren.
    #[serde(skip_serializing_if = "Option::is_none")]
    siren_shield_until: Option<u64>,
    /// Active GoItemSpecialShield (state 1) supplied by the independent skill.
    /// Ordinary Shield, Angel and equipment responses never grant this state.
    pub special_shield_until: u64,
    pub hit_until: u64,
    #[serde(skip_serializing_if = "SlotLocks::empty")]
    slot_locks: SlotLocks,
    // Presentation only. Keep the latest face even if a shorter cast ends first.
    #[serde(skip)]
    lock_face: Option<(LockArt, u32)>,
    // Ex contact immunity expires on the item clock, before the next hit roll.
    #[serde(skip_serializing_if = "Option::is_none")]
    contact_until: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    talisman: Option<Talisman>,
    pub scan_until: u64,
    invisible_until: u64,
    emp_until: u64,
    pub balloon_ready: u64,
    pub pop_until: u64,
}
impl Inventory {
    /// Direct snapshots expose the combined protection window.
    pub fn shield_expiry(&self) -> u64 {
        self.shield_until
            .max(self.siren_shield_until.unwrap_or_default())
    }

    fn no_pending_pickups(times: &[u32; 3]) -> bool {
        *times == [0; 3]
    }
    fn count(&self) -> usize {
        usize::from(self.slot.is_some()) + self.reserve.iter().flatten().count()
    }
    fn next_slot(&self, capacity: usize) -> Option<usize> {
        let index = self.count();
        (index < capacity.min(3)).then_some(index)
    }
    // Always write the item and its absolute deadline together. Zero is immediate.
    fn insert(&mut self, item: Item, capacity: usize, usable_at: u32) -> bool {
        let Some(index) = self.next_slot(capacity) else {
            return false;
        };
        if index == 0 {
            self.slot = Some(item);
        } else {
            self.reserve[index - 1] = Some(item);
        }
        self.usable_at[index] = usable_at;
        true
    }
    fn front_ready(&self, now: u32) -> bool {
        now >= self.usable_at[0]
    }
    fn pop(&mut self) {
        self.slot = self.reserve[0];
        self.reserve = [self.reserve[1], None];
        self.usable_at = [self.usable_at[1], self.usable_at[2], 0];
    }
    fn items(&self) -> impl Iterator<Item = Item> {
        [self.slot, self.reserve[0], self.reserve[1]]
            .into_iter()
            .flatten()
    }
    pub fn names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.items().map(Item::name)
    }
    fn blocks_use(&self, step: u64, item: Item) -> bool {
        // Talisman immobilizes the driver, but the slot still accepts Angel.
        // Other stuns and the escape motion keep their ordinary action gate.
        let stunned = self.hit_until > step && !(self.talisman.is_some() && item == Item::Angel);
        stunned || self.slot_locks.blocks(item)
    }
    fn hud(&self, step: u64, now: u32) -> ([f64; 3], [bool; 3], Option<u8>) {
        let items = [self.slot, self.reserve[0], self.reserve[1]];
        let mut slots = items.map(|s| s.map_or(-1., |i| f64::from(i.slot_id())));
        let mut notice = None;
        for (icon, deadline) in slots.iter_mut().zip(self.usable_at) {
            // At equality a press is accepted, but the normal icon still waits.
            if deadline != 0 && now <= deadline {
                // Pending slots share one panel. Even the off phase replaces
                // the previous slot's notice. Cloud (icon 0) is a valid item.
                notice = (*icon >= 0. && (deadline - now) % 300 < 200).then_some(*icon as u8);
                *icon = -1.;
            }
        }
        let disabled = std::array::from_fn(|i| {
            slots[i] >= 0. && items[i].is_some_and(|item| self.blocks_use(step, item))
        });
        (slots, disabled, notice)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct Protection {
    item: Item,
    owner: usize,
    cast: u64,
    until: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ItemState {
    // Keep registration order across the cast queue drain and checkpoint restore.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    shields: Vec<Protection>,
    pub cars: Vec<Inventory>,
    pub ready: Vec<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    story_prizes: Vec<Item>,
    pub rng: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub story_ai: Option<StoryAi>,
    pub events: Vec<ItemEvent>,
    pub last_resolved: Option<u64>,
    pub casts: Vec<Cast>,
    // Retained for late frames and cloned on rewind. Neither the phase history
    // nor its delivery cursor contributes to the gameplay checksum.
    #[serde(skip)]
    pub history: PhaseHistory,
    pub now: u32,
    pub step: u64,
    offset: usize,
    pub allies: [u8; 8],
    pub capacity: [u8; 8],
    pub awards: u32,
    pub doubles: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    opening_given: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PhaseEvent {
    /// Receiver-specific Cloud2 lifetime. Absent on full-length cues.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_ms: Option<u32>,
    /// World position at Set survives expiry of the moving cast.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<Point>,
    pub serial: u64,
    pub cast: Option<u64>,
    pub time: u32,
    pub owner: usize,
    pub target: usize,
    /// A box consumed at capacity has no prize.
    pub item: Option<Item>,
    pub phase: String,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Aim {
    #[default]
    Idle,
    Seeking,
    /// Candidate and its score (IEEE bits) outside the firing cone.
    Tracking(usize, u32),
    Locked(usize),
}

pub struct Racer {
    pub slot: u8,
    pub team: Option<u8>,
    pub pos: Point,
    pub anchor: [f64; 16],
    pub distance: f64,
    pub active: bool,
    pub pressed: bool,
    pub held: bool,
    pub cancel: bool,
    pub parameters: ItemParameters,
    pub balloon: Option<(u32, u32)>,
}
impl Racer {
    fn leader(field: &[Self]) -> Option<(usize, &Self)> {
        field
            .iter()
            .enumerate()
            .filter(|(_, p)| p.active)
            .max_by(|(_, a), (_, b)| a.distance.total_cmp(&b.distance).then(b.slot.cmp(&a.slot)))
    }

    fn opponent(&self, other: &Self) -> bool {
        self.slot != other.slot && other.active && (self.team.is_none() || self.team != other.team)
    }
}
#[derive(Debug)]
pub enum Action {
    Boost(usize, u32),
    /// World-space force for one frame, integrated by the receiving kart.
    Pull(usize, Point),
    Impact(usize),
    Balloon(usize, bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum MineLaunch {
    Center(Point),
    Side([Point; 3]),
}

#[derive(Clone, Copy)]
pub struct TrapSite {
    pub point: Point,
    pub normal: Point,
    pub launch: Option<MineLaunch>,
    pub fixed: Option<[f64; 16]>,
}

/// Queries run against the same course snapshot as the current driver poses.
/// Route destinations and trap sites use native item coordinates.
/// None keeps the scenario fallback. An empty list means all road rays missed.
pub trait ItemCourse {
    /// Per receiver, the roster indices that caused a body response this step.
    /// Scenarios and rooms without pair physics keep their proximity test.
    fn contact_sources(&self) -> Option<[u8; 8]> {
        None
    }

    fn ahead(&mut self, owner: usize, distance: f64) -> Result<Point, &'static str>;
    fn traps(
        &mut self,
        owner: usize,
        car: &Racer,
        item: Item,
    ) -> Result<Option<Vec<TrapSite>>, &'static str>;
}

// Scenario callers supply route lookahead only and retain their single trap.
struct Routes<F>(F);
impl<F: FnMut(usize, f64) -> Result<Point, &'static str>> ItemCourse for Routes<F> {
    fn ahead(&mut self, owner: usize, distance: f64) -> Result<Point, &'static str> {
        (self.0)(owner, distance)
    }
    fn traps(
        &mut self,
        _: usize,
        _: &Racer,
        _: Item,
    ) -> Result<Option<Vec<TrapSite>>, &'static str> {
        Ok(None)
    }
}

fn rear(car: &Racer) -> Point {
    std::array::from_fn(|a| car.anchor[12 + a] + car.anchor[4 + a] * 2.)
}

pub fn steps(ms: u32) -> u64 {
    u64::from(ms.div_ceil(TICK_MS))
}

fn target(item: Item, i: usize, field: &[Racer], state: &mut ItemState) -> Option<usize> {
    let car = &field[i];
    if item.defense()
        || item.booster()
        || item.bomb()
        || item.siren()
        || item.ground()
        || item.timer()
        || item.allies()
        || item.curse()
        || matches!(item, Item::TigerGhost | Item::Thunderbolt)
    {
        return Some(i);
    }
    let visible = |j: usize| state.cars[j].invisible_until <= state.step;
    if matches!(
        item,
        Item::Ufo | Item::AreaUfo | Item::GuideRocket | Item::Talisman
    ) {
        return Racer::leader(field)
            .filter(|(j, p)| car.opponent(p) && visible(*j))
            .map(|(j, _)| j);
    }
    let others = field
        .iter()
        .enumerate()
        .filter(|(j, p)| car.opponent(p) && visible(*j));
    if item == Item::RandomRocket {
        let options = others
            .filter(|(_, p)| p.distance > car.distance)
            .collect::<Vec<_>>();
        if options.is_empty() {
            return None;
        }
        return Some(options[roll(&mut state.rng, options.len() as u32) as usize].0);
    }
    if item.fly() {
        return others
            .filter(|(_, p)| p.distance > car.distance)
            .min_by(|(_, a), (_, b)| a.distance.total_cmp(&b.distance).then(a.slot.cmp(&b.slot)))
            .map(|(j, _)| j);
    }
    match aim_at(car, field, state) {
        Aim::Locked(j) => Some(j),
        _ => None,
    }
}

fn aim_at(car: &Racer, field: &[Racer], state: &ItemState) -> Aim {
    let mut body = [0.; 15];
    body[0..3].copy_from_slice(&car.pos);
    let m = place_world_matrix(car.anchor);
    body[9..12].copy_from_slice(&m[0..3]);
    for a in 0..3 {
        body[12 + a] = -m[4 + a];
    }
    let aim = crate::magnet::MagnetBody::from_words(&body);
    field
        .iter()
        .enumerate()
        .filter(|(j, p)| car.opponent(p) && state.cars[*j].invisible_until <= state.step)
        .map(|(j, p)| (j, aim.aim(p.pos), diff(p.pos, car.pos)))
        .filter(|(_, score, _)| *score < 1.)
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)))
        .map_or(Aim::Seeking, |(j, score, _)| {
            if score < 0.5 {
                Aim::Locked(j)
            } else {
                Aim::Tracking(j, score.to_bits())
            }
        })
}

impl ItemState {
    fn consume_shield(&mut self, owner: usize) {
        // Only called after a consumable protection won the contact.
        let removed = self
            .shields
            .iter()
            .position(|s| s.owner == owner)
            .map(|i| self.shields.remove(i));
        let remaining = self.shields.iter().filter(|s| s.owner == owner);
        if removed.is_some_and(|s| s.item == Item::SirenShield) {
            self.cars[owner].siren_shield_until = remaining
                .filter(|s| s.item == Item::SirenShield)
                .map(|s| s.until)
                .max();
        } else {
            self.cars[owner].shield_until = remaining
                .filter(|s| !s.item.persistent() && s.item != Item::SirenShield)
                .map(|s| s.until)
                .max()
                .unwrap_or_default();
        }
    }

    pub fn new(n: usize, boxes: usize, seed: u32) -> Self {
        Self {
            cars: vec![Inventory::default(); n],
            ready: vec![0; boxes],
            rng: seed,
            ..Default::default()
        }
    }
    /// Some missions assign one base prize to each cube at stage setup.
    /// It belongs to the cube, regardless of pickup order, rank or cooldown.
    pub fn assign_story_prizes(&mut self, pool: &[Item]) {
        self.story_prizes.clear();
        if !pool.is_empty() {
            for _ in &self.ready {
                let index = story_ai::story_roll(&mut self.rng, pool.len() as u32);
                self.story_prizes.push(pool[index as usize]);
            }
        }
    }

    /// The first countdown number grants one item per eligible driver.
    /// Keep the latch in checkpoint state, including after a slot is used.
    pub fn grant_opening_items(&mut self, rules: &ItemRules) {
        if self.opening_given {
            return;
        }
        for (car, kart) in self.cars.iter_mut().zip(&rules.karts) {
            let Some(bonus) = rules.bonuses.get(kart) else {
                continue;
            };
            if !bonus.opening.is_empty() && car.count() == 0 {
                let index = roll(&mut self.rng, bonus.opening.len() as u32);
                car.insert(bonus.opening[index as usize], 1, 0);
                self.opening_given = true;
            }
        }
    }

    pub fn flights(&self) -> impl Iterator<Item = (u64, usize, usize, u64)> + '_ {
        self.casts.iter().filter(|c| !c.hit).map(|c| {
            (
                c.id,
                c.owner,
                c.target,
                self.step + steps(c.impact.saturating_sub(self.now)),
            )
        })
    }
    pub fn checksum(&self, step: u32) -> Result<u64, String> {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        step.hash(&mut hash);
        serde_json::to_vec(self)
            .map_err(|e| e.to_string())?
            .hash(&mut hash);
        Ok(hash.finish())
    }
    fn emit(
        &mut self,
        owner: &Racer,
        target: &Racer,
        item: Item,
        outcome: Outcome,
        cast: Option<u64>,
    ) -> u64 {
        let id = (self.step << 32) | (self.offset + self.events.len()) as u64;
        self.events.push(ItemEvent {
            id,
            owner: owner.slot,
            target: target.slot,
            item,
            outcome,
            cast,
        });
        id
    }
    fn signal(&mut self, item: Item, phase: &str, owner: usize, target: usize) {
        self.signal_at(item, phase, owner, target, self.now, None);
    }
    fn signal_at(
        &mut self,
        item: impl Into<Option<Item>>,
        phase: &str,
        owner: usize,
        target: usize,
        time: u32,
        cast: Option<u64>,
    ) {
        self.history.serial += 1;
        if self.history.events.len() >= 1024 {
            self.history.events.remove(0);
        }
        self.history.events.push(PhaseEvent {
            cloud_ms: None,
            anchor: None,
            serial: self.history.serial,
            time,
            cast,
            owner,
            target,
            item: item.into(),
            phase: phase.into(),
        });
    }
    fn reward(&mut self, who: usize, car: &Racer, entry: Option<&(String, u32)>) {
        if car.parameters.capacity == 0 {
            return;
        }
        if let Some((name, chance)) = entry {
            if roll(&mut self.rng, 100) < *chance
                && self.cars[who].insert(
                    Item::parse(name).unwrap(),
                    car.parameters.capacity,
                    item_usable_at(self.now),
                )
            {
                self.awards += 1;
            }
        }
    }
    /// Resolve simultaneous pickup claims before consuming any queued item.
    pub fn tick(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        now: u32,
        step: u64,
        offset: usize,
        sample: impl FnMut(usize, f64) -> Result<Point, &'static str>,
    ) -> Result<Vec<Action>, &'static str> {
        self.tick_items(
            bank,
            field,
            now,
            step,
            offset,
            &mut Routes(sample),
            0,
            &|_| 0,
        )
    }

    pub fn tick_on_course(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        now: u32,
        step: u64,
        offset: usize,
        course: &mut dyn ItemCourse,
    ) -> Result<Vec<Action>, &'static str> {
        self.tick_on_course_with_ids(bank, field, now, step, offset, course, &|_| 0)
    }

    /// Rooms supply stable vehicle IDs for exact ties. Callers without IDs
    /// retain strict distance comparisons against the caster.
    #[allow(clippy::too_many_arguments)]
    pub fn tick_on_course_with_ids(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        now: u32,
        step: u64,
        offset: usize,
        course: &mut dyn ItemCourse,
        vehicle_id: &dyn Fn(usize) -> u64,
    ) -> Result<Vec<Action>, &'static str> {
        let pickup_usable_at = match bank.mode {
            ItemMode::Ordinary => item_usable_at(now),
            ItemMode::CrossoverIndi | ItemMode::DeathMatchTeam => 0,
        };
        self.tick_items(
            bank,
            field,
            now,
            step,
            offset,
            course,
            pickup_usable_at,
            vehicle_id,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn tick_items(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        now: u32,
        step: u64,
        offset: usize,
        course: &mut dyn ItemCourse,
        pickup_usable_at: u32,
        vehicle_id: &dyn Fn(usize) -> u64,
    ) -> Result<Vec<Action>, &'static str> {
        if step < self.step {
            return Err("Item clock moved backwards");
        }
        // A driver may have escaped early, or the millisecond deadline may
        // fall inside this step. Release before processing input or new hits.
        for cast in &self.casts {
            if !cast.hit || cast.end > now {
                continue;
            }
            let car = &mut self.cars[cast.target];
            if cast.is_anchored_hit() {
                car.hit_until = 0;
            }
            // Detach before any new impacts, even if the next talisman was
            // launched earlier and is processed first in the cast queue.
            if car.talisman.is_some_and(|t| t.cast == cast.id) {
                car.talisman = None;
            }
            if !car.slot_locks.empty() {
                car.slot_locks.finish_cast(cast, bank, now);
            }
        }
        // Several desktop revisions can fall in one 16 ms interval. Continue its
        // sequence, reserving the grid's existing gate and contact prefix.
        self.offset = if self.step == step {
            offset.max(self.offset + self.events.len())
        } else {
            offset
        };
        self.now = now;
        self.step = step;
        self.events.clear();
        self.history.events.retain(|cue| {
            cue.recent(now) && (cue.phase != "cloudScreen" || field[cue.target].active)
        });
        let launch = self
            .story_ai
            .as_mut()
            .and_then(|ai| ai.decide(now, field, &mut self.rng));
        let mut actions = Vec::new();
        self.shields.retain(|s| s.until > step);
        let mut contacted = [false; 8];
        let mut new_front = [false; 8];
        for (i, c) in self.cars.iter_mut().enumerate() {
            c.slot_locks.expire_deferred(now);
            self.capacity[i] = field[i].parameters.capacity.min(3) as u8;
            self.allies[i] = field.iter().enumerate().fold(0, |mask, (j, p)| {
                let allied = i == j || (p.team.is_some() && p.team == field[i].team);
                mask | (u8::from(allied) << j)
            });
            // Escape releases the slot immediately but still displays the blink.
            if !c.slot_locks.active() && c.hit_until <= step {
                c.lock_face = None;
            }
            if c.contact_until.is_some_and(|end| now >= end) {
                c.contact_until = None;
            }
            if c.hit_until <= step || !field[i].active {
                c.hit_until = 0;
            }
            if c.shield_until <= step {
                c.shield_until = 0;
            }
            if c.siren_shield_until.is_some_and(|until| until <= step) {
                c.siren_shield_until = None;
            }
        }
        for (j, b) in bank.cubes.iter().enumerate() {
            if self.ready[j] > step {
                continue;
            }
            let winner = field
                .iter()
                .enumerate()
                .filter(|(i, p)| !contacted[*i] && p.active)
                .map(|(i, p)| (i, diff(p.pos, *b)))
                .filter(|(_, d)| *d <= bank.radius.powi(2))
                .min_by(|(i, a), (k, b)| a.total_cmp(b).then(field[*i].slot.cmp(&field[*k].slot)));
            if let Some((i, _)) = winner {
                // Contact consumes the box even when the winner cannot store
                // a prize. Only actual grants draw randomness and emit Pickup.
                let car = &field[i];
                let capacity = car.parameters.capacity;
                let prize = if let Some(index) = self.cars[i].next_slot(capacity) {
                    let (name, chance) = match self.story_prizes.get(j) {
                        Some(prize) => (prize.name(), roll(&mut self.rng, 100)),
                        None => bank.draws.choose(&mut self.rng, field, car),
                    };
                    let selected = bank
                        .bonuses
                        .get(&bank.karts[i])
                        .map_or_else(|| name.to_owned(), |b| b.convert(name, chance));
                    let item = Item::parse(&selected).ok_or("Unknown drawn item")?;
                    self.cars[i].insert(item, capacity, pickup_usable_at);
                    new_front[i] = index == 0;
                    self.emit(car, car, item, Outcome::Pickup(j as u32), None);
                    Some(item)
                } else {
                    None
                };
                contacted[i] = true;
                self.ready[j] = step + steps(bank.cube_ms);
                self.signal_at(prize, "eaten", i, i, now, None);
            }
        }
        // Resolve magnet gifts after every driver has handled their input. A
        // recipient may spend an old item and free a slot in this same update.
        let mut magnet_rewards = Vec::new();
        let mut first_team_devil = None;
        for (i, car) in field.iter().enumerate() {
            let direct = launch.filter(|l| l.actor == i);
            let previous = std::mem::take(&mut self.cars[i].aim);
            let held = self.cars[i].held_item.take();
            let Some(item) = direct.map(|l| l.item).or(held).or(self.cars[i].slot) else {
                continue;
            };
            if direct.is_none()
                && (!car.active || car.cancel || self.cars[i].blocks_use(step, item))
            {
                continue;
            }
            // Even a zero-delay pickup into an empty queue needs a fresh press.
            let pickup_blocks = match bank.mode {
                ItemMode::Ordinary => new_front[i],
                _ => contacted[i],
            };
            if direct.is_none()
                && held.is_none()
                && (!car.pressed || pickup_blocks || !self.cars[i].front_ready(now))
            {
                continue;
            }
            if direct.is_none() && item.aimed() && car.held {
                let aim = aim_at(car, field, self);
                if held.is_none() {
                    self.cars[i].pop();
                    self.signal(item, "aiming", i, i);
                }
                if let Aim::Locked(j) | Aim::Tracking(j, _) = aim {
                    if !matches!(previous,Aim::Locked(k) | Aim::Tracking(k,_) if j==k) {
                        self.signal(item, "inrange", i, i);
                    }
                }
                self.cars[i].held_item = Some(item);
                self.cars[i].aim = aim;
                continue;
            }
            let Some(j) = direct
                .map(|l| l.target)
                .or_else(|| target(item, i, field, self))
            else {
                // Automatic rockets and the area UFO spend the slot even when target selection
                // fails. There is no projectile or firing bonus on this path.
                if matches!(item, Item::GuideRocket | Item::RandomRocket | Item::AreaUfo) {
                    self.cars[i].pop();
                    self.emit(car, car, item, Outcome::Miss, None);
                    continue;
                }
                if item.aimed()
                    && !self
                        .history
                        .events
                        .iter()
                        .any(|c| c.phase == "misfire" && c.owner == i)
                {
                    self.signal(item, "misfire", i, i);
                }
                if item.aimed() {
                    if held.is_none() {
                        self.cars[i].pop();
                    }
                    let bonus = bank.bonuses.get(&bank.karts[i]);
                    self.reward(i, car, bonus.and_then(|b| b.firing.get(item.name())));
                    self.emit(car, car, item, Outcome::Miss, None);
                } else if self.cars[i].count() > 1 {
                    self.cars[i].pop();
                    // The rotated item was already usable. Keep its cleared deadline.
                    self.cars[i].insert(item, car.parameters.capacity, 0);
                }
                continue;
            };
            let destination = item
                .destination(i, field)?
                .map(|(owner, ahead)| course.ahead(owner, ahead))
                .transpose()?;
            // The story stage creates the effect directly, bypassing the slot,
            // aim cues, kart firing bonuses and extra-shot roll.
            let double = if direct.is_some() {
                false
            } else {
                if item.aimed() {
                    self.signal(item, "ontarget", i, i);
                }
                if held.is_none() {
                    self.cars[i].pop();
                }
                let bonus = bank.bonuses.get(&bank.karts[i]);
                let double = rocket::double_launch(item, bonus, &mut self.rng);
                self.doubles += u32::from(double);
                let gift = bonus.and_then(|b| b.firing.get(item.name()));
                if item.magnet() {
                    if let Some(entry) = gift {
                        magnet_rewards.push((car.slot, i, entry));
                    }
                } else {
                    self.reward(i, car, gift);
                }
                double
            };
            if item.booster() {
                let id = self.emit(car, car, item, Outcome::Cast, None);
                self.signal_at(item, "use", i, i, now, Some(id));
                actions.push(Action::Boost(
                    i,
                    if item == Item::AnimalBooster {
                        car.parameters.animal_ms
                    } else {
                        car.parameters.boost_ms
                    },
                ));
                continue;
            }
            let d = bank
                .defs
                .get(item.name())
                .ok_or("Missing active item definition")?;
            if item == Item::SuperShield || item.siren() {
                actions.push(Action::Boost(i, d.use_ms + d.life("siren")));
            }
            if matches!(item, Item::Devil | Item::NewDevil) {
                if car.team.is_some() {
                    first_team_devil.get_or_insert(self.casts.len());
                }
                self.launch_devil(field, i, item, d);
                continue;
            }
            // Each valid trap has an independent lifetime. A failed road
            // projection removes only that site, not the entire spread.
            let sites = if item.placed_mine()
                || matches!(item, Item::WaterMine | Item::Banana | Item::BigBanana)
            {
                course.traps(i, car, item)?
            } else {
                None
            };
            let targets: Vec<_> = match item {
                Item::SlotLock => field
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| car.opponent(p))
                    .map(|(k, _)| k)
                    .collect(),
                _ if item.allies() => field
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.active && !car.opponent(p))
                    .map(|(k, _)| k)
                    .collect(),
                Item::Thunderbolt => {
                    // Rank includes invisible racers. A team Angel can suppress
                    // the recipient effect later, without changing this list.
                    let rank = |a: usize, b: usize| {
                        field[a]
                            .distance
                            .partial_cmp(&field[b].distance)
                            .map(|order| order.then_with(|| vehicle_id(a).cmp(&vehicle_id(b))))
                            .unwrap_or(std::cmp::Ordering::Equal)
                    };
                    let mut ahead: Vec<_> = (0..field.len())
                        .filter(|&k| car.opponent(&field[k]) && rank(k, i).is_gt())
                        .collect();
                    ahead.sort_by(|&a, &b| rank(b, a));
                    ahead
                }
                _ => vec![j; sites.as_ref().map_or(1 + usize::from(double), Vec::len)],
            };
            for (shot, k) in targets.into_iter().enumerate() {
                let site = sites.as_ref().map(|sites| sites[shot]);
                let dest = if let Some(site) = site {
                    Some(site.point)
                } else if item.ground() && !item.barrier() {
                    Some(rear(car))
                } else {
                    destination
                };
                let id = self.emit(car, &field[k], item, Outcome::Cast, None);
                let start = now + if double && shot == 1 { 150 } else { 0 };
                let impact = start + d.use_ms;
                if item.defense() || item == Item::SirenShield || item == Item::SuperMagnet {
                    // Angel and gold shield spawn the recipient's Affect
                    // immediately, in parallel with the caster's Use.
                    let owner = if item.persistent() { k } else { i };
                    let life = if item.persistent() {
                        d.affect_ms
                    } else {
                        d.use_ms + d.affect_ms.max(d.life("siren"))
                    };
                    let until = step + steps(life);
                    self.shields.push(Protection {
                        item,
                        owner,
                        cast: id,
                        until,
                    });
                    if item == Item::SirenShield {
                        self.cars[i].siren_shield_until =
                            self.cars[i].siren_shield_until.max(Some(until));
                    } else if !item.persistent() {
                        self.cars[i].shield_until = self.cars[i].shield_until.max(until);
                    }
                }
                let flight = item
                    .flight()
                    .map(|kind| {
                        ItemFlightState::new(kind, start.into(), d.use_ms.into(), car.anchor, dest)
                    })
                    .transpose()?;
                let from = dest
                    .filter(|_| item.bomb() || item.ground())
                    .map_or(car.pos, |[x, y, z]| [x, z, -y]);
                let mut cast = Cast {
                    id,
                    owner: i,
                    target: k,
                    from,
                    cloud: item.cloud().then(|| Box::new(Cloud::new(car))),
                    banana_pose: site.and_then(|s| s.fixed).map(Box::new),
                    // Only room sites can be triggered by their owner. Count
                    // the large banana's grace from the authored Set boundary.
                    owner_trigger_at: site
                        .map(|_| impact + if item == Item::BigBanana { 1000 } else { 0 }),
                    mine_up: match site {
                        Some(s) if item.placed_mine() || s.fixed.is_some() => Some(s.normal),
                        None if item.placed_mine() => {
                            Some(std::array::from_fn(|a| car.anchor[8 + a]))
                        }
                        _ => None,
                    },
                    mine_launch: site
                        .and_then(|s| s.launch)
                        .map(|launch| Box::new(MineMotion::new(launch, &car.anchor, id))),
                    start,
                    impact,
                    end: impact + d.affect_ms,
                    item,
                    phase: "hit",
                    hit: false,
                    flight,
                    warned: false,
                    headband_pending: false,
                    // An area effect has one launch shared by all targets.
                    launched: shot != 0 && !double,
                    contacts: 0,
                    siren_guarded: 0,
                    impact_anchor: None,
                };
                if item.persistent() || item == Item::Thunderbolt {
                    // The caster's Use runs alongside each recipient's effect.
                    // Keep a single launch even when an ally precedes the caster.
                    cast.launched = true;
                    cast.impact = start;
                    if shot == 0 {
                        self.casts.push(Cast {
                            target: i,
                            phase: "use",
                            launched: false,
                            hit: true,
                            end: impact,
                            ..cast.clone()
                        });
                    }
                }
                self.casts.push(cast);
                if item.magnet() {
                    if let Some(entry) = bank
                        .bonuses
                        .get(&bank.karts[k])
                        .and_then(|b| b.fired.get(item.name()))
                    {
                        magnet_rewards.push((car.slot, k, entry));
                    }
                }
            }
        }
        // Resolve simultaneous launches by stable seat, firing gift before
        // recipient gift. Still before impacts, with no retry for a full slot.
        magnet_rewards.sort_by_key(|&(seat, _, _)| seat);
        for (_, who, entry) in magnet_rewards {
            self.reward(who, &field[who], Some(entry));
        }
        let mut queue = std::mem::take(&mut self.casts);
        if let Some(first) = first_team_devil {
            self.select_devil_recipients(field, &mut queue, first);
        }
        let sources = course.contact_sources();
        // Check the entire batch before advancing any projectile. The order of
        // the launchers in the grid must not change which UFO gets dispelled.
        let mut dispel = [false; 8];
        for cast in &queue {
            if cast.item == Item::Emp && !cast.hit && cast.impact <= now {
                dispel[cast.target] = true;
            }
        }
        for mut cast in queue.drain(..) {
            let clear = dispel[cast.target];
            self.advance_cast(
                bank,
                field,
                &mut cast,
                &mut actions,
                sources.as_ref(),
                clear,
            );
            if !cast.hit || cast.end > now {
                self.casts.push(cast);
            }
        }
        for c in &mut self.casts {
            // Impact indices refer to this frame's append order. Expire the
            // graphic in place even if the shield followed its attacker.
            if matches!(c.item, Item::Shield | Item::SuperShield)
                && !self.shields.iter().any(|s| s.cast == c.id)
            {
                c.impact = now;
                c.end = now;
                c.hit = true;
            }
        }
        if let Some(def) = bank.defs.get("areaUfo") {
            self.area_ufo_contacts(def, field, &mut actions);
        }
        Ok(actions)
    }
}

impl ItemState {
    fn advance_cast(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        c: &mut Cast,
        actions: &mut Vec<Action>,
        sources: Option<&[u8; 8]>,
        dispel: bool,
    ) {
        let now = self.now;
        let item = c.item;
        let d = &bank.defs[item.name()];
        let (i, j) = (c.owner, c.target);
        if now < c.start {
            return;
        }
        if matches!(item, Item::Devil | Item::NewDevil) {
            if c.phase == "pre" && now >= c.end {
                self.resolve_devil(bank, field, c, actions);
            }
            return;
        }
        if !c.launched {
            self.signal_at(item, "use", i, j, c.start, Some(c.id));
            c.launched = true;
        }
        // The ordinary EMP selects ordinary UFOs in flight or in a drag
        // phase. An area field and its contacts are independent effects.
        if dispel && item == Item::Ufo && (!c.hit || matches!(c.phase, "hit" | "bonus")) {
            c.hit = true;
            c.end = now;
            return;
        }
        if !c.hit {
            if should_warn(c, now) {
                c.warned = true;
                self.signal(item, "warn", i, j);
            }
            if let Some(f) = &mut c.flight {
                f.update_with_launch(
                    now.into(),
                    &field[i].anchor,
                    Some(&field[j].anchor),
                    item == Item::WaterFly,
                );
            }
            if item.magnet() && now < c.impact {
                if !field[i].active || !field[j].active {
                    c.hit = true;
                    c.end = now;
                    return;
                }
                actions.push(Action::Pull(
                    i,
                    openkart_simulation::app_runtime::magnet_force(field[i].pos, field[j].pos),
                ));
            }
            // Both sirens can strike during launch. On the transition
            // tick the shield variant uses its armed phase below.
            if item == Item::Siren || (item == Item::SirenShield && now < c.impact) {
                self.contact(bank, field, c, actions, sources);
            }
            if now < c.impact {
                if let Some(mine) = &mut c.mine_launch {
                    mine.advance(now - c.start, c.impact - c.start);
                }
                return;
            }
            self.last_resolved = Some(self.last_resolved.map_or(c.id, |v| v.max(c.id)));
            c.hit = true;
            c.flight = None;
            if item == Item::Emp || item == Item::Scanning || item == Item::TigerGhost {
                let until = self.step + steps(d.affect_ms);
                match item {
                    Item::Scanning => self.cars[j].scan_until = until,
                    Item::TigerGhost => self.cars[j].invisible_until = until,
                    Item::Emp => self.cars[j].emp_until = until,
                    _ => unreachable!(),
                }
                self.hit(bank, field, c, actions, "hit");
                return;
            }
            if item.defense() {
                self.phase(c, "hit", d.affect_ms);
                return;
            }
            if matches!(item, Item::Magnet | Item::Siren) {
                c.end = now;
                return;
            }
            if item == Item::SirenShield {
                self.phase(c, "siren", d.life("siren"));
            } else if item == Item::Thunderbolt {
                // All uses for this step have now registered their protection.
                if field[i].team.is_some()
                    && self
                        .shields
                        .iter()
                        .any(|s| s.owner == j && s.item == Item::Angel)
                {
                    c.end = now;
                    return;
                }
                self.phase_at(c, "warn", c.start, d.life("warn"));
            } else if item == Item::Snowman {
                // Shrink is a direct effect. Keep target eligibility, but do
                // not consume protection or roll defenses on this contact.
                if field[j].active && self.cars[j].hit_until <= self.step {
                    self.apply_hit(bank, field, c, actions, "hit");
                } else {
                    self.emit(&field[i], &field[j], item, Outcome::Miss, Some(c.id));
                    c.end = now;
                }
            } else if item.balloon_rocket() {
                if !self.blocked(field, c, bank) {
                    self.rocket_impact(bank, field, c, actions);
                }
                return;
            } else if item.fly() {
                if self.blocked(field, c, bank) {
                    return;
                }
                let timer = bank
                    .bonuses
                    .get(&bank.karts[j])
                    .and_then(|b| b.fly_timer(item))
                    .filter(|(_, chance)| roll(&mut self.rng, 100) < *chance);
                if let Some((bomb, _)) = timer {
                    // Replace the incoming fly with a fresh self-cast. No
                    // slot use, launch bonus or immediate fly hit.
                    let timer = &bank.defs[bomb.name()];
                    c.id = self.emit(&field[j], &field[j], bomb, Outcome::Cast, None);
                    c.owner = j;
                    c.item = bomb;
                    c.from = field[j].pos;
                    c.start = now;
                    c.impact = now + timer.use_ms;
                    c.end = c.impact + timer.affect_ms;
                    c.hit = false;
                    c.warned = false;
                    self.signal_at(bomb, "use", j, j, now, Some(c.id));
                    return;
                }
                if item != Item::WaterbombFly {
                    self.hit(bank, field, c, actions, "hit");
                    return;
                }
                self.phase(c, "countdown", d.life("countdown"));
            } else if item.bomb() || item.ground() || item.timer() || item == Item::SuperMagnet {
                if item.timer() {
                    c.from = field[i].pos;
                }
                self.phase(c, "set", d.life("set"));
            } else {
                self.resolve_hit(bank, field, c, actions, "hit");
                return;
            }
        }
        if item == Item::Talisman && c.phase == "hit" {
            self.advance_talisman(c, d, actions);
        }
        if c.phase == "warn" && now >= c.end {
            self.phase_at(c, "pre", c.end, d.life("pre"));
        }
        if c.phase == "pre" && now >= c.end {
            self.resolve_hit(bank, field, c, actions, "hit");
            return;
        }
        // Special protection can interrupt an armed rocket or an active
        // secondary slowdown. The deployed area remains independent.
        if item.lockdown()
            && matches!(c.phase, "countdown" | "sub")
            && self.cars[j].special_shield_until > self.step
            && (now < c.end || c.phase == "countdown")
        {
            let secondary = c.phase == "sub";
            self.lockdown_special(field, c, d, secondary);
            if secondary {
                actions.push(Action::Impact(self.casts.len()));
            }
            return;
        }
        if c.phase == "countdown" && now >= c.end {
            c.from = field[j].pos;
            self.phase(c, "set", d.life("set"));
        }
        if c.phase == "set" && item == Item::SuperMagnet && now >= c.end {
            self.resolve_hit(bank, field, c, actions, "hit");
            return;
        }
        if c.phase == "set" && item.barrier() && now >= c.end {
            self.phase(c, "active", d.life("active"));
        }
        if c.phase == "set"
            && item == Item::WaterMine
            && now < c.end
            && field.iter().enumerate().any(|(k, p)| {
                (k != i || c.owner_trigger_at.is_some_and(|at| now >= at))
                    && p.active
                    && diff(p.pos, c.from) <= d.radius * d.radius
            })
        {
            self.phase(c, "explode", d.life("explode"));
        }
        if c.phase == "set" && now < c.end && item.cloud_profile().is_some() {
            if let Some(cloud) = &mut c.cloud {
                for (slot, car) in field.iter().enumerate() {
                    if cloud.crosses(slot, car, c.from)
                        && !self.history.events.iter().any(|cue| {
                            cue.item == Some(item)
                                && cue.target == slot
                                && cue.phase == "cloudScreen"
                        })
                    {
                        self.signal_at(item, "cloudScreen", i, slot, now, Some(c.id));
                        self.history.events.last_mut().unwrap().cloud_ms =
                            item.screen_override(bank.mode, bank.gear[slot]);
                    }
                }
            }
        }
        let armed = match c.phase {
            "set" => {
                !item.cloud()
                    && !item.barrier()
                    && !matches!(item, Item::SuperMagnet | Item::WaterMine)
            }
            "active" | "explode" | "siren" => true,
            _ => false,
        };
        if armed && now < c.end {
            self.contact(bank, field, c, actions, sources);
        }
        if now >= c.end {
            if c.headband_pending {
                c.headband_pending = false;
                self.phase(c, "headband", d.life("headband"));
                return;
            }
            let after = match c.phase {
                "escape" if item == Item::Talisman => None,
                "hit" | "small" | "escape" | "bonus" if d.life("post") > 0 => Some("post"),
                "hit" | "set" | "active" | "explode" if d.life("disappear") > 0 => {
                    Some("disappear")
                }
                _ => None,
            };
            if let Some(phase) = after {
                // Lock expiry is measured from the actual end of the hit, including
                // steering escapes. Do not add a tick of rounding at the transition.
                if item.locks_slots() && phase == "post" {
                    self.phase_at(c, phase, c.end, c.lock_post_ms(d));
                } else {
                    self.phase(c, phase, d.life(phase));
                }
                c.impact_anchor = None;
            }
        }
    }
    fn phase(&mut self, c: &mut Cast, phase: &'static str, life: u32) {
        self.phase_at(c, phase, self.now, life);
    }
    fn phase_at(&mut self, c: &mut Cast, phase: &'static str, at: u32, life: u32) {
        c.phase = phase;
        c.impact = at;
        c.end = at + life;
        if life > 0 {
            // Two bombs can reach Set on the same tick at different locations.
            let item = c.item;
            let cast = (phase == "set" && item.bomb()).then_some(c.id);
            self.signal_at(item, phase, c.owner, c.target, at, cast);
            if cast.is_some() {
                self.history.events.last_mut().unwrap().anchor = Some(c.from);
            }
        }
    }
    fn contact(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        c: &mut Cast,
        actions: &mut Vec<Action>,
        sources: Option<&[u8; 8]>,
    ) {
        let item = c.item;
        let d = &bank.defs[item.name()];
        let owner = &field[c.owner];
        let pairs = sources.filter(|_| item.siren());
        let center = if item.siren() { owner.pos } else { c.from };
        let radius = if item.siren() {
            2.5
        } else if matches!(c.phase, "active" | "explode") {
            d.blast
        } else {
            d.radius
        };
        let protect_owner =
            item.ground() && c.phase == "set" && c.owner_trigger_at.is_none_or(|at| self.now < at);
        for (k, p) in field.iter().enumerate() {
            let guarded = pairs.is_some()
                && (self.cars[k].special_shield_until > self.step
                    || self.cars[k].shield_until > self.step
                    || self
                        .shields
                        .iter()
                        .any(|s| s.owner == k && s.item.persistent()));
            if !guarded {
                c.siren_guarded &= !(1 << k);
            }
            if !p.active
                || (p.parameters.contact_drag(item)
                    && self.cars[k].contact_until.is_some())
                || (protect_owner && k == c.owner)
                || (c.contacts | c.siren_guarded) & (1 << k) != 0
                || (item.siren() && !owner.opponent(p))
                || match pairs {
                    Some(rows) => rows[k] & (1 << c.owner) == 0 || self.cars[k].hit_until > self.step,
                    None => diff(p.pos, center) > radius * radius,
                }
                // AE5996 comiss / jbe rejects equality and unordered results.
                || c.mine_up.is_some_and(|up| {
                    let dot = (0..3).map(|a| up[a] as f32 * p.anchor[8 + a] as f32).sum::<f32>();
                    !(dot > 0.5)
                })
            {
                continue;
            }
            if guarded {
                c.siren_guarded |= 1 << k;
            } else {
                c.contacts |= 1 << k;
            }
            let mut hit = c.clone();
            hit.hit = true;
            hit.target = k;
            let secondary = item.lockdown() && k != c.target;
            if secondary && k == c.owner {
                // The launcher gets shield feedback once per pulse, before
                // any defense rolls, shield consumption or impact rewards.
                self.emit(owner, p, item, Outcome::Blocked, Some(c.id));
                self.phase(&mut hit, "empIgnore", d.life("empIgnore"));
            } else if self.resolve_hit(
                bank,
                field,
                &mut hit,
                actions,
                if secondary { "sub" } else { "hit" },
            ) {
                // Spin suppresses pair responses until recovery. A kart
                // resistance retains its independent per-cast latch.
                if pairs.is_some() {
                    c.contacts &= !(1 << k);
                }
            }
            if hit.end > self.now {
                self.casts.push(hit);
            }
            if item.ground() && c.phase == "set" {
                c.end = self.now;
                break;
            }
        }
    }
    // A successful siren contact can repeat after recovery. A resisted
    // contact stays latched to this cast.
    fn resolve_hit(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        c: &mut Cast,
        actions: &mut Vec<Action>,
        phase: &'static str,
    ) -> bool {
        if self.blocked(field, c, bank) {
            return false;
        }
        self.hit(bank, field, c, actions, phase);
        true
    }

    fn lockdown_special(
        &mut self,
        field: &[Racer],
        c: &mut Cast,
        d: &Definition,
        emp: bool,
    ) {
        let phase = if emp { "empSpecial" } else { "rocketSpecial" };
        self.emit(
            &field[c.owner],
            &field[c.target],
            c.item,
            Outcome::Blocked,
            Some(c.id),
        );
        self.phase(c, phase, d.life(phase));
    }

    fn pet_guard(
        &mut self,
        field: &[Racer],
        c: &mut Cast,
        bank: &ItemRules,
        guard: Item,
    ) {
        self.emit(
            &field[c.owner],
            &field[c.target],
            c.item,
            Outcome::Blocked,
            Some(c.id),
        );
        let life = bank.defs.get(guard.name()).map_or(0, |d| d.life("guard"));
        self.phase(c, "guard", life.max(500));
    }

    fn blocked(&mut self, field: &[Racer], c: &mut Cast, bank: &ItemRules) -> bool {
        let item = c.item;
        let target = &field[c.target];
        if item.lockdown() && target.active && self.cars[c.target].special_shield_until > self.step
        {
            self.lockdown_special(field, c, &bank.defs[item.name()], c.phase == "set");
            return true;
        }
        let inv = self.cars[c.target];
        let kart = bank.karts[c.target];
        let bonus = bank.bonuses.get(&kart);
        let shield_until = if item.siren() {
            inv.shield_until
        } else {
            inv.shield_expiry()
        };
        // UFO and delayed super magnet bypass the ordinary protection list.
        // Other contacts visit the receiver's protections in registration order.
        let first = self
            .shields
            .iter()
            .find(|s| s.owner == c.target && !(item.siren() && s.item == Item::SirenShield));
        let persistent = first.is_some_and(|s| s.item.persistent());
        let ufo = matches!(item, Item::Ufo | Item::AreaUfo);
        let shield = shield_blocks(shield_until, self.step)
            && !ufo
            && item != Item::SuperMagnet
            && !persistent;
        let immune = if ufo || item == Item::SuperMagnet {
            inv.special_shield_until > self.step || (item == Item::Ufo && inv.emp_until > self.step)
        } else {
            persistent
                || ((item.siren() || item.placed_mine()) && inv.special_shield_until > self.step)
        };
        let protected = shield || immune;
        let gear = bank.gear[c.target];
        let defense = match item {
            // The area stays live. The recipient gets a separate shield contact.
            Item::WaterBomb => Some((gear.pet_water_bomb, Item::Shield)),
            Item::SnowBomb => Some((gear.pet_snow_bomb, Item::Shield)),
            Item::WaterFly => Some((gear.pet_water_fly, item)),
            _ => None,
        };
        let kart_resists =
            |rng: &mut u32| bonus.is_some_and(|b| b.resists(item.name(), roll(rng, 100)));
        // Prison bombs bypass ordinary water bomb resistance, but still
        // check water angel on a hit. Protected water attacks skip draws.
        let resist = if matches!(
            item,
            Item::Rocket | Item::CokeRocket | Item::CokeRocketWorldCup
        ) {
            let pet = gear.pet_rocket.filter(|_| target.active);
            match rocket::block(bonus, pet, protected, &mut self.rng) {
                Some(rocket::Block::Kart) => true,
                Some(rocket::Block::Pet) => {
                    self.pet_guard(field, c, bank, item);
                    return true;
                }
                None => false,
            }
        } else if item.skips_defense_rolls()
            || matches!(item, Item::PrisonBomb | Item::AreaUfo)
            || (protected && item.allows_water_angel())
        {
            false
        } else if let Some((chance, guard)) = defense {
            if target.active && chance.is_some_and(|p| roll(&mut self.rng, 100) < p) {
                if !protected {
                    self.pet_guard(field, c, bank, guard);
                    return true;
                }
                false
            } else {
                kart_resists(&mut self.rng) && !protected
            }
        } else if item.siren() {
            // Existing protection bypasses the kart roll and isn't consumed.
            !protected && bank.mode != ItemMode::DeathMatchTeam && kart != 0 && {
                let chance = roll(&mut self.rng, 100);
                bonus.is_some_and(|b| b.applies("siren", chance))
            }
        } else if item == Item::ForceZone {
            // The kart first qualifies for a character bonus. Without a
            // bonus, ordinary resistance is a separate kart roll.
            let award = bonus.is_some_and(|b| b.applies("eatForceZone", roll(&mut self.rng, 100)))
                && roll(&mut self.rng, 100) < gear.lucci_force_zone;
            let eats = award || kart_resists(&mut self.rng);
            // Protection replaces the eating effect but preserves the character reward.
            self.awards += u32::from(award);
            if eats && !protected {
                self.emit(&field[c.owner], target, item, Outcome::Blocked, Some(c.id));
                let phase = if award { "eatBonus" } else { "eat" };
                self.phase(c, phase, bank.defs[item.name()].life(phase));
                return true;
            }
            false
        } else if item.placed_mine() {
            if shield && !immune {
                self.consume_shield(c.target);
            }
            if let Some(phase) =
                bonus.and_then(|b| b.eat_mine(item, bank.gear[c.target], &mut self.rng))
            {
                self.emit(&field[c.owner], target, item, Outcome::Blocked, Some(c.id));
                // Protection retires the mine without showing the eating
                // effect. The character reward still counts on this contact.
                self.awards += u32::from(phase == "eatBonus");
                if protected {
                    c.end = self.now;
                } else {
                    self.phase(c, phase, bank.defs[item.name()].life(phase));
                }
                return true;
            }
            false
        } else {
            kart_resists(&mut self.rng)
        };
        let outcome = if !target.active {
            Outcome::Miss
        } else if immune || shield || resist {
            Outcome::Blocked
        } else if inv.hit_until > self.step || (item == Item::Talisman && inv.talisman.is_some()) {
            // 72C549 checks the attached talisman independently of hit motion.
            Outcome::Miss
        } else {
            return false;
        };
        self.emit(&field[c.owner], target, item, outcome, Some(c.id));
        if outcome == Outcome::Blocked {
            // A banana checks protection before kart resistance. Both can
            // succeed, but only an unprotected eater gets the eating effect.
            if item == Item::Banana && resist {
                self.reward(
                    c.target,
                    target,
                    bonus.and_then(|b| b.fired.get(item.name())),
                );
                if !protected {
                    self.phase(c, "eat", bank.defs[item.name()].life("eat"));
                    return true;
                }
            }
            if shield
                && !immune
                && (!resist || item == Item::Banana)
                && !item.siren()
                && !item.placed_mine()
            {
                self.consume_shield(c.target);
            }
            let d = &bank.defs[item.name()];
            let phase = if item.lockdown() && c.phase == "set" {
                if shield {
                    "empShield"
                } else {
                    "empIgnore"
                }
            } else if d.life("special") > 0 && (immune || resist || d.life("guard") == 0) {
                "special"
            } else {
                "guard"
            };
            let life = d.life(phase);
            self.phase(
                c,
                phase,
                if item == Item::AreaUfo {
                    life
                } else {
                    life.max(500)
                },
            );
        } else {
            c.end = self.now;
        }
        true
    }
    // Only the incoming projectile can pop a balloon. EMP contacts never
    // reroll equipment, and a reduced hit never arms the countdown.
    fn rocket_impact(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        c: &mut Cast,
        actions: &mut Vec<Action>,
    ) {
        let j = c.target;
        let item = c.item;
        let lockdown = item.lockdown();
        let balloon = field[j]
            .balloon
            .filter(|(p, _)| *p > 0 && self.cars[j].balloon_ready <= self.step);
        if balloon.is_some() || !lockdown {
            let (_, gear) = impact_rolls(&mut self.rng);
            if let Some((prob, effect)) = balloon {
                let reduced = gear < prob;
                if reduced || effect == 1 {
                    self.cars[j].pop_until = self.step + steps(bank.balloon_lives[0]);
                    self.cars[j].balloon_ready = self.step + steps(bank.balloon_lives.iter().sum());
                    actions.push(Action::Balloon(j, reduced));
                }
                if reduced {
                    self.apply_hit(bank, field, c, actions, "small");
                    return;
                }
            }
        }
        if lockdown {
            self.phase(c, "countdown", bank.defs[item.name()].life("countdown"));
        } else {
            self.apply_hit(bank, field, c, actions, "hit");
        }
    }
    fn hit(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        c: &mut Cast,
        actions: &mut Vec<Action>,
        mut phase: &'static str,
    ) {
        let item = c.item;
        // Siren contact has already resolved protection and kart
        // resistance. A spin needs no additional accessory rolls.
        if item.skips_defense_rolls() || item.siren() {
            return self.apply_hit(bank, field, c, actions, phase);
        }
        let j = c.target;
        let b = bank.bonuses.get(&bank.karts[j]);
        if item == Item::AreaUfo {
            // Only the primary target rolls for the character bonus.
            if roll(&mut self.rng, 100) < bank.gear[j].lucci_ufo {
                phase = "bonus";
                self.awards += 1;
            }
            return self.apply_hit(bank, field, c, actions, phase);
        }
        let (bonus_roll, gear) = impact_rolls(&mut self.rng);
        if item == Item::Ufo {
            let accessory = &bank.gear[j];
            // Headgear shortens both ordinary and bonus UFO drag. It does
            // not prevent the initial hit or replace the character reward.
            c.headband_pending = gear < accessory.headband;
            if bonus_roll < accessory.lucci_ufo {
                phase = "bonus";
                self.awards += 1;
            }
        }
        if item.allows_water_angel() && b.is_some_and(|b| b.applies("waterAngel", gear)) {
            phase = "escape";
        }
        self.apply_hit(bank, field, c, actions, phase);
    }
    fn apply_hit(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        c: &mut Cast,
        actions: &mut Vec<Action>,
        phase: &'static str,
    ) {
        let item = c.item;
        let d = &bank.defs[item.name()];
        let j = c.target;
        let target = &field[j];
        let b = bank.bonuses.get(&bank.karts[j]);
        let life = match phase {
            // The first update strictly past 1700 ms enters HeadBandAffect.
            "hit" | "bonus" if c.headband_pending => 1701,
            "small" => d.small_ms.unwrap_or(d.affect_ms),
            "escape" => d.affect_ms.min(600),
            "sub" | "bonus" => d.life(phase),
            _ => d.affect_ms,
        };
        self.phase(c, phase, life);
        if item.locks_slots() {
            let car = &mut self.cars[j];
            let (art, extra) = match item {
                // 72BDE5 registers Affect + Waiting. Postaffect schedules the
                // normal release, but is not part of the registered deadline.
                Item::Talisman => {
                    car.talisman = Some(Talisman::new(c.id, self.rng));
                    (LockArt::Talisman, d.life("waiting"))
                }
                Item::PumpkinBomb => (LockArt::Pumpkin, d.life("post")),
                _ => (LockArt::Freeze, d.life("post")),
            };
            car.lock_face = Some((art, self.now));
            car.slot_locks
                .enter(item, self.now, life.saturating_add(extra));
        }
        if target.parameters.contact_drag(item) {
            self.cars[j].contact_until = Some(c.end);
        } else if matches!(phase_impact(item, phase), Impact::Stun | Impact::Spin) {
            self.cars[j].hit_until = self.step + steps(life);
            c.impact_anchor = Some(target.anchor);
        }
        // Both magnets already resolve the recipient's reward on launch.
        // The delayed impact must not roll again, even if a slot opened.
        if !item.magnet() {
            self.reward(j, target, b.and_then(|v| v.fired.get(item.recipient_key())));
        }
        self.emit(&field[c.owner], target, item, Outcome::Hit, Some(c.id));
        actions.push(Action::Impact(self.casts.len()));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PhaseHistory {
    pub events: Vec<PhaseEvent>,
    serial: u64,
}

#[test]
fn mine_columns_only_roll_until_the_first_success() {
    let mut bonus = Bonus::default();
    let gear = Accessories::default();
    let mut rng = 42;
    assert_eq!(bonus.eat_mine(Item::Mine, gear, &mut rng), None);
    assert_eq!(rng, 42);
    bonus.chance.insert("mine".into(), 70);
    for threshold in [69, 70] {
        let mut seed = (0..10_000)
            .find(|&seed| roll(&mut { seed }, 100) == threshold)
            .unwrap();
        let mut expected = seed;
        roll(&mut expected, 100);
        assert_eq!(
            bonus.eat_mine(Item::Mine, gear, &mut seed),
            (threshold < 70).then_some("eat")
        );
        assert_eq!(seed, expected);
    }
    bonus.chance.insert("mineWithKindOfEgg".into(), 100);
    bonus.chance.insert("mineWithEggMine".into(), 0);
    let mut expected = rng;
    roll(&mut expected, 100);
    assert_eq!(bonus.eat_mine(Item::EggMine, gear, &mut rng), Some("eat"));
    assert_eq!(rng, expected);
}
