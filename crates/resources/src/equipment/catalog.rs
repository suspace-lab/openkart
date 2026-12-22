//! Resolve pack-relative equipment IDs and names using the original ItemTable.
use super::EquipmentItem;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EquipmentSlot {
    SkidMark,
    Exhaust,
    TailLight,
    Wrap,
    Character,
    Color,
    Kart,
    Plate,
    Goggle,
    Balloon,
    HeadBand,
    HeadPhone,
    HandGearL,
    Uniform,
    Decal,
    Pet,
    Aura,
    SpecialKit,
    RidColor,
    RpLucciBonus,
    FlyingPet,
    PartsEngine,
    PartsHandle,
    PartsWheel,
    PartsBooster,
    PlantEngine,
    PlantHandle,
    PlantWheel,
    PlantBooster,
}

impl EquipmentSlot {
    pub const ALL: [Self; 29] = [
        Self::PlantEngine,
        Self::PlantHandle,
        Self::PlantWheel,
        Self::PlantBooster,
        Self::SkidMark,
        Self::Exhaust,
        Self::TailLight,
        Self::Wrap,
        Self::Character,
        Self::Color,
        Self::Kart,
        Self::Plate,
        Self::Goggle,
        Self::Balloon,
        Self::HeadBand,
        Self::HeadPhone,
        Self::HandGearL,
        Self::Uniform,
        Self::Decal,
        Self::Pet,
        Self::Aura,
        Self::SpecialKit,
        Self::RidColor,
        Self::RpLucciBonus,
        Self::FlyingPet,
        Self::PartsEngine,
        Self::PartsHandle,
        Self::PartsWheel,
        Self::PartsBooster,
    ];

    pub fn categories(self) -> &'static [(&'static str, &'static str, u8)] {
        // ItemTable tag, localized shop category, and catalog engine grade.
        match self {
            Self::PartsEngine => &[("partsEngine", "63", 0), ("partsEngine12", "72", 9)],
            Self::PartsHandle => &[("partsHandle", "64", 0), ("partsHandle12", "73", 9)],
            Self::PartsWheel => &[("partsWheel", "65", 0), ("partsWheel12", "74", 9)],
            Self::PartsBooster => &[("partsBooster", "66", 0), ("partsBooster12", "75", 9)],
            Self::Character => &[("character", "1", 0)],
            Self::Color => &[("color", "2", 0)],
            Self::Kart => &[("kart", "3", 0)],
            Self::Plate => &[("plate", "4", 0)],
            Self::Goggle => &[("goggle", "8", 0)],
            Self::Balloon => &[("balloon", "9", 0)],
            Self::HeadBand => &[("headBand", "11", 0)],
            Self::HeadPhone => &[("headPhone", "12", 0)],
            Self::HandGearL => &[("handGearL", "16", 0)],
            Self::Uniform => &[("uniform", "18", 0)],
            Self::Decal => &[("decal", "20", 0)],
            Self::Pet => &[("pet", "21", 0)],
            Self::Aura => &[("aura", "26", 0)],
            Self::SpecialKit => &[("specialKit", "30", 0)],
            Self::RidColor => &[("ridColor", "31", 0)],
            Self::RpLucciBonus => &[("rpLucciBonus", "32", 0)],
            Self::FlyingPet => &[("flyingPet", "52", 0)],
            Self::PlantEngine => &[("tuneEnginePatch", "43", 0)],
            Self::PlantHandle => &[("tuneHandle", "44", 0)],
            Self::PlantWheel => &[("tuneWheel", "45", 0)],
            Self::PlantBooster => &[("tuneSupportKit", "46", 0)],
            Self::SkidMark => &[("skidMark", "27", 0)],
            Self::Exhaust => &[("partsBoosterEffect12", "78", 9)],
            Self::TailLight => &[("partsTailLamp", "69", 8), ("partsTailLamp12", "77", 9)],
            Self::Wrap => &[("partsCoating", "68", 8), ("partsCoating12", "76", 9)],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PartsEngine => "partsEngine",
            Self::PartsHandle => "partsHandle",
            Self::PartsWheel => "partsWheel",
            Self::PartsBooster => "partsBooster",
            Self::Character => "character",
            Self::Color => "color",
            Self::Kart => "kart",
            Self::Plate => "plate",
            Self::Goggle => "goggle",
            Self::Balloon => "balloon",
            Self::HeadBand => "headBand",
            Self::HeadPhone => "headPhone",
            Self::HandGearL => "handGearL",
            Self::Uniform => "uniform",
            Self::Decal => "decal",
            Self::Pet => "pet",
            Self::Aura => "aura",
            Self::SpecialKit => "specialKit",
            Self::RidColor => "ridColor",
            Self::RpLucciBonus => "rpLucciBonus",
            Self::FlyingPet => "flyingPet",
            Self::PlantEngine => "tuneEnginePatch",
            Self::PlantHandle => "tuneHandle",
            Self::PlantWheel => "tuneWheel",
            Self::PlantBooster => "tuneSupportKit",
            Self::SkidMark => "skid mark",
            Self::Exhaust => "exhaust",
            Self::TailLight => "tail light",
            Self::Wrap => "wrap",
        }
    }
}

impl std::str::FromStr for EquipmentSlot {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|slot| {
                slot.label().eq_ignore_ascii_case(value)
                    || slot
                        .categories()
                        .iter()
                        .any(|(tag, _, _)| tag.eq_ignore_ascii_case(value))
            })
            .ok_or_else(|| format!("unknown ItemTable equipment category {value:?}"))
    }
}

pub struct EquipmentCatalog {
    base: Arc<Value>,
    local: Arc<Value>,
    titles: Arc<HashMap<(String, String), String>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EquipmentRow<'a> {
    pub id: u16,
    pub tag: &'static str,
    pub grade: u8,
    pub row: ItemRow<'a>,
    pub title: Option<String>,
    pub internal: Option<String>,
}

impl EquipmentRow<'_> {
    pub fn key(&self, slot: EquipmentSlot) -> String {
        if slot.categories().len() == 1 {
            self.id.to_string()
        } else {
            format!("{}:{}", self.tag, self.id)
        }
    }

    fn matches(&self, slot: EquipmentSlot, selector: &EquipmentItem) -> bool {
        match selector {
            EquipmentItem::Id(id) => *id == self.id,
            EquipmentItem::Name(name) => {
                let value = name.trim().to_lowercase();
                value.parse::<u16>().map_or_else(
                    |_| {
                        self.key(slot).eq_ignore_ascii_case(&value)
                            || [&self.internal, &self.title]
                                .into_iter()
                                .flatten()
                                .any(|name| name.to_lowercase() == value)
                    },
                    |id| id == self.id,
                )
            }
        }
    }
}

impl EquipmentCatalog {
    pub fn new(base: Value, local: Value, titles: HashMap<(String, String), String>) -> Self {
        Self::from_shared(Arc::new(base), Arc::new(local), titles)
    }

    pub fn from_shared(
        base: Arc<Value>,
        local: Arc<Value>,
        titles: HashMap<(String, String), String>,
    ) -> Self {
        Self::from_shared_titles(base, local, Arc::new(titles))
    }

    pub fn from_shared_titles(
        base: Arc<Value>,
        local: Arc<Value>,
        titles: Arc<HashMap<(String, String), String>>,
    ) -> Self {
        Self {
            base,
            local,
            titles,
        }
    }

    pub fn items(&self, slot: EquipmentSlot) -> Result<Vec<EquipmentRow<'_>>, String> {
        let (items, duplicates) = self.unique_items(slot);
        if let Some((tag, id)) = duplicates.first() {
            return Err(format!("ambiguous {tag} item {id}"));
        }
        Ok(items)
    }

    /// A bulk reader can report ambiguous keys without discarding unrelated
    /// rows. Never choose an arbitrary winner for a duplicate within a table.
    pub fn unique_items(
        &self,
        slot: EquipmentSlot,
    ) -> (Vec<EquipmentRow<'_>>, Vec<(&'static str, u16)>) {
        let mut items = Vec::new();
        let mut duplicates = Vec::new();
        for &(tag, category, grade) in slot.categories() {
            let mut ambiguous = std::collections::BTreeSet::new();
            let mut rows = BTreeMap::<u16, ItemRow<'_>>::new();
            for (table, localized) in [(&self.base, false), (&self.local, true)] {
                for row in table["children"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|row| row["name"] == tag)
                {
                    let Some(id) = table_attr(row, "id").and_then(|id| id.parse::<u16>().ok())
                    else {
                        continue;
                    };
                    if id == 0 && !matches!(slot, EquipmentSlot::Kart) {
                        continue;
                    }
                    let entry = rows.entry(id).or_insert(ItemRow {
                        base: None,
                        localized: None,
                    });
                    let target = if localized {
                        &mut entry.localized
                    } else {
                        &mut entry.base
                    };
                    if target.replace(row).is_some() && ambiguous.insert(id) {
                        duplicates.push((tag, id));
                    }
                }
            }
            for (id, row) in rows {
                if ambiguous.contains(&id) {
                    continue;
                }
                let internal = row.attr("name").map(str::to_owned);
                items.push(EquipmentRow {
                    id,
                    tag,
                    grade,
                    row,
                    internal,
                    title: self
                        .titles
                        .get(&(category.to_owned(), id.to_string()))
                        .cloned(),
                });
            }
        }
        (items, duplicates)
    }

    pub fn select(
        &self,
        slot: EquipmentSlot,
        selector: &EquipmentItem,
        grade: f64,
        kart: &str,
    ) -> Result<EquipmentRow<'_>, String> {
        self.select_matching(slot, selector, grade, kart, |item| {
            item.grade == 0 || f64::from(item.grade) == grade
        })
    }

    /// Choose a category authored for this exact generation, excluding generic rows.
    pub fn select_grade(
        &self,
        slot: EquipmentSlot,
        selector: &EquipmentItem,
        grade: u8,
        kart: &str,
    ) -> Result<EquipmentRow<'_>, String> {
        self.select_matching(slot, selector, f64::from(grade), kart, |item| {
            item.grade == grade
        })
    }

    fn select_matching(
        &self,
        slot: EquipmentSlot,
        selector: &EquipmentItem,
        grade: f64,
        kart: &str,
        compatible_grade: impl Fn(&EquipmentRow<'_>) -> bool,
    ) -> Result<EquipmentRow<'_>, String> {
        let mut found = false;
        let mut compatible = Vec::new();
        for item in self
            .items(slot)?
            .into_iter()
            .filter(|item| item.matches(slot, selector))
        {
            found = true;
            if compatible_grade(&item) {
                compatible.push(item);
            }
        }
        match compatible.len() {
            1 => Ok(compatible.remove(0)),
            0 if found => Err(format!(
                "{} {selector:?} is incompatible with kart {kart} (engine grade {grade})",
                slot.label()
            )),
            0 => Err(format!(
                "unknown {} {selector:?} in this pack",
                slot.label()
            )),
            _ => Err(format!(
                "ambiguous {} {selector:?}; use a listed item ID",
                slot.label()
            )),
        }
    }
}

#[derive(Serialize)]
pub struct ItemRow<'a> {
    pub base: Option<&'a Value>,
    pub localized: Option<&'a Value>,
}

impl<'a> ItemRow<'a> {
    pub fn attr(&self, name: &str) -> Option<&'a str> {
        let base = match (
            self.localized.and_then(|row| table_attr(row, "name")),
            self.base.and_then(|row| table_attr(row, "name")),
        ) {
            (Some(local), Some(base)) if !local.trim().eq_ignore_ascii_case(base.trim()) => None,
            _ => self.base,
        };
        self.localized
            .and_then(|row| table_attr(row, name))
            .or_else(|| base.and_then(|row| table_attr(row, name)))
    }
}

pub fn row_in<'a>(table: &'a Value, kind: &str, id: u16) -> Result<Option<&'a Value>, String> {
    let mut matches = table["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| {
            row["name"] == kind && table_attr(row, "id").and_then(|s| s.parse().ok()) == Some(id)
        });
    let first = matches.next();
    if matches.next().is_some() {
        return Err(format!("ambiguous {kind} item {id}"));
    }
    Ok(first)
}

fn table_attr<'a>(node: &'a Value, name: &str) -> Option<&'a str> {
    node["attributes"]
        .as_array()?
        .iter()
        .find(|attribute| attribute["name"].as_str() == Some(name))
        .and_then(|attribute| attribute["value"].as_str())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EquipmentQuery {
    base: Value,
    #[serde(default)]
    localized: Value,
    #[serde(default)]
    titles: Vec<EquipmentTitle>,
    category: String,
    item: Option<EquipmentItem>,
    engine_grade: Option<u8>,
    kart: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EquipmentTitle {
    category: u16,
    item_id: u16,
    name: String,
}

/// JSON bridge used by hosts that already own the pack's parsed ItemTable.
pub(crate) fn query(input: &Value) -> Result<Value, String> {
    let query: EquipmentQuery =
        serde_json::from_value(input.clone()).map_err(|error| error.to_string())?;
    let slot: EquipmentSlot = query.category.parse()?;
    let names = query
        .titles
        .into_iter()
        .map(|row| {
            (
                (row.category.to_string(), row.item_id.to_string()),
                row.name,
            )
        })
        .collect();
    let catalog = EquipmentCatalog::new(query.base, query.localized, names);
    if let Some(item) = query.item {
        let selected = catalog.select(
            slot,
            &item,
            query.engine_grade.unwrap_or_default().into(),
            query.kart.as_deref().unwrap_or("selected kart"),
        )?;
        serde_json::to_value(selected).map_err(|error| error.to_string())
    } else {
        serde_json::to_value(catalog.items(slot)?).map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod bulk_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn omit_only_ambiguous_keys_in_bulk_keep_legacy_strict() {
        let item = |id: &str| json!({"name":"plate","attributes":[{"name":"id","value":id}]});
        let catalog = EquipmentCatalog::new(
            json!({"children":[item("41"),item("41"),item("56")]}),
            json!({"children":[item("41"),item("56")]}),
            HashMap::new(),
        );
        let (rows, duplicates) = catalog.unique_items(EquipmentSlot::Plate);
        assert_eq!(duplicates, vec![("plate", 41)]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, 56);
        assert!(catalog.items(EquipmentSlot::Plate).is_err());
    }
}
