use super::{
    abilities_scores::pet_start_acceleration, apply, numeric, progression_parts::add, set,
};
use crate::{parse_decimal_number, rounded, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

// Factory tuning adjustments by upgrade level.
const FACTORY_FIELDS: [(&str, [f64; 3]); 9] = [
    ("dragFactor", [-0.0008, -0.0015, -0.0022]),
    ("forwardAccel", [1.5, 2.5, 3.5]),
    ("cornerDrawFactor", [0.0007, 0.0014, 0.002]),
    ("teamBoosterTime", [100., 180., 250.]),
    ("normalBoosterTime", [70., 120., 190.]),
    ("startBoosterTimeSpeed", [200., 400., 800.]),
    ("transAccelFactor", [0.006, 0.01, 0.018]),
    ("driftMaxGauge", [-70., -140., -200.]),
    ("driftEscapeForce", [80., 140., 210.]),
];

const PET_FIELDS: [(&str, &str); 9] = [
    ("DragFactor", "dragFactor"),
    ("ForwardAccelForce", "forwardAccel"),
    ("DriftEscapeForce", "driftEscapeForce"),
    ("CornerDrawFactor", "cornerDrawFactor"),
    ("NormalBoosterTime", "normalBoosterTime"),
    ("ItemBoosterTime", "itemBoosterTime"),
    ("TeamBoosterTime", "teamBoosterTime"),
    ("StartForwardAccelItem", "startForwardAccelItem"),
    ("StartForwardAccelSpeed", "startForwardAccelSpeed"),
];

/// Speed-race overlays resolved from the selected vehicle and equipment catalogs.
/// The host resolves catalog identity and applies its ownership and mode rules
/// before calling the parameter core.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct RaceEquipment {
    pub factory_abilities: Vec<u16>,
    /// Original TuneAbilityList from the selected desktop resource pack.
    #[serde(skip)]
    pub factory_ability_table: Option<Value>,
    pub classic_progression: Option<ClassicProgression>,
    pub xun_progression: Option<XunProgression>,
    pub x_v1_parts: Option<Xv1Parts>,
    pub xun_parts: Option<XunParts>,
    #[serde(skip)]
    pub xun_part_table: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plant_parts: Option<Map<String, Value>>,
    pub exceed: Option<ExceedChange>,
    pub flying_pet_stats: Option<Map<String, Value>>,
    /// Launcher snapshots derive launch forces from their own factors.
    pub launcher_start_factors: Option<[f64; 2]>,
}

impl RaceEquipment {
    /// Countdown description keys in socket order. Only allocated skills
    /// contribute rows, independently of the level-based vehicle effect.
    pub fn opening_tunes(&self, player_enchant: bool) -> Result<Vec<u16>> {
        let mut ids = Vec::new();
        if let Some(progression) = &self.xun_progression {
            for skill in &progression.selection.skills {
                if skill.id == 0 || skill.points == 0 {
                    continue;
                }
                let (_, group) =
                    super::score_tables::xun_skill(&progression.tuning, skill.id.into())?;
                let id = group
                    .parse::<u16>()
                    .ok()
                    .and_then(|group| group.checked_mul(100))
                    .and_then(|base| base.checked_add(skill.points.into()))
                    .ok_or("invalid Xun skill description ID")?;
                ids.push(id);
            }
        }
        if player_enchant {
            ids.extend_from_slice(&self.factory_abilities);
        }
        Ok(ids)
    }
}

/// Four independently replaceable X/V1 performance slots. Entries use the
/// selected garage snapshot's family, slot, SKU, score and rarity.
#[derive(PartialEq, Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Xv1PartSelection {
    engine: Option<Xv1Part>,
    handle: Option<Xv1Part>,
    wheel: Option<Xv1Part>,
    booster: Option<Xv1Part>,
}

#[derive(PartialEq, Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Xv1Part {
    family: String,
    slot: String,
    item_id: u16,
    value: u16,
    grade: u8,
}

impl Xv1PartSelection {
    pub fn is_empty(&self) -> bool {
        self.engine.is_none()
            && self.handle.is_none()
            && self.wheel.is_none()
            && self.booster.is_none()
    }
}

/// The host provides the selected catalog vehicle's engine grade and both
/// decoded original parts tables from its pack.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Xv1Parts {
    pub engine_grade: u16,
    pub slots: Xv1PartSelection,
    pub parts_const: Value,
    pub parts_params: Value,
}

impl Xv1Parts {
    fn apply(&self, spec: &Value) -> Result<Value> {
        let (family, sku) = match self.engine_grade {
            7 => ("x", 1),
            8 => ("v1", 2),
            _ => return Err("X/V1 parts require a grade-7 or grade-8 catalog kart".into()),
        };
        if spec["defaultExceedType"]
            .as_f64()
            .is_some_and(|type_id| type_id > 0.)
        {
            return Err("X/V1 parts are incompatible with Xun stock".into());
        }
        let slots = &self.slots;
        let mut build = Map::new();
        for (index, (slot, part)) in [
            ("engine", &slots.engine),
            ("handle", &slots.handle),
            ("wheel", &slots.wheel),
            ("booster", &slots.booster),
        ]
        .into_iter()
        .enumerate()
        {
            let Some(part) = part else { continue };
            if part.family != family || part.slot != slot || part.item_id != sku {
                return Err(format!(
                    "X/V1 {slot} part does not match vehicle generation and slot"
                ));
            }
            super::score_tables::x_v1_part_score(
                &self.parts_const,
                &self.parts_params,
                self.engine_grade,
                index,
                sku,
                part.grade,
                part.value,
            )?;
            build.insert(slot.into(), json!(part));
        }
        super::garage_parts(
            &json!({"spec": spec, "grade": self.engine_grade, "family": family, "build": build}),
        )
    }
}

/// Resolved category-specific ItemTable part IDs for a grade-9 build.
/// An absent slot keeps its authored stock part.
#[derive(PartialEq, Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct XunParts {
    pub engine: Option<u8>,
    pub handle: Option<u8>,
    pub wheel: Option<u8>,
    pub booster: Option<u8>,
}

/// Complete numeric driving projection from the host's resolved Exceed rules.
/// The local pack's interface labels alone do not contain all these values.
#[derive(PartialEq, Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExceedChange {
    pub type_id: u8,
    pub fields: Map<String, Value>,
}

impl ExceedChange {
    fn apply(&self, spec: &Value) -> Result<Value> {
        const FIELDS: [&str; 21] = [
            "chargeInstAccelGaugeByBoost",
            "chargeInstAccelGaugeByGrip",
            "chargeInstAccelGaugeByWall",
            "instAccelFactor",
            "instAccelGaugeCooldownTime",
            "instAccelGaugeLength",
            "instAccelGaugeMinUsable",
            "instAccelGaugeMinVelBound",
            "instAccelGaugeMinVelLoss",
            "useExtendedAfterBoosterMore",
            "wallCollGaugeCooldownTime",
            "wallCollGaugeMaxVelLoss",
            "wallCollGaugeMinVelBound",
            "wallCollGaugeMinVelLoss",
            "chargeInstAccelGaugeByWallAdded",
            "chargeInstAccelGaugeByBoostAdded",
            "chargerSystemBoosterUseCount",
            "chargerSystemUseTime",
            "chargeBoostBySpeedAdded",
            "driftGaugeFactor",
            "chargeAntiCollideBalance",
        ];
        if spec["defaultExceedType"].as_f64().unwrap_or(0.) <= 0. {
            return Err("Exceed changes require a grade-9 specification".into());
        }
        if self.fields.len() != FIELDS.len()
            || FIELDS.iter().any(|field| {
                self.fields
                    .get(*field)
                    .and_then(Value::as_f64)
                    .is_none_or(|v| !v.is_finite() || v < 0.)
            })
        {
            return Err("Exceed change requires a complete numeric driving profile".into());
        }
        let mut exceed_types = Map::new();
        exceed_types.insert(self.type_id.to_string(), Value::Object(self.fields.clone()));
        super::garage_parts(&json!({
            "spec": spec, "grade": 9, "family": "xun", "build": {"exceedType": self.type_id}, "exceedTypes": exceed_types,
        }))
    }
}

impl XunParts {
    pub fn installed(&self) -> impl Iterator<Item = (&'static str, u8)> {
        [
            ("engine", self.engine),
            ("handle", self.handle),
            ("wheel", self.wheel),
            ("booster", self.booster),
        ]
        .into_iter()
        .filter_map(|(slot, id)| Some((slot, id?)))
    }

    fn apply(&self, spec: &Value, table: Option<&Value>) -> Result<Value> {
        if spec["defaultExceedType"].as_f64().unwrap_or(0.) <= 0. {
            return Err("Xun parts require a stock grade-9 specification".into());
        }
        let mut build = Map::new();
        for (slot, id) in self.installed() {
            super::part_value(f64::from(id))?;
            let mut part = json!({"family": "xun", "slot": slot, "itemId": id});
            if let Some(table) = table {
                let category = match slot {
                    "engine" => 72,
                    "handle" => 73,
                    "wheel" => 74,
                    _ => 75,
                };
                part["xunPartDelta"] =
                    super::score_tables::xun_part_delta(table, category, id)?.into();
            }
            build.insert(slot.into(), part);
        }
        super::garage_parts(&json!({"spec": spec, "grade": 9, "family": "xun", "build": build}))
    }
}

#[derive(PartialEq, Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClassicProgression {
    pub level: u8,
    pub points: [u8; 4],
}

#[derive(PartialEq, Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct XunProgressionSelection {
    pub level: u8,
    skills: [XunSkillPoints; 3],
    research: u8,
}

#[derive(PartialEq, Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct XunSkillPoints {
    id: u8,
    points: u8,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct XunProgression {
    pub selection: XunProgressionSelection,
    pub tuning: Value,
    pub abilities: Value,
}

impl ClassicProgression {
    /// Field and reason for a selection rejected by the race parameter rules.
    pub fn validate(&self) -> std::result::Result<(), (&'static str, String)> {
        super::progression_parts::validate_progression_fields(
            &json!({"kind":"classic","level":self.level,"points":self.points}),
        )
    }
}

impl XunProgressionSelection {
    /// Validate without constructing a session or allocating unspent points.
    pub fn validate(&self) -> std::result::Result<(), (&'static str, String)> {
        self.validated().map(drop)
    }

    fn validated(&self) -> std::result::Result<Value, (&'static str, String)> {
        let XunProgressionSelection {
            level,
            skills,
            research,
        } = self;
        let progression = json!({"kind": "xun", "level": level, "skills": skills});
        super::progression_parts::validate_progression_fields(&progression)?;
        if !(1..=4).contains(research)
            || skills
                .iter()
                .any(|skill| skill.id > 3 && *research != 4 && (skill.id - 1) / 3 + 1 != *research)
        {
            return Err(("research", "Xun skill requires an open research row".into()));
        }
        Ok(progression)
    }
}

impl XunProgression {
    pub fn has_allocated_points(&self) -> bool {
        self.selection.skills.iter().any(|skill| skill.points != 0)
    }

    fn apply(&self, spec: &Value) -> Result<Value> {
        if spec["defaultExceedType"].as_f64().unwrap_or(0.) <= 0. {
            return Err("Xun progression requires grade-9 stock".into());
        }
        let progression = self.selection.validated().map_err(|(_, e)| e)?;
        let attributes = super::score_tables::xun_skill_attributes(&self.tuning, &self.abilities)?;
        super::apply_progression(
            &json!({"spec": spec, "grade": 9, "progression": progression, "attributes": attributes}),
        )
    }
}

/// Presentation chooses only among equipment already admitted by the host
/// catalog, ownership and race-mode rules. Each pet category is independent.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RacePetPresentation {
    pub rider_pet: bool,
    pub flying_follower: bool,
}

pub fn race_pet_presentation(
    ordinary_admitted: bool,
    flying_admitted: bool,
    local_driver: bool,
    visible: bool,
) -> RacePetPresentation {
    RacePetPresentation {
        rider_pet: ordinary_admitted && visible,
        flying_follower: flying_admitted && local_driver && visible,
    }
}

/// Exact catalog identity selected for a resolved race. Catalog denotes the
/// resource owner of the row, including imported Web generations.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RaceVehicleIdentity {
    catalog: String,
    region: String,
    item_id: u16,
    internal_id: String,
    serial: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    engine_grade: Option<u16>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PetIdentity {
    catalog: String,
    region: String,
    category: u8,
    item_id: u16,
    internal_id: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LocalizedFlyingPet {
    selected: PetIdentity,
    definition_owner: PetIdentity,
    definition: Value,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RaceStockSource {
    /// Speed stock already composed by the caller's catalog provider.
    Stock,
    /// Speed-composed original Xun BodyParam, still without stock parts.
    XunBody,
    /// Original CN P3563 BodyParam with the audited stock Exceed rule table.
    P3563XunBody,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EquipmentRaceMode {
    TimeAttack,
    InfiniteBoost,
}
impl EquipmentRaceMode {
    pub fn drift_max_gauge_override(self) -> Option<f64> {
        match self {
            Self::InfiniteBoost => Some(1.),
            Self::TimeAttack => None,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct RaceLoadout {
    vehicle: RaceVehicleIdentity,
    stock_vehicle: RaceVehicleIdentity,
    stock_source: RaceStockSource,
    mode: EquipmentRaceMode,
    spec: Value,
    body_attributes: Value,
    equipment: RaceEquipment,
    ordinary_pet: Option<PetIdentity>,
    flying_pet: Option<LocalizedFlyingPet>,
    local_driver: bool,
    visible: bool,
}

fn catalog_token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
}

impl RaceLoadout {
    pub(super) fn prepare(mut self) -> Result<Value> {
        let vehicle = &self.vehicle;
        if vehicle != &self.stock_vehicle
            || ![&vehicle.catalog, &vehicle.region, &vehicle.internal_id]
                .into_iter()
                .all(|name| catalog_token(name))
        {
            return Err("race stock does not belong to the selected vehicle identity".into());
        }
        if self
            .equipment
            .x_v1_parts
            .as_ref()
            .is_some_and(|parts| vehicle.engine_grade != Some(parts.engine_grade))
        {
            return Err("X/V1 parts do not match the selected vehicle's engine grade".into());
        }
        if self.equipment.plant_parts.is_some()
            && !vehicle.engine_grade.is_some_and(|grade| grade <= 6)
        {
            return Err("plant parts require a legacy catalog kart".into());
        }
        if self.equipment.xun_progression.is_some() && vehicle.engine_grade != Some(9) {
            return Err(
                "Xun progression does not match the selected vehicle's engine grade".into(),
            );
        }
        if matches!(self.stock_source, RaceStockSource::P3563XunBody)
            && (vehicle.engine_grade != Some(9) || !vehicle.region.eq_ignore_ascii_case("cn"))
        {
            return Err("P3563 Exceed stock requires a CN grade-9 source identity".into());
        }
        let check_pet = |pet: &PetIdentity, category| {
            if pet.category != category
                || pet.item_id == 0
                || ![&pet.catalog, &pet.region, &pet.internal_id]
                    .into_iter()
                    .all(|name| catalog_token(name))
            {
                Err(format!("invalid race pet slot {category} identity"))
            } else {
                Ok(())
            }
        };
        if let Some(pet) = &self.ordinary_pet {
            check_pet(pet, 21)?;
        }
        if self.equipment.flying_pet_stats.is_some() {
            return Err("race loadout takes flying-pet stats from its localized definition".into());
        }
        if let Some(pet) = &self.flying_pet {
            check_pet(&pet.selected, 52)?;
            if !self.local_driver || pet.selected != pet.definition_owner {
                return Err("flying-pet definition does not match the local race selection".into());
            }
            self.equipment.flying_pet_stats = Some(flying_pet_stats(&pet.definition)?);
        }
        let spec = prepare_speed_equipment_for_kart(
            self.spec,
            &self.body_attributes,
            Some(&self.equipment),
            self.stock_source,
            self.mode,
            Some((vehicle.item_id, &vehicle.internal_id)),
        )?;
        let pet_presentation = race_pet_presentation(
            self.ordinary_pet.is_some(),
            self.flying_pet.is_some(),
            self.local_driver,
            self.visible,
        );
        Ok(json!({"vehicle": vehicle, "spec": spec, "petPresentation": pet_presentation}))
    }
}

pub fn prepare_speed_equipment(
    spec: Value,
    body_attributes: &Value,
    equipment: Option<&RaceEquipment>,
    source: RaceStockSource,
    mode: EquipmentRaceMode,
) -> Result<Value> {
    prepare_speed_equipment_for_kart(spec, body_attributes, equipment, source, mode, None)
}

/// Like `prepare_speed_equipment`, with the admitted ItemKart identity for
/// vehicle-specific stock rules. The identity must describe `spec`.
pub fn prepare_speed_equipment_for_kart(
    mut spec: Value,
    body_attributes: &Value,
    equipment: Option<&RaceEquipment>,
    source: RaceStockSource,
    mode: EquipmentRaceMode,
    stock_kart: Option<(u16, &str)>,
) -> Result<Value> {
    if matches!(
        source,
        RaceStockSource::XunBody | RaceStockSource::P3563XunBody
    ) {
        if spec["defaultExceedType"].as_f64().unwrap_or(0.) <= 0. {
            return Err("Xun BodyParam stock requires an authored Exceed type".into());
        }
        xun_body_stock(&mut spec)?;
    }
    if matches!(source, RaceStockSource::P3563XunBody) {
        super::exceed_stock::complete(&mut spec, body_attributes, stock_kart)?;
        if matches!(mode, EquipmentRaceMode::TimeAttack)
            && spec["defaultExceedType"].as_f64() == Some(4.)
            && stock_kart
                .is_some_and(|(id, model)| id == 1605 && model.eq_ignore_ascii_case("keraunosXUN"))
        {
            // The Launcher type-4 stock profile overrides this body's 160 km/h gate.
            set(&mut spec, "wallCollGaugeMinVelBound", 200.)?;
            set(&mut spec, "useExtendedAfterBoosterMore", 0.)?;
        }
    }
    if let Some(build) = equipment {
        spec = compose_race_equipment(&spec, body_attributes, build)?;
    }
    if let Some(value) = mode.drift_max_gauge_override() {
        spec["driftMaxGauge"] = value.into();
    }
    Ok(spec)
}

/// Authored local race placement and the retained follow spring. The caller
/// owns timeline resets and supplies the world-space target each frame.
pub const FLYING_PET_OFFSET: [f32; 3] = [0.59, 0.75, 0.5];

pub fn follow_flying_pet(
    position: &mut [f32; 3],
    velocity: &mut [f32; 3],
    target: [f32; 3],
    delta_ms: u32,
) {
    let offset = std::array::from_fn::<_, 3, _>(|i| position[i] - target[i]);
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let distance = dot(offset, offset).sqrt();
    if distance == 0. {
        return;
    }
    let step = (delta_ms as f32 * 0.001).min(0.05);
    let force = -(350. * distance + dot(*velocity, offset) * 2. / distance);
    for i in 0..3 {
        let accel = force * offset[i] / distance - velocity[i] * 11.;
        velocity[i] += accel * step;
        position[i] += velocity[i] * step;
    }
}

/// P3563 BodyParam holds the four stock part levels and the bare body values.
/// Apply this only to original body parameters, before interchangeable parts.
/// A resolved Launcher snapshot has already passed through this operation.
pub fn xun_body_stock(spec: &mut Value) -> Result<()> {
    let fields = super::progression_parts::stock_part_fields(
        spec.as_object().ok_or("missing Xun body spec")?,
    )?;
    for (field, value) in fields {
        if field != "normalBoosterTime" || spec[field].as_f64() != Some(2_000_000.) {
            set(spec, field, value)?;
        }
    }
    Ok(())
}

pub fn flying_pet_stats(localized_definition: &Value) -> Result<Map<String, Value>> {
    if !localized_definition["attributes"].is_array() {
        return Err("invalid flying-pet parameter definition".into());
    }
    let names: Map<String, Value> = PET_FIELDS
        .into_iter()
        .map(|(name, field)| (name.to_owned(), field.into()))
        .collect();
    let result = apply(
        "petDefinitionStats",
        &json!({"definition": localized_definition, "names": names}),
    )?;
    Ok(result.as_object().unwrap().clone())
}

fn factory_abilities(spec: &mut Value, build: &RaceEquipment) -> Result<()> {
    if build.factory_abilities.len() > 3 {
        return Err("a race build can have at most three physical factory abilities".into());
    }
    let mut groups = BTreeSet::new();
    for &id in &build.factory_abilities {
        let group = id / 100;
        let tier = id % 100;
        if !(1..=9).contains(&group) || !(1..=3).contains(&tier) {
            return Err(format!("unknown physical factory ability {id}"));
        }
        if !groups.insert(group) {
            return Err(format!("duplicate physical factory ability group {group}"));
        }
        if let Some(table) = &build.factory_ability_table {
            let deltas = super::enchant::race_ability_deltas(table, group, tier)?;
            for (field, delta) in deltas.as_object().ok_or("invalid race enchant deltas")? {
                if FACTORY_FIELDS.iter().any(|(known, _)| field == known) {
                    add(
                        spec,
                        field,
                        delta.as_f64().ok_or("invalid race enchant delta")?,
                    )?;
                }
            }
        } else {
            let (field, deltas) = FACTORY_FIELDS[usize::from(group - 1)];
            add(spec, field, deltas[usize::from(tier - 1)])?;
        }
    }
    Ok(())
}

/// Compose the selected speed spec once, after mode/baseline selection and
/// before mapping into the physical kart. Supply the untranslated stock spec.
pub fn compose_race_equipment(
    spec: &Value,
    body_attributes: &Value,
    build: &RaceEquipment,
) -> Result<Value> {
    if !spec.is_object() {
        return Err("missing race equipment base spec".into());
    }
    let equipped_parts = if let Some(parts) = &build.plant_parts {
        if build.x_v1_parts.is_some()
            || build.xun_parts.is_some()
            || build.exceed.is_some()
            || build.xun_progression.is_some()
        {
            return Err("plant parts are incompatible with modern garage parts".into());
        }
        Some(super::garage_parts(
            &json!({"spec": spec, "family": "legacy", "build": parts}),
        )?)
    } else if let Some(parts) = &build.x_v1_parts {
        if build.xun_parts.is_some()
            || build.exceed.is_some()
            || build.classic_progression.is_some()
            || build.xun_progression.is_some()
        {
            return Err(
                "X/V1 parts cannot be combined with a different generation's garage build".into(),
            );
        }
        Some(parts.apply(spec)?)
    } else {
        build
            .xun_parts
            .as_ref()
            .map(|parts| parts.apply(spec, build.xun_part_table.as_ref()))
            .transpose()?
    };
    let parts_spec = equipped_parts.as_ref().unwrap_or(spec);
    let equipped_exceed = build
        .exceed
        .as_ref()
        .map(|exceed| exceed.apply(parts_spec))
        .transpose()?;
    let tunable = equipped_exceed.as_ref().unwrap_or(parts_spec);
    let mut result = if let Some(progression) = &build.classic_progression {
        if build.xun_parts.is_some() || build.exceed.is_some() || build.xun_progression.is_some() {
            return Err("classic progression is incompatible with Xun equipment".into());
        }
        apply(
            "progression",
            &json!({
                "spec": tunable,
                "grade": 0,
                "progression": {"kind": "classic", "level": progression.level, "points": progression.points},
            }),
        )?
    } else if let Some(progression) = &build.xun_progression {
        progression.apply(tunable)?
    } else {
        tunable.clone()
    };
    factory_abilities(&mut result, build)?;
    for field in ["normalBoosterTime", "teamBoosterTime"] {
        if spec[field].as_f64() == Some(2_000_000.) {
            result[field] = spec[field].clone();
        }
    }
    let before_flight = result["forwardAccel"].as_f64();
    let stats = build.flying_pet_stats.as_ref();
    let mut fields = Vec::new();
    for (name, value) in stats.into_iter().flatten() {
        if !PET_FIELDS.iter().any(|(_, field)| *field == name) {
            return Err(format!("unknown flying-pet stat {name}"));
        }
        let delta = value
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("invalid flying-pet stat {name}"))?;
        if delta != 0. {
            fields.push(name);
        }
    }
    if !fields.is_empty() {
        // The pet operation retains the infinite-booster sentinel. Factory
        // abilities use the existing tuning delta rules.
        result = apply(
            "petStats",
            &json!({"spec": result, "stats": stats, "names": fields}),
        )?;
    }

    if build.launcher_start_factors.is_none() && fields.is_empty() {
        return Ok(result);
    }
    let final_accel = numeric(&result, "forwardAccel")?;
    let ordinary_accel = if build.launcher_start_factors.is_some() {
        numeric(spec, "forwardAccel")?
    } else {
        // BodyParam cars keep stock launch force for ordinary garage
        // overlays. Only the flying-pet delta uses the BodyParam factors.
        before_flight.ok_or("missing pre-flight forward force")?
    };
    for (index, (field, attribute)) in [
        ("startForwardAccelItem", "StartForwardAccelFactorItem"),
        ("startForwardAccelSpeed", "StartForwardAccelFactorSpeed"),
    ]
    .into_iter()
    .enumerate()
    {
        let pet_offset = stats
            .and_then(|stats| stats.get(field))
            .and_then(Value::as_f64)
            .unwrap_or(0.);
        if final_accel == ordinary_accel && pet_offset == 0. {
            continue;
        }
        let factor = if let Some(factors) = build.launcher_start_factors {
            factors[index]
        } else {
            let attrs = body_attributes
                .as_array()
                .ok_or("missing race equipment BodyParam attributes")?;
            let text = attrs
                .iter()
                .find(|attr| attr["name"] == attribute)
                .and_then(|attr| attr["value"].as_str())
                .unwrap_or("0");
            parse_decimal_number(text)
                .ok_or_else(|| format!("invalid flying-pet launch factor {attribute}"))?
        };
        if !factor.is_finite() {
            return Err(format!("invalid race equipment launch factor {attribute}"));
        }
        // Keep any per-vehicle stock launch override when applying the
        // change in launch force derived from the new forward force.
        let launch_delta = rounded(
            pet_start_acceleration(factor, final_accel)
                - pet_start_acceleration(factor, ordinary_accel),
        );
        let launch = rounded(rounded(numeric(&result, field)? + launch_delta) + pet_offset);
        set(&mut result, field, launch)?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_progression_group_304_composes_all_ten_tiers() {
        let stock = json!({
            "transAccelFactor": 1.75,
            "startBoosterTimeSpeed": 1200.,
            "startBoosterTimeItem": 900.,
            "boostAccelFactorOnlyItem": 1.5,
            "boostAccelFactor": 1.75,
            "itemBoosterTime": 3000.,
            "driftMaxGauge": 3500.,
        });
        let tiers = [
            (0.0001, 5., 0.001),
            (0.0003, 10., 0.003),
            (0.0006, 15., 0.005),
            (0.001, 20., 0.009),
            (0.0014, 30., 0.013),
            (0.0019, 40., 0.019),
            (0.0025, 50., 0.025),
            (0.0032, 65., 0.033),
            (0.004, 80., 0.041),
            (0.005, 100., 0.05),
        ];
        let mut actual = Vec::new();
        let mut expected = Vec::new();
        for (index, (trans, time, item_boost)) in tiers.into_iter().enumerate() {
            let tier = index as u8 + 1;
            let build = RaceEquipment {
                classic_progression: Some(ClassicProgression {
                    level: 5,
                    points: [0, 0, 0, tier],
                }),
                ..Default::default()
            };
            for mode in [
                EquipmentRaceMode::TimeAttack,
                EquipmentRaceMode::InfiniteBoost,
            ] {
                actual.push(
                    prepare_speed_equipment(
                        stock.clone(),
                        &json!([]),
                        Some(&build),
                        RaceStockSource::Stock,
                        mode,
                    )
                    .unwrap(),
                );
                let mut spec = stock.clone();
                spec["transAccelFactor"] = rounded(1.75 + rounded(trans)).into();
                spec["startBoosterTimeSpeed"] = (1200. + time).into();
                spec["startBoosterTimeItem"] = (900. + time).into();
                spec["boostAccelFactorOnlyItem"] = rounded(1.5 + rounded(item_boost)).into();
                if matches!(mode, EquipmentRaceMode::InfiniteBoost) {
                    spec["driftMaxGauge"] = 1.0.into();
                }
                expected.push(spec);
            }
        }
        assert_eq!(actual, expected);
    }

    #[test]
    fn classic_progression_group_304_accepts_sparse_specs() {
        let stock = json!({"transAccelFactor": 1.75, "startBoosterTimeSpeed": 1200.});
        let build = RaceEquipment {
            classic_progression: Some(ClassicProgression {
                level: 5,
                points: [0, 0, 0, 10],
            }),
            ..Default::default()
        };
        let mut expected = stock.clone();
        expected["transAccelFactor"] = rounded(1.75 + rounded(0.005)).into();
        expected["startBoosterTimeSpeed"] = 1300.0.into();
        assert_eq!(
            compose_race_equipment(&stock, &json!([]), &build).unwrap(),
            expected
        );
    }

    #[test]
    fn opening_tunes_use_allocated_skill_groups_in_slot_order() {
        let skill = |id: &str, group: &str| {
            json!({"name":"Skill","attributes":[
                {"name":"idx","value":id},{"name":"tuneGroupId","value":group}
            ]})
        };
        let mut build = RaceEquipment {
            xun_progression: Some(XunProgression {
                selection: XunProgressionSelection {
                    level: 5,
                    research: 4,
                    skills: [
                        XunSkillPoints { id: 7, points: 5 },
                        XunSkillPoints { id: 2, points: 0 },
                        XunSkillPoints { id: 1, points: 3 },
                    ],
                },
                tuning: json!({"children":[{"name":"tuningSkillSet","children":[
                    skill("1","602"),skill("2","603"),skill("7","601")
                ]}]}),
                abilities: Value::Null,
            }),
            ..Default::default()
        };
        assert_eq!(build.opening_tunes(false).unwrap(), [60105, 60203]);
        for slot in &mut build.xun_progression.as_mut().unwrap().selection.skills {
            slot.points = 0;
        }
        assert!(build.opening_tunes(false).unwrap().is_empty());
    }

    #[test]
    fn opening_tunes_exclude_stock_abilities_and_classic_points() {
        let build = RaceEquipment {
            factory_abilities: vec![4202, 4201],
            classic_progression: Some(ClassicProgression {
                level: 3,
                points: [2, 1, 0, 0],
            }),
            ..Default::default()
        };
        assert!(build.opening_tunes(false).unwrap().is_empty());
        assert_eq!(build.opening_tunes(true).unwrap(), [4202, 4201]);
    }

    #[test]
    fn x_v1_parts_check_authored_sku_rarity_and_slot_before_replacing_stock() {
        let node = |name, attrs: &[(&str, &str)], children: Vec<Value>| {
            json!({
                "name": name,
                "attributes": attrs.iter().map(|(name,value)| json!({"name":name,"value":value})).collect::<Vec<_>>(),
                "children": children,
            })
        };
        let stock = json!({"defaultExceedType":0,"partsLocks":[0,0,0,0,0,0],
            "transAccelFactor":1.6,"steerConstraint":20.,"driftEscapeForce":4300.,"normalBoosterTime":2900.});
        let normal = || {
            node(
                "normal",
                &[("min", "810"), ("max", "900"), ("unit", "10")],
                vec![],
            )
        };
        let field = |name| node("section", &[("param", name)], vec![normal()]);
        let table = |family, engine_grade, sku| {
            let sections = if family == "x" {
                vec![node("defaultSection", &[], vec![normal()])]
            } else {
                vec![node(
                    "grade",
                    &[("engineGrade", "8")],
                    vec![field("SteerConstraint"), field("NormalBoosterTime")],
                )]
            };
            let parameters = [("64", "SteerConstraint"), ("66", "NormalBoosterTime")].map(
                |(category, field)| {
                    node(
                        "itemCategory",
                        &[("id", category)],
                        vec![node(
                            "part",
                            &[("itemId", sku)],
                            vec![node("Param", &[("name", field)], vec![])],
                        )],
                    )
                },
            );
            json!({"xV1Parts": {"engineGrade": engine_grade,
                "slots": {"handle":{"family":family,"itemId":sku.parse::<u16>().unwrap(),"slot":"handle","value":900,"grade":4},
                    "booster":{"family":family,"itemId":sku.parse::<u16>().unwrap(),"slot":"booster","value":900,"grade":4}},
                "partsConst": node("partsConst", &[], vec![node("gradeSection", &[], sections)]),
                "partsParams": node("PartsParamList", &[], parameters.to_vec())},
                "factoryAbilities":[501]})
        };
        for request in [table("x", 7, "1"), table("v1", 8, "2")] {
            let compose = |stock: &Value, request: Value| {
                compose_race_equipment(stock, &json!([]), &serde_json::from_value(request).unwrap())
            };
            let equipped = compose(&stock, request.clone()).unwrap();
            assert_eq!(equipped["normalBoosterTime"], 3030.);
            assert_eq!(
                equipped["steerConstraint"],
                rounded(rounded(22.8) + rounded(1.95))
            );
            assert_eq!(equipped["driftEscapeForce"], stock["driftEscapeForce"]);
            assert_eq!(compose(&stock, request.clone()).unwrap(), equipped);
            assert_eq!(compose(&stock, json!({})).unwrap(), stock);
            let grade = &request["xV1Parts"]["engineGrade"];
            let vehicle = json!({"catalog":"fixture","region":"cn","itemId":1,
                "internalId":"testKart","serial":0,"engineGrade":grade});
            let mut loadout = json!({"vehicle":vehicle,"stockVehicle":vehicle,"stockSource":"stock",
                "mode":"time-attack","spec":stock,"bodyAttributes":[],"equipment":request,
                "localDriver":true,"visible":true});
            assert_eq!(
                apply("prepareRaceLoadout", &loadout).unwrap()["spec"],
                equipped
            );
            loadout["vehicle"]["engineGrade"] = 6.into();
            loadout["stockVehicle"]["engineGrade"] = 6.into();
            assert!(apply("prepareRaceLoadout", &loadout)
                .unwrap_err()
                .contains("engine grade"));
            let mut locked = stock.clone();
            locked["partsLocks"][2] = 1.into();
            assert!(compose(&locked, request.clone())
                .unwrap_err()
                .contains("slot locked"));
            for (field, bad) in [
                ("value", json!(899)),
                ("grade", json!(3)),
                ("slot", json!("wheel")),
                ("itemId", json!(3)),
            ] {
                let mut invalid = request.clone();
                invalid["xV1Parts"]["slots"]["handle"][field] = bad;
                assert!(compose(&stock, invalid).is_err());
            }
        }
    }

    #[test]
    fn race_loadout_composes_verified_slots_from_stock_once() {
        let vehicle = json!({"catalog":"p3553-xun", "region":"cn", "itemId":1518, "internalId":"cottonXUN", "serial":0});
        let ordinary = json!({"catalog":"base", "region":"cn", "category":21, "itemId":3, "internalId":"panda1"});
        let flying = json!({"catalog":"p3563", "region":"cn", "category":52, "itemId":60, "internalId":"flyingAnniv16"});
        let mut input = json!({
            "vehicle": vehicle, "stockVehicle": vehicle, "stockSource":"xunBody", "mode":"infinite-boost",
            "spec": {"defaultExceedType":4,"defaultEngineType":1,"defaultHandleType":1,"defaultWheelType":1,"defaultBoosterType":1,
                "partsLocks":[0,0,0,0,0,0],"normalBoosterTime":2950.,"transAccelFactor":1.5,"steerConstraint":23.,"driftEscapeForce":4200.,
                "forwardAccel":2500.,"startForwardAccelItem":2000.,"startForwardAccelSpeed":3000.,"driftMaxGauge":4300.},
            "bodyAttributes": [], "equipment":{"xunParts":{"booster":30}},
            "ordinaryPet": ordinary, "flyingPet":{"selected":flying,"definitionOwner":flying,
                "definition":{"attributes":[{"name":"ForwardAccelForce","value":"4"}]}},
            "localDriver":true, "visible":true,
        });
        let result = apply("prepareRaceLoadout", &input).unwrap();
        assert_eq!(result["spec"]["normalBoosterTime"], 2967.);
        assert_eq!(result["spec"]["forwardAccel"], 2504.);
        assert_eq!(result["spec"]["driftMaxGauge"], 1.);
        assert_eq!(
            result["petPresentation"],
            json!({"riderPet":true,"flyingFollower":true})
        );
        assert_eq!(apply("prepareRaceLoadout", &input).unwrap(), result);
        let mut stock = input["spec"].clone();
        xun_body_stock(&mut stock).unwrap();
        input["spec"] = stock;
        input["stockSource"] = "stock".into();
        assert_eq!(apply("prepareRaceLoadout", &input).unwrap(), result);

        for (path, value) in [
            ("/stockVehicle/serial", json!(1)),
            ("/stockVehicle/internalId", json!("wrongModel")),
            ("/ordinaryPet/category", json!(52)),
            ("/flyingPet/definitionOwner/region", json!("kr")),
        ] {
            let mut invalid = input.clone();
            *invalid.pointer_mut(path).unwrap() = value;
            assert!(apply("prepareRaceLoadout", &invalid).is_err());
        }
        input["equipment"]["flyingPetStats"] = json!({"forwardAccel":4});
        assert!(apply("prepareRaceLoadout", &input).is_err());
        input["equipment"] = json!({});
        input["flyingPet"] = Value::Null;
        let removed = apply("prepareRaceLoadout", &input).unwrap();
        assert_eq!(removed["spec"]["normalBoosterTime"], 2891.);
        assert_eq!(removed["spec"]["forwardAccel"], 2500.);
        assert_eq!(
            removed["petPresentation"],
            json!({"riderPet":true,"flyingFollower":false})
        );
    }

    #[test]
    fn keraunos_wall_gate_requires_audited_type_four_time_attack_stock() {
        let vehicle = json!({
            "catalog":"p3563", "region":"cn", "engineGrade":9,
            "itemId":1605, "internalId":"keraunosXUN", "serial":0,
        });
        let input = json!({
            "vehicle":vehicle, "stockVehicle":vehicle,
            "stockSource":"p3563XunBody", "mode":"time-attack",
            "spec": {
                "defaultExceedType":4, "wallCollGaugeMinVelBound":160.,
                "useExtendedAfterBoosterMore":1., "driftMaxGauge":4400.,
                "defaultEngineType":1, "defaultHandleType":1, "defaultWheelType":1,
                "defaultBoosterType":1, "transAccelFactor":1.5, "steerConstraint":23.,
                "driftEscapeForce":4200., "normalBoosterTime":2900.,
            },
            "bodyAttributes":[
                {"name":"wallCollGaugeMinVelBound", "value":"160"},
                {"name":"useExtendedAfterBoosterMore", "value":"true"},
            ],
            "equipment":{}, "localDriver":true, "visible":true,
        });
        let prepared = apply("prepareRaceLoadout", &input).unwrap();
        let mut expected = prepared["spec"].clone();
        assert_eq!(expected["wallCollGaugeMinVelBound"], 200.);
        assert_eq!(expected["useExtendedAfterBoosterMore"], 0.);
        expected["useExtendedAfterBoosterMore"] = 1.0.into();
        assert_eq!(input["spec"]["wallCollGaugeMinVelBound"], 160.);
        expected["wallCollGaugeMinVelBound"] = 160.0.into();

        for (field, value) in [("itemId", json!(1604)), ("internalId", json!("cottonXUN"))] {
            let mut other = input.clone();
            other["vehicle"][field] = value.clone();
            other["stockVehicle"][field] = value;
            assert_eq!(
                apply("prepareRaceLoadout", &other).unwrap()["spec"],
                expected
            );
        }
        for (field, value) in [("engineGrade", json!(8)), ("region", json!("kr"))] {
            let mut other = input.clone();
            other["vehicle"][field] = value.clone();
            other["stockVehicle"][field] = value;
            assert!(apply("prepareRaceLoadout", &other).is_err());
        }

        let mut other = input.clone();
        other["mode"] = "infinite-boost".into();
        let mut infinite = expected.clone();
        infinite["driftMaxGauge"] = 1.0.into();
        assert_eq!(
            apply("prepareRaceLoadout", &other).unwrap()["spec"],
            infinite
        );

        other = input.clone();
        other["spec"]["defaultExceedType"] = 2.into();
        assert_eq!(
            apply("prepareRaceLoadout", &other).unwrap()["spec"]["wallCollGaugeMinVelBound"],
            160.,
        );

        other = input.clone();
        other["stockSource"] = "xunBody".into();
        assert_eq!(
            apply("prepareRaceLoadout", &other).unwrap()["spec"]["wallCollGaugeMinVelBound"],
            160.,
        );
        other["stockSource"] = "stock".into();
        other["spec"] = expected.clone();
        assert_eq!(
            apply("prepareRaceLoadout", &other).unwrap()["spec"],
            expected
        );
    }

    #[test]
    fn ordinary_and_flying_pets_have_independent_presentation_and_follow() {
        let local = race_pet_presentation(true, true, true, true);
        assert!(local.rider_pet && local.flying_follower);
        let remote = race_pet_presentation(true, true, false, true);
        assert!(remote.rider_pet && !remote.flying_follower);
        let hidden = race_pet_presentation(true, true, true, false);
        assert!(!hidden.rider_pet && !hidden.flying_follower);
        let mut position = [0.; 3];
        let mut velocity = [0.; 3];
        follow_flying_pet(&mut position, &mut velocity, [1., 0., 0.], 20);
        assert!((position[0] - 0.14).abs() < 1e-6);
        assert!((velocity[0] - 7.).abs() < 1e-6);
        assert_eq!(velocity[1..], [0., 0.]);
    }

    #[test]
    fn xun_replacement_consumes_stock_part_once_and_respects_the_slot_lock() {
        let mut stock = json!({
            "defaultExceedType": 1, "defaultEngineType": 1, "defaultHandleType": 1,
            "defaultWheelType": 1, "defaultBoosterType": 1, "partsLocks": [0,0,0,0,0,0],
            "transAccelFactor": 1.5, "steerConstraint": 23., "driftEscapeForce": 4200.,
            "normalBoosterTime": 2900.,
        });
        xun_body_stock(&mut stock).unwrap();
        let selection = RaceEquipment {
            xun_parts: Some(XunParts {
                booster: Some(30),
                ..Default::default()
            }),
            ..Default::default()
        };
        let run =
            |spec: &Value, build: &RaceEquipment| compose_race_equipment(spec, &json!([]), build);
        assert_eq!(run(&stock, &selection).unwrap()["normalBoosterTime"], 2917.);
        assert_eq!(run(&stock, &RaceEquipment::default()).unwrap(), stock);
        stock["partsLocks"][3] = 1.into();
        assert!(run(&stock, &selection).is_err());
        stock["partsLocks"][3] = 0.into();
        stock["normalBoosterTime"] = 2_000_000.0.into();
        assert_eq!(
            run(&stock, &selection).unwrap()["normalBoosterTime"],
            2_000_000.
        );
    }

    #[test]
    fn p3563_launcher_recomputes_modified_start_force_from_authored_enchant() {
        let body = json!([
            {"name":"ForwardAccelForce", "value":"154"},
            {"name":"StartForwardAccelFactorSpeed", "value":"1.7"},
        ]);
        let baseline = crate::static_tables::speed_baselines::require_json("cn", 7).unwrap();
        let stock =
            crate::body_spec::launcher_body_spec(&body, &baseline["fields"], false, false).unwrap();
        let make_table = |delta: &str| {
            json!({"name":"TuneAbilityList", "children":[
                {"name":"TuneGroup", "attributes":[{"name":"id","value":"2"}],"children":[
                    {"name":"Tune","attributes":[{"name":"id","value":"3"}],"children":[
                        {"name":"EnchanterAddSpec","attributes":[{"name":"forwardAccel","value":delta}]}
                    ]}
                ]}
            ]})
        };
        let make_build = |delta| RaceEquipment {
            factory_abilities: vec![203],
            factory_ability_table: Some(make_table(delta)),
            launcher_start_factors: Some(crate::body_spec::launcher_start_factors(&body).unwrap()),
            ..Default::default()
        };
        assert_eq!(stock["startForwardAccelSpeed"], f64::from(3745.588_f32));
        let modified = compose_race_equipment(&stock, &body, &make_build("3.5")).unwrap();
        assert_eq!(modified["forwardAccel"], 2307.5);
        assert_eq!(modified["startForwardAccelSpeed"], f64::from(3751.538_f32));
        let changed_table = compose_race_equipment(&stock, &body, &make_build("4.5")).unwrap();
        assert_eq!(changed_table["forwardAccel"], 2308.5);
        assert_eq!(
            changed_table["startForwardAccelSpeed"],
            f64::from(3753.238_f32)
        );
    }

    #[test]
    fn xun_slots_use_the_pack_parts_value_rows() {
        let mut stock = json!({
            "defaultExceedType": 4, "defaultEngineType": 1, "defaultHandleType": 1,
            "defaultWheelType": 1, "defaultBoosterType": 1, "partsLocks": [0,0,0,0,0,0],
            "transAccelFactor": 1.5, "steerConstraint": 24., "driftEscapeForce": 4200.,
            "normalBoosterTime": 3000.,
        });
        xun_body_stock(&mut stock).unwrap();
        let rows = [(72, "0.6"), (73, "0.5"), (74, "500"), (75, "120")].map(|(category, value)| {
            json!({"name":"parts","attributes":[
                {"name":"partsCatId","value":category.to_string()},
                {"name":"partsItemId","value":"2"},
                {"name":"value","value":value},
            ]})
        });
        let build = RaceEquipment {
            xun_parts: Some(XunParts {
                engine: Some(2),
                handle: Some(2),
                wheel: Some(2),
                booster: Some(2),
            }),
            xun_part_table: Some(json!({"children":[{"name":"partsValue","children":rows}]})),
            ..Default::default()
        };
        let modified = compose_race_equipment(&stock, &json!([]), &build).unwrap();
        assert_eq!(modified["transAccelFactor"], f64::from(2.1_f32));
        assert_eq!(modified["steerConstraint"], 24.5);
        assert_eq!(modified["driftEscapeForce"], 4700.);
        assert_eq!(modified["normalBoosterTime"], 3120.);
    }

    #[test]
    fn kit_composes_from_stock_once_and_keeps_the_infinite_sentinel() {
        let stock = json!({
            "forwardAccel": 100., "startForwardAccelItem": 80., "startForwardAccelSpeed": 90.,
            "normalBoosterTime": 2000000., "driftMaxGauge": 1.,
        });
        let body = json!([{"name": "StartForwardAccelFactorSpeed", "value": "2"}]);
        let pet = flying_pet_stats(&json!({"attributes": [
            {"name": "ForwardAccelForce", "value": "4"},
            {"name": "NormalBoosterTime", "value": "200"},
            {"name": "StartForwardAccelSpeed", "value": "20"}
        ]}))
        .unwrap();
        let both = RaceEquipment {
            factory_abilities: vec![203, 501, 801],
            flying_pet_stats: Some(pet.clone()),
            ..Default::default()
        };
        let factory = RaceEquipment {
            flying_pet_stats: None,
            ..both.clone()
        };
        let pet_only = RaceEquipment {
            flying_pet_stats: Some(pet),
            ..Default::default()
        };
        let compose =
            |equipment: &RaceEquipment| compose_race_equipment(&stock, &body, equipment).unwrap();
        assert_eq!(compose(&RaceEquipment::default()), stock);
        assert_eq!(compose(&factory)["forwardAccel"], 103.5);
        assert_eq!(compose(&factory)["startForwardAccelSpeed"], 90.);
        assert_eq!(compose(&pet_only)["forwardAccel"], 104.);
        let selected = compose(&both);
        assert_eq!(selected["forwardAccel"], 107.5);
        assert_eq!(selected["startForwardAccelSpeed"], 118.);
        assert_eq!(
            compose(&RaceEquipment {
                launcher_start_factors: Some([0., 2.]),
                ..both.clone()
            })["startForwardAccelSpeed"],
            125.
        );
        assert_eq!(selected["normalBoosterTime"], 2000000.);
        assert_eq!(selected["driftMaxGauge"], 1.);
        assert_eq!(compose(&both), selected);
        assert_eq!(compose(&RaceEquipment::default()), stock);
        assert!(compose_race_equipment(
            &stock,
            &body,
            &RaceEquipment {
                factory_abilities: vec![201, 203],
                ..Default::default()
            }
        )
        .is_err());
    }

    #[test]
    fn unknown_flying_pet_field_and_over_budget_points_are_rejected() {
        let spec = json!({"forwardAccel": 100.});
        let flight = RaceEquipment {
            flying_pet_stats: json!({"mass": 5.}).as_object().cloned(),
            ..Default::default()
        };
        assert!(compose_race_equipment(&spec, &json!([]), &flight).is_err());
        let garage = RaceEquipment {
            classic_progression: Some(ClassicProgression {
                level: 1,
                points: [5, 0, 0, 0],
            }),
            ..Default::default()
        };
        assert!(compose_race_equipment(&spec, &json!([]), &garage).is_err());
    }
}
