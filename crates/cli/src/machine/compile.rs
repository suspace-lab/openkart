//! Exact tuning choices and the shared in-memory ProfilePatch builder.
use super::{catalog, documents, files, Failure};
use crate::{tune, Profile, RacePack};
use openkart_runtime::host::tuning::{Ability, Tuning};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

type Result<T> = std::result::Result<T, Failure>;
fn invalid_part(slot: &str) -> Failure {
    let mut error = invalid();
    // Only report known field names. Never echo arbitrary document contents.
    if matches!(slot, "engine" | "handle" | "wheel" | "booster") {
        error.message = format!("Unavailable or locked {slot} part. Check api catalog tuning --section parts for this kart and row");
    }
    error
}
pub(super) fn invalid() -> Failure {
    Failure::new(
        4,
        "invalid_tuning",
        "Check row, sockets, part locks, tiers, research and point budget",
        Some("--input"),
    )
}

#[derive(Default)]
pub(super) struct Patch(BTreeMap<String, Option<Value>>);
impl Patch {
    pub fn add(&mut self, key: &str, value: Option<Value>) -> Result<()> {
        if self.0.insert(key.into(), value).is_some() {
            return Err(Failure::usage("Duplicate or conflicting profile operation"));
        }
        Ok(())
    }
    pub fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }
    pub fn model(&self) -> Option<&str> {
        self.0.get("kart")?.as_ref()?.as_str()
    }
    pub fn empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn reset(&mut self) -> Result<()> {
        for path in [
            "stockExceed",
            "equipment.factoryAbilities",
            "equipment.xunParts",
            "equipment.xunProgression",
            "equipment.classicProgression",
            "equipment.classicCoatingSlot",
            "equipment.xV1Parts",
            "equipment.plantParts",
            "equipment.exceed",
        ] {
            self.add(path, None)?;
        }
        Ok(())
    }
    pub fn vehicle(&mut self, id: &str, row: Option<u16>) -> Result<()> {
        self.add("kart", Some(json!(id)))?;
        self.add("equipment.kartItemId", row.map(Value::from))
    }
    pub fn finish(&self, before: &Profile) -> Result<(Value, Profile)> {
        self.finish_selected(before, None)
            .map(|(doc, after, _)| (doc, after))
    }
    pub fn finish_selected(
        &self,
        before: &Profile,
        garage: Option<&files::cars::Snapshot>,
    ) -> Result<(Value, Profile, Vec<Value>)> {
        let mut set = json!({});
        let mut unset = vec![];
        for (k, v) in &self.0 {
            if let Some(v) = v {
                set[k] = v.clone();
            } else {
                unset.push(k);
            }
        }
        let mut patch = json!({"schema":"openkart.profile-patch/1","set":set,"unset":unset});
        if let Some(g) = garage.filter(|g| !g.bindings.is_empty()) {
            patch["kartBindings"] = json!(g.bindings);
        }
        let bytes = serde_json::to_vec(&patch).unwrap();
        if bytes.len() > files::LIMIT {
            return Err(documents::invalid("--input"));
        }
        let (after, changes) = documents::apply_selected(before, &bytes, garage)?;
        Ok((patch, after, changes))
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Tune {
    pub id: u16,
    pub tier: u16,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Skill {
    pub id: u16,
    pub points: u16,
}
#[derive(Default, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Intent {
    pub tunes: Option<Vec<Tune>>,
    pub parts: Option<BTreeMap<String, u16>>,
    pub level: Option<u8>,
    pub research: Option<u8>,
    pub skills: Option<Vec<Skill>>,
    pub exceed: Option<String>,
    #[serde(default)]
    pub reset_performance: bool,
}
fn allowed(options: &[Ability], id: u16, tier: u16) -> bool {
    options
        .iter()
        .any(|a| a.id == id && a.tiers.contains_key(&tier))
}
impl Skill {
    fn available(&self, tuning: &Tuning) -> bool {
        // A selected but unallocated skill has no effect tier in the table.
        tuning.skills.iter().any(|skill| {
            skill.id == self.id && (self.points == 0 || skill.tiers.contains_key(&self.points))
        })
    }
}

impl Intent {
    pub fn apply(&self, p: &Profile, t: &Tuning, patch: &mut Patch) -> Result<()> {
        if self.reset_performance {
            patch.reset()?;
        }
        if let Some(tunes) = &self.tunes {
            let mut seen = BTreeSet::new();
            if tunes.len() > t.sockets
                || tunes
                    .iter()
                    .any(|a| !seen.insert(a.id) || !allowed(&t.tunes, a.id, a.tier))
            {
                return Err(invalid());
            }
            let codes = tunes
                .iter()
                .map(|a| a.id * 100 + a.tier)
                .collect::<Vec<_>>();
            patch.add("equipment.factoryAbilities", Some(json!(codes)))?;
        }
        if let Some(parts) = &self.parts {
            if parts.is_empty() {
                return Err(invalid());
            }
            patch.add("equipment.xunParts", Some(json!(parts)))?;
        }
        if self.skills.is_some() || self.level.is_some() || self.research.is_some() {
            if self
                .skills
                .as_ref()
                .is_some_and(|list| list.iter().any(|s| !s.available(t)))
            {
                return Err(invalid());
            }
            let prev = json!(p.equipment.xun_progression);
            let level = self
                .level
                .map(u64::from)
                .or_else(|| prev["level"].as_u64())
                .ok_or_else(invalid)?;
            let research = self
                .research
                .map(u64::from)
                .or_else(|| prev["research"].as_u64());
            let skills = match &self.skills {
                Some(list) => list.iter().map(|s| json!(s)).collect(),
                None => prev["skills"].as_array().cloned().unwrap_or_default(),
            };
            let (selection, _, _) = tune::compile_progression(t, level as usize, skills, research)
                .map_err(|_| invalid())?;
            patch.add("equipment.xunProgression", Some(selection))?;
        }
        if let Some(v) = &self.exceed {
            if v != "stock" || t.stock_exceed.is_none() {
                return Err(invalid());
            }
            patch.add("stockExceed", Some(json!(true)))?;
            patch.add("equipment.exceed", None)?;
        }
        Ok(())
    }
}

// Check the whole resulting garage, including retained fields on a switch.
pub(super) fn validate(p: &Profile, t: &Tuning) -> Result<()> {
    let e = &p.equipment;
    if let Some(codes) = &e.factory_abilities {
        let mut seen = BTreeSet::new();
        if codes.len() > t.sockets
            || codes
                .iter()
                .any(|n| !seen.insert(n / 100) || !allowed(&t.tunes, n / 100, n % 100))
        {
            return Err(invalid());
        }
    }
    if let Some(parts) = &e.xun_parts {
        for (key, value) in json!(parts).as_object().unwrap() {
            if value.is_null() {
                continue;
            }
            let slot = t
                .parts
                .get(key.as_str())
                .filter(|s| !s.locked)
                .ok_or_else(|| invalid_part(key))?;
            if !slot.options.iter().any(|part| value == part.id) {
                return Err(invalid_part(key));
            }
        }
    }
    if let Some(prog) = &e.xun_progression {
        let mut seen = BTreeSet::new();
        let value = json!(prog);
        let skills: Vec<Skill> =
            serde_json::from_value(value["skills"].clone()).map_err(|_| invalid())?;
        if t.budgets.len() < 2
            || skills.iter().any(|s| {
                if s.id == 0 && s.points == 0 {
                    return false;
                }
                !seen.insert(s.id) || !s.available(t)
            })
        {
            return Err(invalid());
        }
        tune::compile_progression(
            t,
            prog.level.into(),
            value["skills"].as_array().unwrap().clone(),
            value["research"].as_u64(),
        )
        .map_err(|_| invalid())?;
    }
    if p.stock_exceed && t.stock_exceed.is_none() {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn verify(
    pack: &mut RacePack,
    kart: &str,
    row: u16,
    p: &Profile,
    t: &Tuning,
) -> Result<()> {
    validate(p, t)?;
    use crate::EquipmentSlot::*;
    let e = &p.equipment;
    let equipment = pack.equipment_catalog().map_err(catalog::invalid_pack)?;
    for (slot, choice) in [
        (RidColor, &e.rid_color_id),
        (SpecialKit, &e.special_kit_id),
        (RpLucciBonus, &e.rp_lucci_bonus_id),
        (Plate, &e.plate_id),
        (Color, &e.color_id),
        (Decal, &e.decal_id),
        (SkidMark, &e.skid_mark_id),
        (Exhaust, &e.parts_booster_effect12_id),
        (TailLight, &e.parts_tail_lamp_id),
        (TailLight, &e.parts_tail_lamp12_id),
        (Wrap, &e.parts_coating_id),
        (Wrap, &e.parts_coating12_id),
    ] {
        if let Some(item) = choice {
            if t.locked_cosmetics.contains(&slot) {
                return Err(invalid());
            }
            let selected = equipment
                .select(slot, item, f64::from(t.grade.unwrap_or_default()), kart)
                .map_err(|_| invalid())?;
            // Paired cosmetic fields represent separate generation-specific tags.
            if matches!(slot, Wrap | TailLight) {
                let modern = match slot {
                    Wrap => e.parts_coating12_id.is_some(),
                    _ => e.parts_tail_lamp12_id.is_some(),
                };
                if selected.tag != slot.categories()[usize::from(modern)].0 {
                    return Err(invalid());
                }
            }
        }
    }
    let mut build = p.equipment.clone();
    build.kart_item_id = Some(row);
    pack.validate_garage(kart, build).map_err(|_| invalid())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    schema: String,
    profile: Value,
    kart_id: String,
    kart_item_id: u16,
    changes: Value,
}

pub(super) fn execute(
    source: catalog::Pack,
    input: &Path,
    source_profile: super::ProfileSource,
) -> Result<Value> {
    let bytes = files::input(input, "--input", None)?;
    let req: Request = documents::strict_json(&bytes, "--input").map_err(|mut error| {
        error.message = "Expected openkart.tune-compile/1 JSON with schema, profile, kartId, kartItemId and changes. See openkart schema --command api.tune.compile".into();
        error
    })?;
    let bad = || documents::invalid("--input");
    if req.schema != "openkart.tune-compile/1"
        || req
            .changes
            .get("resetPerformance")
            .is_some_and(|v| v != true || req.changes.as_object().is_none_or(|o| o.len() != 1))
        || !req
            .changes
            .as_object()
            .is_some_and(|m| !m.is_empty() && m.values().all(|v| !v.is_null()))
    {
        return Err(bad());
    }
    for key in ["tunes", "skills"] {
        if req.changes[key]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| !v.is_object()))
        {
            return Err(bad());
        }
    }
    let intent: Intent = serde_json::from_value(req.changes).map_err(|_| bad())?;
    let mut before = documents::profile(req.profile.to_string().as_bytes(), "--input")?;
    let (mut pack, cat) = source.open()?;
    let same = files::cars::model(&cat, &before).as_ref() == Some(&req.kart_id);
    let unbound = before.kart.is_none() && before.equipment.kart_item_id.is_none();
    let explicit = source_profile.profile.is_some() || source_profile.config_path.is_some();
    let path = if explicit || !same {
        match source_profile.resolve() {
            Ok(path) => Some(path),
            Err(e) if unbound && !explicit && e.code == "not_found" => None,
            Err(e) => return Err(e),
        }
    } else {
        None
    };
    let mut garage = if let Some(path) = path {
        let bytes = files::input(&path, "--profile", None)?;
        let garage = files::cars::Snapshot::open(&path)?;
        if garage.resolve(documents::profile(&bytes, "--profile")?)? != before {
            return Err(Failure::new(
                5,
                "stale_revision",
                "Read the profile again before compiling",
                Some("--profile"),
            ));
        }
        garage
    } else {
        files::cars::Snapshot::default()
    };
    garage.bind(&mut before, &cat)?;
    garage.bind_target(&cat, &req.kart_id)?;
    let base = garage.target(&before, &req.kart_id)?;
    let t = catalog::tuning(&mut pack, &cat, &req.kart_id, req.kart_item_id)?;
    let mut patch = Patch::default();
    intent.apply(&base, &t, &mut patch)?;
    if patch.empty() {
        return Err(bad());
    }
    patch.vehicle(&req.kart_id, Some(req.kart_item_id))?;
    let (doc, after, _) = patch.finish_selected(&before, Some(&garage))?;
    verify(&mut pack, &req.kart_id, req.kart_item_id, &after, &t)?;
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use openkart_runtime::host::tuning::{Part, Slot};
    fn ability(id: u16) -> Ability {
        Ability {
            id,
            key: "fictional".into(),
            title: None,
            tiers: BTreeMap::from([(2, 0.)]),
        }
    }
    fn fixture() -> Tuning {
        Tuning {
            tunes: vec![ability(2)],
            sockets: 1,
            skills: vec![ability(5)],
            budgets: vec![0, 1, 2],
            parts: BTreeMap::from([(
                "wheel",
                Slot {
                    locked: true,
                    stock: None,
                    options: vec![Part {
                        id: 7,
                        tier: 2,
                        rarity: 1,
                        title: None,
                        value: 0.,
                    }],
                },
            )]),
            ..Default::default()
        }
    }
    fn run(t: &Tuning, input: Value) -> Result<Value> {
        let before = Profile::default();
        let mut patch = Patch::default();
        patch.vehicle("paper-model", Some(23))?;
        let intent: Intent = serde_json::from_value(input).unwrap();
        intent.apply(&before, t, &mut patch)?;
        let (doc, after) = patch.finish(&before)?;
        validate(&after, t)?;
        Ok(doc)
    }
    #[test]
    fn zero_point_skill_still_requires_a_known_unique_unlocked_id() {
        let t = fixture();
        let skill = json!({"id":5,"points":0});
        let doc = run(&t, json!({"level":1,"research":2,"skills":[skill]})).unwrap();
        let selection = &doc["set"]["equipment.xunProgression"];
        assert_eq!(selection["skills"][0], skill);
        let mut equipment: crate::RaceEquipmentSelection =
            serde_json::from_value(json!({"xunProgression":selection})).unwrap();
        for level in ["1", "max"] {
            let args = crate::RunArgs {
                level: Some(level.into()),
                ..Default::default()
            };
            super::super::race_tuning(&args, &t, &mut equipment).unwrap();
            let after = json!(equipment.xun_progression);
            assert_eq!(after["level"], if level == "max" { 2 } else { 1 });
            assert_eq!(after["research"], 2);
            assert_eq!(after["skills"], selection["skills"]);
        }
        for changes in [
            json!({"level":1,"research":1,"skills":[skill]}),
            json!({"level":1,"research":2,"skills":[skill,skill]}),
            json!({"level":1,"research":2,"skills":[{"id":6,"points":0}]}),
            json!({"level":1,"research":2,"skills":[{"id":5,"points":1}]}),
            json!({"tunes":[{"id":2,"tier":0}]}),
        ] {
            assert!(run(&t, changes).is_err());
        }
    }

    #[test]
    fn typed_patch_enforces_locks_sockets_and_budget() {
        let mut t = fixture();
        for changes in [
            json!({"parts":{"wheel":7}}),
            json!({"tunes":[{"id":2,"tier":2},{"id":2,"tier":2}]}),
            json!({"tunes":[{"id":2,"tier":1}]}),
            json!({"level":1,"skills":[{"id":5,"points":2}]}),
            json!({"level":2,"research":1,"skills":[{"id":5,"points":2}]}),
            json!({"level":2,"skills":[{"id":1,"points":2}]}),
        ] {
            assert!(run(&t, changes).is_err());
        }
        assert!(run(&t, json!({"parts":{"wheel":7}}))
            .unwrap_err()
            .message
            .contains("wheel"));
        t.parts.get_mut("wheel").unwrap().locked = false;
        let doc=run(&t,json!({"level":2,"skills":[{"id":5,"points":2}],"tunes":[{"id":2,"tier":2}],"parts":{"wheel":7}})).unwrap();
        assert_eq!(doc["set"]["equipment.xunParts"]["wheel"], 7);
        assert_eq!(doc["set"]["equipment.xunProgression"]["level"], 2);
        assert_eq!(doc["set"]["equipment.factoryAbilities"], json!([202]));
    }
}
