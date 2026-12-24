//! Pure authority decisions. Entropy is supplied one native continuation at a
//! time; retrying a decision replays only its recorded draws, never callbacks.
use super::classification::classes;
pub(super) use super::classification::{mode, ProtectionMode};
use super::enchant_rules::{self, EnchantContext};
use super::equipment_rules::{CoinKind, Gains, TransformRule};
use super::*;
use std::collections::BTreeMap;
pub(super) fn devil(i: i32) -> bool {
    classes().devil.contains(&i)
}
pub(super) fn rocket(i: i32) -> bool {
    classes().rocket.contains(&i)
}
pub(super) fn aimed(i: i32) -> bool {
    classes().aimed.contains(&i)
}
pub(super) fn gear_rocket(i: i32) -> bool {
    classes().gear_rocket.contains(&i)
}
pub(super) fn route_bomb(i: i32) -> bool {
    classes().route_bomb.contains(&i)
}
pub(super) fn timer_bomb(i: i32) -> bool {
    classes().timer_bomb.contains(&i)
}
pub(super) fn rolling(i: i32) -> bool {
    classes().rolling_bomb.contains(&i)
}
pub(super) fn water(i: i32) -> bool {
    route_bomb(i) || timer_bomb(i) || rolling(i)
}
pub(super) fn infected(i: i32) -> bool {
    classes().infected_bomb.contains(&i)
}
pub(super) fn stroke(i: i32) -> bool {
    classes().stroke_extra.contains(&i) || water(i)
}
pub(super) fn spatial(i: i32) -> bool {
    water(i) || classes().spatial_extra.contains(&i)
}
#[derive(Clone, Copy)]
pub(super) struct HeldAim {
    pub item: i32,
    pub event: f64,
}
#[derive(Clone)]
#[cfg_attr(test, derive(Debug, Deserialize, PartialEq))]
pub(super) struct Protection {
    player: String,
    item: i32,
    #[cfg_attr(test, serde(rename = "instance"))]
    event: f64,
    until: f64,
}
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Defense {
    pub item: i32,
    pub event_id: f64,
}
#[derive(Clone, Copy)]
struct LockWindow {
    at: f64,
    until: f64,
}
#[derive(Clone, Copy)]
pub(super) struct Hit {
    pub item: i32,
    pub event: f64,
    pub at: f64,
    pub life: f64,
    pub map: Option<usize>,
}
#[derive(Clone)]
pub(super) struct Siren {
    player: String,
    event: f64,
    until: f64,
}
#[derive(Clone, Copy)]
struct SirenFlag {
    at: f64,
    active: bool,
}
#[derive(Clone)]
pub(super) struct AreaUfo {
    pub owner: String,
    pub target: String,
    pub event: f64,
    pub until: f64,
}
#[derive(Clone)]
pub(super) struct AreaContact {
    pub owner: String,
    pub event: f64,
    pub at: f64,
    pub until: f64,
}
#[derive(Clone, Deserialize, Serialize)]
pub(super) struct MapContact {
    pub item: i32,
    pub position: [f64; 3],
    pub radius: f64,
}

#[derive(Clone, Default)]
pub(super) struct State {
    pub road_tags: Vec<String>,
    pub license_traps_initialized: bool,
    pub ready: Vec<f64>,
    pub kit_count: Option<u8>,
    pub held: Option<HeldAim>,
    protections: Vec<Protection>,
    pub balloon: BTreeMap<String, f64>,
    pub oil: BTreeMap<String, f64>,
    pub siren_until: BTreeMap<String, f64>,
    post: BTreeMap<u64, LockWindow>,
    pub hits: BTreeMap<String, Hit>,
    pub map: Vec<MapContact>,
    pub map_ready: BTreeMap<usize, f64>,
    pub sirens: Vec<Siren>,
    siren_flags: BTreeMap<String, SirenFlag>,
    pub areas: Vec<AreaUfo>,
    pub children: BTreeMap<String, AreaContact>,
}
impl State {
    pub(super) fn with_slots(slots: usize) -> Self {
        Self {
            ready: vec![0.; slots],
            ..Default::default()
        }
    }

    #[cfg(test)]
    pub fn protection_count(&self) -> usize {
        self.protections.len()
    }

    #[cfg(test)]
    pub(super) fn protection_items(&self) -> Vec<i32> {
        self.protections.iter().map(|ward| ward.item).collect()
    }

    #[cfg(test)]
    pub(super) fn protection_entries(&self) -> &[Protection] {
        &self.protections
    }

    // Snapshot and telemetry describe the remaining protection, not the
    // last cast. Keep the first active registration order for each player.
    pub(super) fn protection_deadlines(&self, now: f64) -> [Vec<(&str, f64)>; 2] {
        let mut rows: [Vec<(&str, f64)>; 2] = Default::default();
        for ward in self.protections.iter().filter(|p| now < p.until) {
            let group = match ward.item {
                10 | 18 => &mut rows[0],
                11 => &mut rows[1],
                _ => continue,
            };
            if let Some((_, until)) = group.iter_mut().find(|(id, _)| *id == ward.player) {
                *until = until.max(ward.until);
            } else {
                group.push((&ward.player, ward.until));
            }
        }
        rows
    }

    pub fn protect(&mut self, id: String, item: i32, event: f64, now: f64, life: f64) {
        self.protections.retain(|p| now < p.until);
        if !self
            .protections
            .iter()
            .any(|p| p.player == id && p.event == event)
        {
            self.protections.push(Protection {
                player: id,
                item,
                event,
                until: now + life,
            });
        }
    }
    pub fn defend(&mut self, id: &str, now: f64, mode: ProtectionMode) -> Option<Defense> {
        self.protections.retain(|p| now < p.until);
        if mode == ProtectionMode::None {
            return None;
        }
        let i = self
            .protections
            .iter()
            .position(|p| p.player == id && (mode == ProtectionMode::All || p.item == 40))?;
        let p = &self.protections[i];
        let defense = Defense {
            item: p.item,
            event_id: p.event,
        };
        if [10, 18].contains(&p.item) {
            self.protections.remove(i);
        }
        Some(defense)
    }
    pub fn blocked(&mut self, now: f64) -> bool {
        self.post.retain(|_, v| now < v.until);
        self.post.values().any(|v| now >= v.at)
    }
    pub fn lock(&mut self, event: f64, now: f64, life: f64) {
        self.post.insert(
            event as u64,
            LockWindow {
                at: now,
                until: now + life - 2000.,
            },
        );
    }
    pub(super) fn clear_ufo_area(&mut self, targets: &[String]) {
        self.areas.retain(|area| !targets.contains(&area.target));
        self.children.retain(|id, _| !targets.contains(id));
    }

    pub fn siren_update(&mut self, now: f64) {
        for p in &self.sirens {
            if now >= p.until
                && self
                    .siren_flags
                    .get(&p.player)
                    .is_none_or(|flag| p.until >= flag.at)
            {
                self.siren_flags.insert(
                    p.player.clone(),
                    SirenFlag {
                        at: p.until,
                        active: false,
                    },
                );
            }
        }
        self.sirens.retain(|p| now < p.until);
    }
    pub fn siren_enter(&mut self, id: String, event: f64, now: f64, life: f64) {
        self.siren_update(now);
        if self.sirens.iter().any(|p| p.event == event) {
            return;
        }
        self.sirens.push(Siren {
            player: id.clone(),
            event,
            until: now + life,
        });
        if self.siren_flags.get(&id).is_none_or(|v| now >= v.at) {
            self.siren_flags.insert(
                id,
                SirenFlag {
                    at: now,
                    active: true,
                },
            );
        }
        self.siren_update(now);
    }
    pub fn siren_owner(&mut self, event: f64, now: f64) -> Option<String> {
        self.siren_update(now);
        let p = self.sirens.iter().find(|p| p.event == event)?;
        self.siren_flags
            .get(&p.player)
            .is_some_and(|flag| flag.active)
            .then(|| p.player.clone())
    }
}
pub(super) fn clear_ufo_targets(item: i32, receivers: &mut Vec<String>, targets: &[String]) {
    if [3, 26].contains(&item) {
        receivers.retain(|id| !targets.contains(id));
    }
}

pub(super) struct Entropy<'a> {
    pub values: &'a [u32],
    pub cursor: usize,
}
impl Entropy<'_> {
    pub fn pick(&mut self, total: u32) -> Result<u32, u32> {
        let v = self.values.get(self.cursor).copied().ok_or(total)?;
        self.cursor += 1;
        Ok(v)
    }
    pub fn succeeds(&mut self, v: Option<f64>) -> Result<bool, u32> {
        Ok(if let Some(v) = v.filter(|v| *v > 0.) {
            (self.pick(100)? as f64) < v
        } else {
            false
        })
    }
}
type Choice<T> = Result<T, u32>;
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum ResponsePhase {
    Shield,
    SpecialShield,
    Affect,
    EscapeAffect,
    Eat,
    Escape,
}

impl ResponsePhase {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Shield => "Shield",
            Self::SpecialShield => "SpecialShield",
            Self::Affect => "Affect",
            Self::EscapeAffect => "EscapeAffect",
            Self::Eat => "Eat",
            Self::Escape => "Escape",
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum EquipmentSource {
    Kart,
    Pet,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(super) struct EquipmentResponse {
    pub(super) phase: ResponsePhase,
    source: EquipmentSource,
}

impl EquipmentResponse {
    fn kart(phase: ResponsePhase) -> Self {
        Self {
            phase,
            source: EquipmentSource::Kart,
        }
    }

    fn pet(phase: ResponsePhase) -> Self {
        Self {
            phase,
            source: EquipmentSource::Pet,
        }
    }
}

#[derive(Default)]
pub(super) struct Mitigation {
    pub(super) response: Option<EquipmentResponse>,
    pub(super) coins: f64,
}

pub(super) fn defense(
    item: i32,
    rules: &StoryRules,
    e: &Equipment,
    ice: bool,
    context: EnchantContext,
    d: &mut Entropy,
) -> Choice<Option<EquipmentResponse>> {
    if !rules.capabilities.enabled || !e.present {
        return Ok(None);
    }
    let pet = rules.capabilities.pet(e.pet);
    let kart = rules.capabilities.kart(e.kart);
    if rocket(item) {
        // The archived service contract has no independent rocket column.
        if d.succeeds(kart.two_rocket)? {
            return Ok(Some(EquipmentResponse::kart(ResponsePhase::Shield)));
        }
        if gear_rocket(item) && d.succeeds(pet.rocket)? {
            return Ok(Some(EquipmentResponse::pet(ResponsePhase::SpecialShield)));
        }
    }
    if item == 4 && d.succeeds(pet.waterfly)? || water(item) && d.succeeds(pet.water_bomb)? {
        return Ok(Some(EquipmentResponse::pet(ResponsePhase::SpecialShield)));
    }
    if item == 37 && d.succeeds(pet.water_bomb)? {
        return Ok(Some(EquipmentResponse::pet(ResponsePhase::Shield)));
    }
    if classes().water_angel.contains(&item) && d.succeeds(kart.water_angel)? {
        return Ok(Some(EquipmentResponse::kart(if item == 29 {
            ResponsePhase::Affect
        } else {
            ResponsePhase::EscapeAffect
        })));
    }
    let chance = match item {
        8 => Some(kart.banana.unwrap_or(-1.).max(if ice {
            kart.ice_banana.unwrap_or(-1.)
        } else {
            -1.
        })),
        17 => kart.mine,
        25 => kart.force_zone,
        _ if devil(item) => kart.devil,
        _ => None,
    };
    if d.succeeds(chance)? {
        return Ok(Some(EquipmentResponse::kart(
            if [8, 17, 25].contains(&item) {
                ResponsePhase::Eat
            } else {
                ResponsePhase::Escape
            },
        )));
    }
    // Vehicle enchant shield/water escape runs after the authored kart caps, so
    // P872 behavior without tunes is unchanged.
    Ok(
        enchant_rules::defense(&rules.enchant, e, item, context, d)?.map(|outcome| {
            EquipmentResponse::kart(match outcome {
                enchant_rules::DefenseOutcome::WaterEscape if item == 29 => ResponsePhase::Affect,
                enchant_rules::DefenseOutcome::WaterEscape => ResponsePhase::EscapeAffect,
                enchant_rules::DefenseOutcome::Block if [8, 17, 25].contains(&item) => {
                    ResponsePhase::Eat
                }
                enchant_rules::DefenseOutcome::Block => ResponsePhase::Escape,
            })
        }),
    )
}
pub(super) fn coins(rules: &StoryRules, e: &Equipment, item: i32, d: &mut Entropy) -> Choice<f64> {
    let kind = CoinKind::from_item(item);
    let chances = rules.coins.chance(e.character, kind);
    let ordinary = chances.ordinary;
    let card = if e.bonus_card { chances.bonus_card } else { 0. };
    if ordinary <= 0. && card <= 0. {
        return Ok(0.);
    }
    let roll = d.pick(100)? as f64;
    Ok(if roll < ordinary || roll < card {
        rules.coins.amount(kind)
    } else {
        0.
    })
}

pub(super) fn mitigation(
    item: i32,
    rules: &StoryRules,
    e: &Equipment,
    map: bool,
    ice: bool,
    context: EnchantContext,
    d: &mut Entropy,
) -> Choice<Mitigation> {
    let chance = match item {
        17 => rules.capabilities.kart(e.kart).eat_mine,
        25 if !map => rules.capabilities.kart(e.kart).eat_force_zone,
        _ => None,
    };
    if d.succeeds(chance)? {
        let amount = coins(rules, e, item, d)?;
        if amount > 0. {
            return Ok(Mitigation {
                response: Some(EquipmentResponse::kart(ResponsePhase::Eat)),
                coins: amount,
            });
        }
    }
    Ok(Mitigation {
        response: defense(item, rules, e, ice, context, d)?,
        coins: 0.,
    })
}
pub(super) fn gift(table: &Gains, kart: i32, item: i32, d: &mut Entropy) -> Choice<Option<i32>> {
    let Some(rule) = table.for_kart(item, kart) else {
        return Ok(None);
    };
    let probability = rule.probability.unwrap_or(0.);
    Ok(
        if probability != 0. && (d.pick(100)? as f64) < probability {
            Some(rule.item)
        } else {
            None
        },
    )
}

// A received gift falls back to the tune only if the kart gave nothing.
// Firing rewards can grant both, so they must not use this fallback.
pub(super) fn fired_gift(
    config: &StoryConfig,
    equipment: &Equipment,
    item: i32,
    d: &mut Entropy,
) -> Choice<Option<i32>> {
    if let Some(gain) = gift(&config.rules.fired_gains, equipment.kart, item, d)? {
        return Ok(Some(gain));
    }
    enchant_rules::gain(
        &config.rules.enchant,
        equipment,
        enchant_rules::GainHook::Fired,
        item,
        config.enchant_context(),
        d,
    )
}

pub(super) fn acquisition(
    rules: &StoryRules,
    kart: i32,
    theme: &str,
    level: i32,
    source: i32,
    d: &mut Entropy,
) -> Choice<i32> {
    let mut choose = |rule: Option<TransformRule>| -> Choice<Option<i32>> {
        let Some(rule) = rule else { return Ok(None) };
        Ok(d.succeeds(rule.probability)?.then_some(rule.item))
    };
    let mut item = source;
    if item == 0 {
        let table = &rules.cloud_transforms;
        let themed = table
            .themes
            .get(theme)
            .and_then(|levels| levels.get(&level))
            .copied();
        item = if let Some(item) = choose(themed)? {
            item
        } else {
            choose(table.karts.get(&kart).copied())?.unwrap_or(0)
        };
    }
    if let Some(transformed) = choose(rules.transforms.for_course(item, theme, level))? {
        item = transformed;
    }
    if item == 6 && d.succeeds(rules.animal_boosters.chance(kart))? {
        item = 31;
    }
    if let Some(rule) = rules.transforms.for_kart(item, kart) {
        if d.succeeds(rule.probability)? {
            item = rule.item;
        }
    }
    Ok(item)
}

pub(super) fn cube_coins(
    rules: &StoryRules,
    kart: i32,
    e: &Equipment,
    context: EnchantContext,
    d: &mut Entropy,
) -> Choice<f64> {
    let caps = rules.capabilities.kart(kart);
    let mut amount = if d.succeeds(caps.lucci_cube)? {
        rules.coins.cube_amount
    } else {
        0.
    };
    amount += enchant_rules::coins(&rules.enchant, e, context, d)?;
    Ok(amount)
}
pub(super) fn balloon(
    effect: i32,
    success: bool,
    d: &mut Entropy,
) -> Choice<effect_wire::GearEffect> {
    use effect_wire::GearEffect;
    if !success && effect != 1 {
        return Ok(GearEffect::Balloon {
            success,
            popped: None,
            lucci: None,
        });
    }
    let amount = match effect {
        0 => 5,
        1 => d.pick(6)? as i32,
        2 => d.pick(5)? as i32 + 1,
        3 => 10,
        4 => 88,
        _ => 0,
    };
    Ok(GearEffect::Balloon {
        success,
        popped: Some(true),
        lucci: Some(amount.into()),
    })
}
fn basis_valid(a: &[f64]) -> bool {
    if !a.iter().all(|value| value.is_finite()) {
        return false;
    }
    let dot = |i: usize, j: usize| (0..3).map(|k| a[i * 3 + k] * a[j * 3 + k]).sum::<f64>();
    let orientation = (a[1] * a[5] - a[2] * a[4]) * a[6]
        + (a[2] * a[3] - a[0] * a[5]) * a[7]
        + (a[0] * a[4] - a[1] * a[3]) * a[8];
    orientation > 0.
        && (0..3)
            .all(|i| (dot(i, i) - 1.).abs() < 0.01 && (i + 1..3).all(|j| dot(i, j).abs() < 0.01))
}
fn number_words<const N: usize>(wire: &Value) -> Option<[serde_json::Number; N]> {
    let rows = wire.as_array().filter(|rows| rows.len() == N)?;
    rows.iter()
        .map(|row| row.as_number().cloned())
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}

pub(super) fn placement_basis(wire: &Value) -> Option<[serde_json::Number; 9]> {
    let words = number_words(wire)?;
    let axes = std::array::from_fn::<_, 9, _>(|i| words[i].as_f64().unwrap_or(f64::NAN));
    basis_valid(&axes).then_some(words)
}

pub(super) struct RollingSource {
    pub(super) words: [serde_json::Number; 13],
    pub(super) position: [f64; 3],
    pub(super) speed: f64,
}

impl RollingSource {
    pub(super) fn read(wire: &Value) -> Option<Self> {
        let words = number_words(wire)?;
        let cells = std::array::from_fn::<_, 13, _>(|i| words[i].as_f64().unwrap_or(f64::NAN));
        let position: [f64; 3] = cells[..3].try_into().unwrap();
        let speed = cells[12];
        (position
            .iter()
            .all(|value| value.is_finite() && value.abs() <= 1e7)
            && (0. ..=300.).contains(&speed)
            && basis_valid(&cells[3..12]))
        .then_some(Self {
            words,
            position,
            speed,
        })
    }
}

#[cfg(test)]
#[path = "golden_vectors.rs"]
mod golden_vectors;
