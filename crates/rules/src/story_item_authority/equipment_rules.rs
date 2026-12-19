use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

type ById<T> = BTreeMap<i32, T>;
type ByTheme<T> = BTreeMap<String, T>;

fn by_id<T>(wire: &Value, read: impl Fn(&Value) -> T) -> ById<T> {
    wire.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            let item: i32 = key.parse().ok()?;
            (item.to_string() == *key && !value.is_null()).then(|| (item, read(value)))
        })
        .collect()
}

fn by_theme<T>(wire: &Value, read: impl Fn(&Value) -> T) -> ByTheme<T> {
    wire.as_object()
        .into_iter()
        .flatten()
        .filter(|(_, value)| !value.is_null())
        .map(|(key, value)| (key.clone(), read(value)))
        .collect()
}

trait RuleTable {
    fn read(wire: &Value) -> Self;
}

macro_rules! deserialize_rule_table {
    ($($model:ty),+ $(,)?) => {
        $(impl<'de> Deserialize<'de> for $model {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                Ok(Self::read(&Value::deserialize(deserializer)?))
            }
        })+
    };
}

#[derive(Clone, Copy, Default)]
pub(super) struct Equipment {
    pub(super) kart: i32,
    pub(super) pet: i32,
    pub(super) character: i32,
    pub(super) balloon: i32,
    pub(super) head_band: i32,
    pub(super) bonus_card: bool,
    pub(super) present: bool,
    /// `groupId * 10 + tier` for up to three active ability tunes (101..120).
    pub(super) enchant: [u16; 3],
    pub(super) enchant_count: u8,
}

impl Equipment {
    pub(super) fn set_bonus_card(&mut self, enabled: bool) {
        self.present = true;
        self.bonus_card = enabled;
    }
}

impl RuleTable for Equipment {
    fn read(wire: &Value) -> Self {
        let code = |key| wire.get(key).and_then(Value::as_f64).unwrap_or(0.) as i32;
        let mut enchant = [0u16; 3];
        let mut enchant_count = 0u8;
        for row in wire["enchantAbilities"].as_array().into_iter().flatten() {
            let group = row["groupId"].as_u64().unwrap_or(0);
            let tier = row["tier"].as_u64().unwrap_or(0);
            if !(101..=120).contains(&group) || !(1..=3).contains(&tier) {
                continue;
            }
            if enchant_count == 3 {
                break;
            }
            enchant[enchant_count as usize] = (group * 10 + tier) as u16;
            enchant_count += 1;
        }
        Self {
            kart: code("kart"),
            pet: code("pet"),
            character: code("character"),
            balloon: code("balloon"),
            head_band: code("headBand"),
            bonus_card: wire["bonusCard"].as_bool().unwrap_or(false),
            present: wire.is_object(),
            enchant,
            enchant_count,
        }
    }
}

deserialize_rule_table!(Equipment);

#[derive(Clone, Copy)]
pub(super) enum GearKind {
    Balloon,
    HeadBand,
}

#[derive(Clone, Copy)]
pub(super) struct GearRule {
    pub(super) probability: f64,
    pub(super) effect: i32,
}

#[derive(Clone, Default)]
pub(super) struct GearRules {
    balloons: ById<GearRule>,
    head_bands: ById<GearRule>,
}

impl GearRules {
    pub(super) fn get(&self, kind: GearKind, equipment: Equipment) -> Option<GearRule> {
        match kind {
            GearKind::Balloon => self.balloons.get(&equipment.balloon),
            GearKind::HeadBand => self.head_bands.get(&equipment.head_band),
        }
        .copied()
    }
}

impl RuleTable for GearRules {
    fn read(wire: &Value) -> Self {
        let read = |rule: &Value| GearRule {
            probability: rule["probability"].as_f64().unwrap_or(0.),
            effect: rule["effect"].as_i64().unwrap_or(5) as i32,
        };
        Self {
            balloons: by_id(&wire["balloon"], read),
            head_bands: by_id(&wire["headBand"], read),
        }
    }
}

deserialize_rule_table!(GearRules);

#[derive(Clone, Copy)]
pub(super) struct TransformRule {
    pub(super) probability: Option<f64>,
    pub(super) item: i32,
    has_fields: bool,
}

impl TransformRule {
    fn read(wire: &Value) -> Self {
        Self {
            probability: wire["probability"].as_f64(),
            item: wire["item"].as_f64().unwrap_or(0.) as i32,
            has_fields: wire.is_object(),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct CloudTransforms {
    pub(super) themes: ByTheme<ById<TransformRule>>,
    pub(super) karts: ById<TransformRule>,
}

impl RuleTable for CloudTransforms {
    fn read(wire: &Value) -> Self {
        Self {
            themes: by_theme(&wire["themes"], |theme| by_id(theme, TransformRule::read)),
            karts: by_id(&wire["karts"], TransformRule::read),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Transforms {
    themes: ById<ByTheme<ById<TransformRule>>>,
    levels: ById<ById<TransformRule>>,
    karts: ById<ById<TransformRule>>,
}

impl RuleTable for Transforms {
    fn read(wire: &Value) -> Self {
        Self {
            themes: by_id(&wire["themes"], |item| {
                by_theme(item, |theme| by_id(theme, TransformRule::read))
            }),
            levels: by_id(&wire["levels"], |item| by_id(item, TransformRule::read)),
            karts: by_id(&wire["karts"], |item| by_id(item, TransformRule::read)),
        }
    }
}

impl Transforms {
    pub(super) fn for_course(&self, item: i32, theme: &str, level: i32) -> Option<TransformRule> {
        self.themes
            .get(&item)
            .and_then(|item| item.get(theme))
            .and_then(|theme| theme.get(&level))
            .or_else(|| self.levels.get(&item).and_then(|item| item.get(&level)))
            .copied()
    }

    pub(super) fn for_kart(&self, item: i32, kart: i32) -> Option<TransformRule> {
        self.karts.get(&item)?.get(&kart).copied()
    }
}

#[derive(Clone, Default)]
pub(super) struct AnimalBoosters(ById<TransformRule>);

impl RuleTable for AnimalBoosters {
    fn read(wire: &Value) -> Self {
        Self(by_id(wire, TransformRule::read))
    }
}

impl AnimalBoosters {
    pub(super) fn chance(&self, kart: i32) -> Option<f64> {
        self.0.get(&kart)?.probability
    }
}

#[derive(Clone, Default)]
pub(super) struct FiringGains(Gains);

impl RuleTable for FiringGains {
    fn read(wire: &Value) -> Self {
        Self(Gains::read(&wire["1"]))
    }
}

impl FiringGains {
    pub(super) fn gifts(&self) -> &Gains {
        &self.0
    }
}

#[derive(Clone, Default)]
pub(super) struct Gains(ById<ById<TransformRule>>);

impl RuleTable for Gains {
    fn read(wire: &Value) -> Self {
        Self(by_id(wire, |item| by_id(item, TransformRule::read)))
    }
}

impl Gains {
    pub(super) fn for_kart(&self, item: i32, kart: i32) -> Option<TransformRule> {
        self.0
            .get(&item)?
            .get(&kart)
            .copied()
            .filter(|rule| rule.has_fields)
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct KartCapabilities {
    pub(super) two_rocket: Option<f64>,
    pub(super) has_two_rocket: bool,
    pub(super) water_angel: Option<f64>,
    pub(super) banana: Option<f64>,
    pub(super) ice_banana: Option<f64>,
    pub(super) mine: Option<f64>,
    pub(super) force_zone: Option<f64>,
    pub(super) devil: Option<f64>,
    pub(super) eat_mine: Option<f64>,
    pub(super) eat_force_zone: Option<f64>,
    pub(super) lucci_cube: Option<f64>,
}

impl KartCapabilities {
    fn read(wire: &Value) -> Self {
        Self {
            two_rocket: wire["useTwoRocket"].as_f64(),
            has_two_rocket: !wire["useTwoRocket"].is_null(),
            water_angel: wire["waterAngel"].as_f64(),
            banana: wire["banana"].as_f64(),
            ice_banana: wire["iceBanana"].as_f64(),
            mine: wire["mine"].as_f64(),
            force_zone: wire["forceZone"].as_f64(),
            devil: wire["devil"].as_f64(),
            eat_mine: wire["eatMine"].as_f64(),
            eat_force_zone: wire["eatForceZone"].as_f64(),
            lucci_cube: wire["lucciItemCube"].as_f64(),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct PetCapabilities {
    pub(super) rocket: Option<f64>,
    pub(super) waterfly: Option<f64>,
    pub(super) water_bomb: Option<f64>,
}

impl PetCapabilities {
    fn read(wire: &Value) -> Self {
        Self {
            rocket: wire["rocket"].as_f64(),
            waterfly: wire["waterfly"].as_f64(),
            water_bomb: wire["waterBomb"].as_f64(),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Capabilities {
    pub(super) enabled: bool,
    karts: ById<KartCapabilities>,
    pets: ById<PetCapabilities>,
}

impl RuleTable for Capabilities {
    fn read(wire: &Value) -> Self {
        Self {
            enabled: wire.is_object(),
            karts: by_id(&wire["kart"], KartCapabilities::read),
            pets: by_id(&wire["pet"], PetCapabilities::read),
        }
    }
}

impl Capabilities {
    pub(super) fn kart(&self, id: i32) -> KartCapabilities {
        self.karts.get(&id).copied().unwrap_or_default()
    }

    pub(super) fn pet(&self, id: i32) -> PetCapabilities {
        self.pets.get(&id).copied().unwrap_or_default()
    }
}

#[derive(Clone, Copy)]
pub(super) enum CoinKind {
    Mine,
    Ufo,
    ForceZone,
}

impl CoinKind {
    pub(super) fn from_item(item: i32) -> Self {
        match item {
            17 => Self::Mine,
            3 => Self::Ufo,
            _ => Self::ForceZone,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct CoinChance {
    pub(super) ordinary: f64,
    pub(super) bonus_card: f64,
}

#[derive(Clone, Default)]
struct CharacterCoins {
    mine: CoinChance,
    ufo: CoinChance,
    force_zone: CoinChance,
}

impl CharacterCoins {
    fn read(wire: &Value) -> Self {
        let chance = |ordinary: &str, bonus: &str| CoinChance {
            ordinary: wire[ordinary].as_f64().unwrap_or(0.),
            bonus_card: wire[bonus].as_f64().unwrap_or(0.),
        };
        Self {
            mine: chance("lucciMine", "lucciMineBonusCard"),
            ufo: chance("lucciUfo", "lucciUfoBonusCard"),
            force_zone: chance("lucciForceZone", "lucciForceZoneBonusCard"),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Coins {
    character: ById<CharacterCoins>,
    mine_amount: f64,
    ufo_amount: f64,
    force_zone_amount: f64,
    pub(super) cube_amount: f64,
}

impl RuleTable for Coins {
    fn read(wire: &Value) -> Self {
        let amount = |key: &str| wire["amounts"][key].as_f64().unwrap_or(0.);
        Self {
            character: by_id(&wire["character"], CharacterCoins::read),
            mine_amount: amount("mine"),
            ufo_amount: amount("ufo"),
            force_zone_amount: amount("forceZone"),
            cube_amount: amount("cube"),
        }
    }
}

impl Coins {
    pub(super) fn chance(&self, character: i32, kind: CoinKind) -> CoinChance {
        let Some(chances) = self.character.get(&character) else {
            return CoinChance::default();
        };
        match kind {
            CoinKind::Mine => chances.mine,
            CoinKind::Ufo => chances.ufo,
            CoinKind::ForceZone => chances.force_zone,
        }
    }

    pub(super) fn amount(&self, kind: CoinKind) -> f64 {
        match kind {
            CoinKind::Mine => self.mine_amount,
            CoinKind::Ufo => self.ufo_amount,
            CoinKind::ForceZone => self.force_zone_amount,
        }
    }
}

deserialize_rule_table!(
    CloudTransforms,
    Transforms,
    AnimalBoosters,
    FiringGains,
    Gains,
    Capabilities,
    Coins
);

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum CubeRank {
    HighRank,
    MidRank,
    LowRank,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) struct CubeWeight {
    pub(super) id: i32,
    #[serde(rename = "highrank")]
    high_rank: f64,
    #[serde(rename = "midrank")]
    mid_rank: f64,
    #[serde(rename = "lowrank")]
    low_rank: f64,
    fixed: bool,
}

impl CubeWeight {
    pub(super) fn authored(id: i32, fixed: bool) -> Self {
        Self {
            id,
            high_rank: 1.0,
            mid_rank: 1.0,
            low_rank: 1.0,
            fixed,
        }
    }

    fn read(wire: &Value) -> Self {
        let mass = |key: &str| wire[key].as_f64().unwrap_or(0.0);
        Self {
            id: mass("id") as i32,
            high_rank: mass("highrank"),
            mid_rank: mass("midrank"),
            low_rank: mass("lowrank"),
            fixed: wire["fixed"].as_bool().unwrap_or(false),
        }
    }

    fn weight(self, rank: CubeRank) -> f64 {
        match rank {
            CubeRank::HighRank => self.high_rank,
            CubeRank::MidRank => self.mid_rank,
            CubeRank::LowRank => self.low_rank,
        }
    }
}

#[derive(Clone, Default, Serialize)]
#[serde(transparent)]
pub(super) struct CubeProfile(pub(super) Vec<CubeWeight>);

impl<'de> Deserialize<'de> for CubeProfile {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        let wire = Value::deserialize(decoder)?;
        Ok(Self(
            wire.as_array()
                .into_iter()
                .flatten()
                .map(CubeWeight::read)
                .collect(),
        ))
    }
}

impl CubeProfile {
    pub(super) fn total(&self, rank: CubeRank) -> f64 {
        self.0.iter().map(|row| row.weight(rank)).sum()
    }

    pub(super) fn fixed_item(&self) -> Option<i32> {
        self.0.first().filter(|row| row.fixed).map(|row| row.id)
    }

    pub(super) fn choose(&self, rank: CubeRank, roll: u32) -> Option<i32> {
        let mut remaining = f64::from(roll);
        self.0.iter().find_map(|row| {
            remaining -= row.weight(rank);
            (remaining < 0.).then_some(row.id)
        })
    }
}
