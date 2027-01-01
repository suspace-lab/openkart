//! The cabin owns rider gear, including paint and skid marks. Keep the full
//! slot list to decode older race presets containing vehicle cosmetics.
use super::{ask, call, text, ui, Menu};
use crate::{
    EquipmentItem,
    EquipmentSlot::{self, *},
    RaceEquipmentSelection,
};
use std::collections::BTreeMap;

const SLOTS: &[EquipmentSlot] = &[
    SkidMark,
    Goggle,
    HeadBand,
    HeadPhone,
    HandGearL,
    Balloon,
    Aura,
    Uniform,
    Pet,
    FlyingPet,
    Plate,
    Decal,
    Color,
    Exhaust,
    TailLight,
    Wrap,
    RidColor,
    SpecialKit,
    RpLucciBonus,
];

const RIDER: &[EquipmentSlot] = &[
    SkidMark,
    Goggle,
    HeadBand,
    HeadPhone,
    HandGearL,
    Balloon,
    Aura,
    Uniform,
    Pet,
    FlyingPet,
    Color,
    RidColor,
    SpecialKit,
    RpLucciBonus,
];

#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Gear(BTreeMap<String, EquipmentItem>);

impl std::str::FromStr for Gear {
    type Err = String;
    fn from_str(input: &str) -> Result<Self, String> {
        let gear: Self = serde_json::from_str(input).map_err(|e| e.to_string())?;
        gear.selection()?;
        Ok(gear)
    }
}

fn label(item: &EquipmentItem) -> String {
    match item {
        EquipmentItem::Id(id) => id.to_string(),
        EquipmentItem::Name(name) => name.chars().filter(|c| !c.is_control()).collect(),
    }
}

impl Gear {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub(crate) fn has_pet(&self) -> bool {
        self.0.contains_key("pet") || self.0.contains_key("flyingPet")
    }

    pub(crate) fn selection(&self) -> Result<RaceEquipmentSelection, String> {
        let mut fields = serde_json::Map::new();
        for slot in SLOTS {
            let mut used = false;
            for &(tag, _, _) in slot.categories() {
                if let Some(id) = self.0.get(tag) {
                    if used {
                        return Err(format!("Duplicate slot: {}", slot.label()));
                    }
                    used = true;
                    fields.insert(format!("{tag}Id"), serde_json::json!(id));
                }
            }
        }
        if fields.len() != self.0.len() {
            return Err(text("invalid").into());
        }
        serde_json::from_value(fields.into()).map_err(|e| e.to_string())
    }

    fn replace(&mut self, slot: EquipmentSlot, value: Option<&str>) -> Result<(), String> {
        let categories = slot.categories();
        let item = value
            .map(|raw| {
                let (tag, id) = raw.split_once(':').unwrap_or((categories[0].0, raw));
                if !categories.iter().any(|c| c.0 == tag) {
                    return Err(text("invalid"));
                }
                Ok((
                    tag.to_owned(),
                    id.parse::<u16>().map_err(|_| text("invalid"))?,
                ))
            })
            .transpose()?;
        for &(tag, _, _) in categories {
            self.0.remove(tag);
        }
        if let Some((tag, id)) = item {
            self.0.insert(tag, EquipmentItem::Id(id));
        }
        Ok(())
    }

    pub(super) fn equipped_count(eq: &serde_json::Value) -> usize {
        let gear = Self::equipped(eq);
        RIDER
            .iter()
            .filter(|slot| slot.categories().iter().any(|c| gear.0.contains_key(c.0)))
            .count()
    }

    pub(super) fn equipped(eq: &serde_json::Value) -> Self {
        let mut gear = Self::default();
        for slot in RIDER {
            for &(tag, _, _) in slot.categories() {
                if let Ok(item) = serde_json::from_value(eq[format!("{tag}Id")].clone()) {
                    gear.0.insert(tag.into(), item);
                }
            }
        }
        gear
    }

    fn persist(
        &self,
        menu: &mut Menu,
        previous: &Self,
        rider: &super::race::Race,
        revision: &mut Option<String>,
    ) -> Result<(), String> {
        if previous == self {
            return Ok(());
        }
        if let Some(path) = menu.profile.clone() {
            // A removal needs no catalog lookup. In particular an item missing
            // from the current pack must not prevent its own removal.
            let mut added = self.clone();
            added
                .0
                .retain(|key, value| previous.0.get(key) != Some(value));
            if !added.is_empty() {
                rider.apply_gear(menu, added)?;
            }
            let rev = revision.as_mut().ok_or("Missing profile revision")?;
            *rev = self.write(&path, previous, rev)?;
        } else {
            rider.apply_gear(menu, self.clone())?;
            if let Some(path) = &menu.profile {
                *revision = Some(super::account::read(path)?.revision);
            }
        }
        Ok(())
    }

    pub(super) fn edit(
        &mut self,
        menu: &mut Menu,
        rider: &super::race::Race,
        mut revision: Option<String>,
    ) -> Result<(), String> {
        if ui::active() {
            let mut pos = ui::Position::default();
            for slot in RIDER {
                if slot.categories().iter().any(|c| self.0.contains_key(c.0)) {
                    let _ = menu.equipment_browser(slot.categories()[0].0);
                }
            }
            loop {
                let previous = self.clone();
                let mut rows: Vec<_> = RIDER
                    .iter()
                    .enumerate()
                    .map(|(i, slot)| {
                        let key = slot.categories()[0].0;
                        let mut row = ui::Entry::action(&(i + 1).to_string(), key);
                        for &(tag, _, _) in slot.categories() {
                            if let Some(id) = self.0.get(tag) {
                                let id = label(id);
                                let id = if slot.categories().len() > 1 {
                                    format!("{tag}:{id}")
                                } else {
                                    id.to_string()
                                };
                                let catalogs = menu.catalogs.borrow();
                                let name =
                                    catalogs.get(key).and_then(|c| c.label(&id)).unwrap_or(&id);
                                row.name.push_str(&format!("  {name}"));
                            }
                        }
                        row
                    })
                    .collect();
                rows.push(ui::Entry::action("0", "gear_clear"));
                rows.push(ui::Entry::action("b", "back"));
                let ui::Answer::Pick(i) = ui::choose(
                    text("gear"),
                    text("profile_auto"),
                    &rows,
                    ui::Page::Menu,
                    &mut pos,
                )
                .map_err(|e| e.to_string())?
                else {
                    return Ok(());
                };
                if let Some(&slot) = RIDER.get(i) {
                    let key = slot.categories()[0].0;
                    let selected = menu.equipment_browser(key)?.pick(key)?;
                    if let Some(id) = selected {
                        self.replace(slot, (!id.is_empty()).then_some(id.as_str()))?;
                    }
                } else if i == RIDER.len() {
                    if ui::menu(
                        "gear",
                        text("gear_reset"),
                        &[("n", "back"), ("y", "garage_yes")],
                        &mut ui::Position::default(),
                    )? == "y"
                    {
                        self.0.clear();
                    }
                } else {
                    return Ok(());
                }
                self.persist(menu, &previous, rider, &mut revision)?;
            }
        }
        loop {
            for (i, slot) in RIDER.iter().enumerate() {
                let selected = slot
                    .categories()
                    .iter()
                    .find_map(|&(tag, _, _)| {
                        self.0.get(tag).map(|id| format!("  {tag}:{}", label(id)))
                    })
                    .unwrap_or_default();
                eprintln!("{:>2}. {}{selected}", i + 1, text(slot.categories()[0].0));
            }
            let previous = self.clone();
            let input = ask("gear_prompt", "")?;
            match input.as_str() {
                "q" | "b" => return Ok(()),
                "0" => {
                    if ask("gear_reset", "n")? == "y" {
                        self.0.clear();
                        self.persist(menu, &previous, rider, &mut revision)?;
                    }
                    continue;
                }
                _ => {}
            }
            let Some(slot) = input
                .strip_prefix('-')
                .unwrap_or(&input)
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .and_then(|i| RIDER.get(i))
                .copied()
            else {
                eprintln!("{}", text("invalid"));
                continue;
            };
            if input.starts_with('-') {
                self.replace(slot, None)?;
            } else if let Some(id) =
                menu.catalog_choice("equipment", Some(slot.categories()[0].0))?
            {
                self.replace(slot, Some(&id))?;
            }
            self.persist(menu, &previous, rider, &mut revision)?;
        }
    }

    pub(super) fn show(selection: &RaceEquipmentSelection) -> Result<(), String> {
        let fields = serde_json::to_value(selection).map_err(|e| e.to_string())?;
        for slot in SLOTS {
            for &(tag, _, _) in slot.categories() {
                if let Some(value) = fields.get(format!("{tag}Id")) {
                    eprintln!("{}  {tag}:{value}", text(slot.categories()[0].0));
                }
            }
        }
        Ok(())
    }

    fn write(
        &self,
        path: &std::path::Path,
        previous: &Self,
        revision: &str,
    ) -> Result<String, String> {
        let mut cmd = call::cli(None, &["profile", "edit", "--json", "--profile"])?;
        cmd.arg(path).args(["--if-revision", revision]);
        for slot in RIDER {
            let categories = slot.categories();
            if !categories
                .iter()
                .any(|c| self.0.get(c.0) != previous.0.get(c.0))
            {
                continue;
            }
            for &(tag, _, _) in categories {
                if let Some(id) = self.0.get(tag) {
                    cmd.arg("--set")
                        .arg(format!("equipment.{tag}Id={}", serde_json::json!(id)));
                } else {
                    cmd.arg("--unset").arg(format!("equipment.{tag}Id"));
                }
            }
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Written {
            result_revision: String,
        }
        let written: Written = call::json(&mut cmd)?;
        if !ui::active() {
            eprintln!("{}", text("gear_saved"));
        }
        Ok(written.result_revision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EquipmentItem;

    #[test]
    fn named_gear_survives_other_slot_changes() {
        let mut gear = Gear::equipped(&serde_json::json!({"goggleId":"258","petId":"old pet"}));
        assert_eq!(
            gear.selection().unwrap().goggle_id,
            Some(EquipmentItem::Name("258".into()))
        );
        gear.replace(Goggle, Some("1")).unwrap();
        let saved: Gear = serde_json::to_string(&gear).unwrap().parse().unwrap();
        assert_eq!(
            saved.selection().unwrap().pet_id,
            Some(EquipmentItem::Name("old pet".into()))
        );
        gear.replace(Pet, None).unwrap();
        assert_eq!(gear.selection().unwrap().pet_id, None);
    }

    #[test]
    fn every_menu_category_maps_to_a_race_field() {
        let mut gear = Gear::default();
        for &slot in SLOTS {
            assert!(!text(slot.categories()[0].0).is_empty());
            for &(tag, _, _) in slot.categories() {
                gear.replace(slot, Some(&format!("{tag}:7"))).unwrap();
                let selection = serde_json::to_value(gear.selection().unwrap()).unwrap();
                assert_eq!(selection[format!("{tag}Id")], 7);
            }
        }
        assert_eq!(gear.0.len(), SLOTS.len());
        let saved: Gear = serde_json::to_string(&gear).unwrap().parse().unwrap();
        assert_eq!(saved, gear);
        let e = saved.selection().unwrap();
        assert_eq!(e.parts_tail_lamp_id, None);
        assert_eq!(e.parts_tail_lamp12_id, Some(EquipmentItem::Id(7)));
        gear.replace(TailLight, None).unwrap();
        assert_eq!(gear.selection().unwrap().parts_tail_lamp12_id, None);
        assert!(gear.has_pet());
    }

    #[test]
    fn reject_unrelated_or_conflicting_equipment() {
        for json in [
            r#"{"kartItem":1}"#,
            r#"{"partsCoating":1,"partsCoating12":2}"#,
            r#"{"pet":65536}"#,
        ] {
            assert!(json.parse::<Gear>().is_err());
        }
        let mut gear = Gear::default();
        gear.replace(Goggle, Some("1")).unwrap();
        assert!(gear.replace(Goggle, Some("balloon:2")).is_err());
        assert_eq!(
            gear.selection().unwrap().goggle_id,
            Some(EquipmentItem::Id(1))
        );
    }
}
