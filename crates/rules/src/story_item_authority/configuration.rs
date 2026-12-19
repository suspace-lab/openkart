//! Authored item configuration, atomic edits, and command decoding.
use super::*;

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct StoryRules {
    pub(super) definitions: BTreeMap<String, ItemDefinition>,
    pub(super) skills: BTreeMap<u8, ItemDefinition>,
    pub(super) weights: BTreeMap<String, CubeProfile>,
    pub(super) capabilities: equipment_rules::Capabilities,
    pub(super) coins: equipment_rules::Coins,
    pub(super) cloud_transforms: equipment_rules::CloudTransforms,
    pub(super) transforms: equipment_rules::Transforms,
    pub(super) animal_boosters: equipment_rules::AnimalBoosters,
    pub(super) firing_gains: equipment_rules::FiringGains,
    pub(super) fired_gains: equipment_rules::Gains,
    pub(super) gear: equipment_rules::GearRules,
    pub(super) gear_definitions: GearDefinitions,
    pub(super) enchant: enchant_rules::EnchantRules,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AiTeamSpecial {
    pub(super) equipped_kit: Option<Skill>,
    pub(super) opponents: Vec<String>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct StoryParticipant {
    pub(super) id: String,
    pub(super) team: Option<u32>,
    pub(super) actor: u32,
    pub(super) target_handle: u32,
    pub(super) target_index: u32,
    pub(super) equipment: Equipment,
}

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct LicenseItems {
    id: String,
    record_id: String,
    #[serde(rename = "type")]
    pub(super) kind: u32,
    pub(super) parameters: LicenseLoadout,
}

#[derive(Clone, Default)]
pub(super) struct LicenseLoadout {
    pub(super) cube_items: String,
    pub(super) non_limit_item: bool,
    pub(super) change_item: Option<String>,
    slots: [Option<String>; 2],
}

impl LicenseLoadout {
    pub(super) fn read(wire: &Value) -> Self {
        Self {
            cube_items: wire["cubeItem"].as_str().unwrap_or("").into(),
            non_limit_item: wire["nonLimitItem"].as_str() == Some("true"),
            change_item: wire["changeItem"].as_str().map(str::to_owned),
            slots: ["itemslot0", "itemslot1"].map(|key| wire[key].as_str().map(str::to_owned)),
        }
    }

    pub(super) fn initial_items(&self) -> impl Iterator<Item = &str> {
        self.slots
            .iter()
            .filter_map(Option::as_deref)
            .filter(|name| !name.is_empty())
    }
}

impl<'de> Deserialize<'de> for LicenseLoadout {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = Value::deserialize(deserializer)?;
        if !wire.is_object() {
            return Err(serde::de::Error::custom("Invalid license item parameters"));
        }
        Ok(Self::read(&wire))
    }
}

#[derive(Clone, Deserialize)]
pub(super) struct MapItemBinding {
    pub(super) scene: u32,
    pub(super) node: u32,
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct StoryConfig {
    pub(super) rules: StoryRules,
    pub(super) ai_team_special: Option<AiTeamSpecial>,
    pub(super) players: Vec<StoryParticipant>,
    pub(super) cubes: Vec<[f64; 3]>,
    pub(super) cube_ordinals: Vec<Option<u32>>,
    pub(super) license_exam: Option<LicenseItems>,
    pub(super) map_sources: Vec<Option<MapItemBinding>>,
    pub(super) phase: u32,
    pub(super) session: u32,
    pub(super) race: u32,
    pub(super) rule_handle: u32,
    pub(super) scenario_handle: u32,
    pub(super) total_laps: f64,
    pub(super) effects_only: bool,
    pub(super) team_mode: bool,
    pub(super) ice_theme: bool,
    pub(super) cloud_theme: String,
    pub(super) cloud_level: i32,
    pub(super) cube_radius: f64,
}
impl StoryConfig {
    /// P872 story/license item races are item games; story AI and license exams
    /// are the `aiGame` contexts. No boss mode exists here yet, so `BossGame`
    /// gated effects stay inert until one is implemented.
    pub(super) fn enchant_context(&self) -> enchant_rules::EnchantContext {
        enchant_rules::EnchantContext {
            item_game: true,
            ai_game: self.license_exam.is_some() || self.ai_team_special.is_some(),
            boss: false,
        }
    }
    pub(super) fn apply_edits(&mut self, edits: Vec<StoryConfigEdit>) {
        for edit in edits {
            edit.apply(self);
        }
    }
    pub(super) fn exam_id(&self) -> &str {
        self.license_exam
            .as_ref()
            .map_or("", |exam| exam.id.as_str())
    }
    pub(super) fn school_team_course(&self) -> Option<&str> {
        let exam = self.license_exam.as_ref()?;
        matches!(
            (exam.id.as_str(), exam.record_id.as_str()),
            ("34", "school-15") | ("42", "school-26")
        )
        .then_some(exam.record_id.as_str())
    }
    pub(super) fn school_shield_lesson(&self) -> bool {
        self.license_exam
            .as_ref()
            .is_some_and(|exam| exam.id == "12" && exam.record_id == "school-9")
    }
    pub(super) fn school_devil_lesson(&self) -> bool {
        self.license_exam.as_ref().is_some_and(|exam| {
            exam.id == "21" && matches!(exam.record_id.as_str(), "school-14" | "school-25")
        })
    }
    pub(super) fn school_water_lesson(&self) -> bool {
        self.license_exam
            .as_ref()
            .is_some_and(|exam| exam.id == "23" && exam.record_id == "school-13")
    }
    pub(super) fn school_change_item(&self) -> Option<&str> {
        let exam = self.license_exam.as_ref()?;
        (exam.id == "16" && exam.record_id == "school-19")
            .then_some(exam.parameters.change_item.as_deref())
            .flatten()
    }
}

pub(super) enum StoryConfigEdit {
    Rules(Box<StoryRules>),
    AiTeamSpecial(Option<AiTeamSpecial>),
    Players(Vec<StoryParticipant>),
    Cubes(Vec<[f64; 3]>),
    CubeOrdinals(Vec<Option<u32>>),
    LicenseExam(Option<LicenseItems>),
    MapSources(Vec<Option<MapItemBinding>>),
    Phase(u32),
    Session(u32),
    Race(u32),
    RuleHandle(u32),
    ScenarioHandle(u32),
    TotalLaps(f64),
    EffectsOnly(bool),
    TeamMode(bool),
    IceTheme(bool),
    CloudTheme(String),
    CloudLevel(i32),
    CubeRadius(f64),
}

impl StoryConfigEdit {
    pub(super) fn decode<'a>(
        changes: impl Iterator<Item = (&'a str, &'a Value)>,
    ) -> serde_json::Result<Vec<Self>> {
        changes
            .filter_map(|(field, value)| Self::read(field, value).transpose())
            .collect()
    }

    pub(super) fn read(field: &str, value: &Value) -> serde_json::Result<Option<Self>> {
        macro_rules! edit {
            ($variant:ident) => {
                Self::$variant(Deserialize::deserialize(value)?)
            };
        }
        Ok(Some(match field {
            "rules" => edit!(Rules),
            "aiTeamSpecial" => edit!(AiTeamSpecial),
            "players" => edit!(Players),
            "cubes" => edit!(Cubes),
            "cubeOrdinals" => edit!(CubeOrdinals),
            "licenseExam" => edit!(LicenseExam),
            "mapSources" => edit!(MapSources),
            "phase" => edit!(Phase),
            "session" => edit!(Session),
            "race" => edit!(Race),
            "ruleHandle" => edit!(RuleHandle),
            "scenarioHandle" => edit!(ScenarioHandle),
            "totalLaps" => edit!(TotalLaps),
            "effectsOnly" => edit!(EffectsOnly),
            "teamMode" => edit!(TeamMode),
            "iceTheme" => edit!(IceTheme),
            "cloudTheme" => edit!(CloudTheme),
            "cloudLevel" => edit!(CloudLevel),
            "cubeRadius" => edit!(CubeRadius),
            _ => return Ok(None),
        }))
    }

    fn apply(self, config: &mut StoryConfig) {
        match self {
            Self::Rules(value) => config.rules = *value,
            Self::AiTeamSpecial(value) => config.ai_team_special = value,
            Self::Players(value) => config.players = value,
            Self::Cubes(value) => config.cubes = value,
            Self::CubeOrdinals(value) => config.cube_ordinals = value,
            Self::LicenseExam(value) => config.license_exam = value,
            Self::MapSources(value) => config.map_sources = value,
            Self::Phase(value) => config.phase = value,
            Self::Session(value) => config.session = value,
            Self::Race(value) => config.race = value,
            Self::RuleHandle(value) => config.rule_handle = value,
            Self::ScenarioHandle(value) => config.scenario_handle = value,
            Self::TotalLaps(value) => config.total_laps = value,
            Self::EffectsOnly(value) => config.effects_only = value,
            Self::TeamMode(value) => config.team_mode = value,
            Self::IceTheme(value) => config.ice_theme = value,
            Self::CloudTheme(value) => config.cloud_theme = value,
            Self::CloudLevel(value) => config.cloud_level = value,
            Self::CubeRadius(value) => config.cube_radius = value,
        }
    }
}

pub(super) struct InitialSlots {
    pub(super) items: [i32; MAX_STORY_SLOTS],
}

impl InitialSlots {
    pub(super) fn read(wire: &Value, capacity: usize) -> Result<Self, &'static str> {
        const INVALID: &str = "Invalid initial item inventory";
        let initial = wire
            .as_array()
            .filter(|rows| rows.len() <= capacity)
            .ok_or(INVALID)?;
        let mut items = [-1; MAX_STORY_SLOTS];
        for (slot, value) in items.iter_mut().zip(initial) {
            *slot = value
                .as_u64()
                .and_then(|item| u8::try_from(item).ok())
                .ok_or(INVALID)?
                .into();
        }
        Ok(Self { items })
    }
}

pub(super) enum StoryCommand<'a> {
    FindItem(&'a str),
    CubeOrdinal(Option<usize>),
    LicenseConfig(LicenseLoadout),
    LicenseAcceptsSurface(&'a str),
    LicenseSurface {
        tag: &'a str,
        phase: f64,
        position: Option<[f64; 3]>,
    },
    LicenseSteering,
    LicenseReset,
    Flags,
    LicenseEvent {
        local_cast: Option<i32>,
        hit_targets: Vec<&'a str>,
    },
    Pick {
        raw: f64,
        total: f64,
    },
    NpcTarget {
        item: i32,
        actor: &'a str,
        target: &'a str,
    },
    Support {
        item: i32,
        owner: &'a str,
    },
    EmpActive {
        use_requested: bool,
    },
    Event(&'a Value),
    State {
        item: &'a str,
        name: &'a str,
    },
    Order,
    Configure {
        edits: Vec<StoryConfigEdit>,
        ai: Option<ScheduledAi>,
    },
    Bind(Vec<StoryConfigEdit>),
    ResetSlots(InitialSlots),
    LicenseRoadsReset,
    Snapshot,
    ItemReceipt(&'a str),
    Abort,
    Stop,
    Drop,
    Begin {
        kind: &'a str,
        args: &'a Value,
    },
    Next(Option<&'a Value>),
}

impl<'a> StoryCommand<'a> {
    pub(super) fn from_wire(
        op: &str,
        wire: &'a Value,
        admitted: bool,
        capacity: usize,
    ) -> Result<Self, String> {
        let string = |key| wire[key].as_str().unwrap_or("");
        let number = |key| wire[key].as_f64().unwrap_or(0.);
        Ok(match op {
            "find-item" => Self::FindItem(string("name")),
            "cube-ordinal" => Self::CubeOrdinal(
                wire["cube"]
                    .as_u64()
                    .and_then(|cube| usize::try_from(cube).ok()),
            ),
            "license-config" => {
                Self::LicenseConfig(LicenseLoadout::read(&wire["exam"]["parameters"]))
            }
            "license-accepts-surface" => Self::LicenseAcceptsSurface(string("surface")),
            "license-surface-accepts" => Self::LicenseAcceptsSurface(string("tag")),
            "license-surface" => Self::LicenseSurface {
                tag: string("tag"),
                phase: number("phase"),
                position: finite3(&wire["position"]),
            },
            "license-steering" => Self::LicenseSteering,
            "license-reset" => Self::LicenseReset,
            "flags" => Self::Flags,
            "license-event" => {
                let event = &wire["event"];
                let action = event["action"].as_str();
                Self::LicenseEvent {
                    local_cast: (action == Some("cast")
                        && event["playerId"].as_str() == Some("local"))
                    .then(|| event["item"].as_f64().unwrap_or(0.) as i32),
                    hit_targets: event["targets"]
                        .as_array()
                        .filter(|_| action == Some("hit"))
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect(),
                }
            }
            "pick" => Self::Pick {
                raw: number("raw"),
                total: number("total"),
            },
            "npc-target" => Self::NpcTarget {
                item: number("item") as i32,
                actor: string("actorId"),
                target: string("targetId"),
            },
            "support" => Self::Support {
                item: number("item") as i32,
                owner: string("owner"),
            },
            "emp-active" => Self::EmpActive {
                use_requested: wire["request"]["action"].as_str() == Some("use"),
            },
            "event" => Self::Event(wire),
            "state" => Self::State {
                item: string("item"),
                name: string("name"),
            },
            "order" => Self::Order,
            "configure" => {
                let settings = wire["settings"]
                    .as_object()
                    .ok_or_else(|| err("Invalid story item settings"))?;
                let changes = [
                    "cloudLevel",
                    "cloudTheme",
                    "cubeRadius",
                    "iceTheme",
                    "teamMode",
                ]
                .into_iter()
                .filter_map(|key| settings.get(key).map(|value| (key, value)));
                Self::Configure {
                    edits: StoryConfigEdit::decode(changes).map_err(err)?,
                    ai: settings.get("ai").map(ScheduledAi::read),
                }
            }
            "bind" if admitted => return Err(err("Story item authority already admitted")),
            "bind" => {
                let config = wire["config"]
                    .as_object()
                    .ok_or_else(|| err("Invalid story item binding"))?;
                Self::Bind(
                    StoryConfigEdit::decode(
                        config.iter().map(|(key, value)| (key.as_str(), value)),
                    )
                    .map_err(err)?,
                )
            }
            "reset-slots" => {
                Self::ResetSlots(InitialSlots::read(&wire["initial"], capacity).map_err(err)?)
            }
            "license-roads-reset" => Self::LicenseRoadsReset,
            "snapshot" => Self::Snapshot,
            "item-receipt" => Self::ItemReceipt(string("transactionId")),
            "abort" => Self::Abort,
            "stop" => Self::Stop,
            "drop" => Self::Drop,
            "begin" => Self::Begin {
                kind: string("kind"),
                args: &wire["args"],
            },
            "next" => Self::Next(wire.get("value")),
            _ => return Err(err("Unknown story item authority command")),
        })
    }
}

#[cfg(test)]
pub(super) fn synthetic_item_rules() -> StoryRules {
    serde_json::from_str(include_str!("../../tests/fixtures/synthetic-item-rules.json"))
        .expect("valid synthetic item rules")
}
