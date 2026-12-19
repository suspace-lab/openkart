use super::bootstrap::{load_kart_parameter_tree, table_attr};
use super::race_equipment::{item_table, row_in, ItemRow};
use crate::{assets::Client, discovery, AssetEntry, Region};
use openkart_resources::equipment::{EquipmentItem, RaceEquipmentSelection};
use openkart_resources::{vehicle, AssetGraph};
use serde_json::Value;
use std::{collections::BTreeSet, path::Path};

#[derive(Debug, Clone, Copy)]
pub enum CosmeticSlot {
    SkidMark,
    Exhaust,
    TailLight,
    Wrap,
}

impl CosmeticSlot {
    fn categories(self) -> &'static [(&'static str, &'static str, u8)] {
        // ItemTable tag, localized shop category, and catalog engine grade.
        match self {
            Self::SkidMark => &[("skidMark", "27", 0)],
            Self::Exhaust => &[("partsBoosterEffect12", "78", 9)],
            Self::TailLight => &[("partsTailLamp", "69", 8), ("partsTailLamp12", "77", 9)],
            Self::Wrap => &[("partsCoating", "68", 8), ("partsCoating12", "76", 9)],
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::SkidMark => "skid mark",
            Self::Exhaust => "exhaust",
            Self::TailLight => "tail light",
            Self::Wrap => "wrap",
        }
    }
}

/// IDs for categories shared by two generations are qualified with the ItemTable tag.
pub fn list_cosmetics(
    directory: &Path,
    region: Region,
    slot: CosmeticSlot,
) -> Result<Vec<AssetEntry>, String> {
    let mut client = Client::open_with_region(directory, region)?;
    let catalog = CosmeticCatalog::load(&mut client)?;
    Ok(catalog
        .items(slot)?
        .into_iter()
        .map(|item| AssetEntry {
            id: item.key(slot),
            name: item.title.or(item.internal),
        })
        .collect())
}

struct CosmeticCatalog {
    base: Value,
    local: Value,
    titles: std::collections::HashMap<(String, String), String>,
}

struct Item<'a> {
    id: u16,
    tag: &'static str,
    grade: u8,
    row: ItemRow<'a>,
    title: Option<String>,
    internal: Option<String>,
}

impl Item<'_> {
    fn key(&self, slot: CosmeticSlot) -> String {
        if slot.categories().len() == 1 {
            self.id.to_string()
        } else {
            format!("{}:{}", self.tag, self.id)
        }
    }

    fn matches(&self, slot: CosmeticSlot, selector: &EquipmentItem) -> bool {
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

impl CosmeticCatalog {
    fn load(client: &mut Client<'_>) -> Result<Self, String> {
        let locales = discovery::region_order(client.region(), client.region_override().is_some());
        Ok(Self {
            base: item_table(client, false)?.ok_or("pack has no ItemTable for cosmetics")?,
            local: item_table(client, true)?.unwrap_or(Value::Null),
            titles: discovery::load_item_names(client, &locales),
        })
    }

    fn items(&self, slot: CosmeticSlot) -> Result<Vec<Item<'_>>, String> {
        let mut items = Vec::new();
        for &(tag, category, grade) in slot.categories() {
            let ids: BTreeSet<u16> = [&self.base, &self.local]
                .into_iter()
                .flat_map(|table| table["children"].as_array().into_iter().flatten())
                .filter(|row| row["name"] == tag)
                .filter_map(|row| table_attr(row, "id")?.parse().ok())
                .filter(|&id| id > 0)
                .collect();
            for id in ids {
                let row = ItemRow {
                    base: row_in(&self.base, tag, id)?,
                    localized: row_in(&self.local, tag, id)?,
                };
                let internal = row.attr("name").map(str::to_owned);
                items.push(Item {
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
        Ok(items)
    }

    fn select(
        &self,
        slot: CosmeticSlot,
        selector: &EquipmentItem,
        grade: f64,
        kart: &str,
    ) -> Result<Item<'_>, String> {
        let mut found = false;
        let mut compatible = Vec::new();
        for item in self
            .items(slot)?
            .into_iter()
            .filter(|item| item.matches(slot, selector))
        {
            found = true;
            if item.grade == 0 || f64::from(item.grade) == grade {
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

#[derive(Debug, Default)]
pub(crate) struct RaceCosmetics {
    pub skid_mark: Option<String>,
    pub exhaust: Option<String>,
    pub tail_light: Option<String>,
    pub wrap: Option<u8>,
}

pub(crate) fn resolve(
    client: &mut Client<'_>,
    kart_dir: &str,
    kart_graph: &AssetGraph,
    selection: &RaceEquipmentSelection,
    grade: f64,
) -> Result<RaceCosmetics, String> {
    if !selection.has_cosmetics() {
        return Ok(RaceCosmetics::default());
    }
    let catalog = CosmeticCatalog::load(client)?;
    let tree = load_kart_parameter_tree(client, kart_dir)?;
    let visual = vehicle::presentation(&tree)?;
    let attachments = openkart_resources::skid_metadata::actor_attachments(kart_graph)?;
    let has_mount = |index: usize| {
        visual["attachments"][index].as_str().is_some_and(|name| {
            !name.is_empty() && attachments.nodes_by_name().any(|(node, _)| node == name)
        })
    };
    let locked = |key| matches!(table_attr(&tree["body"], key), Some("true" | "1"));
    let choose = |slot, selector: &Option<EquipmentItem>| {
        selector
            .as_ref()
            .map(|value| catalog.select(slot, value, grade, kart_dir))
            .transpose()
    };
    let incompatible = |slot: CosmeticSlot, reason| {
        format!("{} is incompatible with {kart_dir}: {reason}", slot.label())
    };
    let resource = |item: Item<'_>| {
        item.internal
            .filter(|name| {
                !name.is_empty()
                    && name
                        .chars()
                        .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-'))
            })
            .ok_or_else(|| format!("{}:{} has no valid resource identity", item.tag, item.id))
    };
    let mut skid_mark = choose(CosmeticSlot::SkidMark, &selection.skid_mark_id)?
        .map(resource)
        .transpose()?;
    if let Some(name) = skid_mark.as_ref() {
        if attachments.skid_geometry().is_none() {
            return Err(incompatible(
                CosmeticSlot::SkidMark,
                "no authored rear-wheel geometry",
            ));
        }
        let mut sources = 0;
        for path in openkart_renderer::race_vehicle::skid_mark_texture(Some(name))?.paths {
            sources += usize::from(client.find_exact(&path)?.is_some());
        }
        if sources == 0 {
            eprintln!(
                "openkart: warning: skid mark {name} has no texture; using the stock skid mark"
            );
            skid_mark = None;
        } else if sources > 1 {
            return Err(format!("skid mark {name} has multiple texture sources"));
        }
    }
    let mut exhaust = choose(CosmeticSlot::Exhaust, &selection.parts_booster_effect12_id)?
        .map(|item| {
            if locked("PartsBoosterEffectLock")
                || visual["defaultExceedType"].as_f64().unwrap_or(0.) <= 0.
            {
                return Err(incompatible(
                    CosmeticSlot::Exhaust,
                    "booster-effect slot is locked",
                ));
            }
            if !(0..8).any(|i| {
                has_mount(i)
                    && visual["boosterTypes"][i]
                        .as_str()
                        .is_some_and(|kind| kind.starts_with("12main2"))
            }) {
                return Err(incompatible(
                    CosmeticSlot::Exhaust,
                    "no authored Xun main2 nozzle",
                ));
            }
            resource(item)
        })
        .transpose()?;
    if let Some(name) = exhaust.as_ref() {
        let path = format!("effect/booster/{name}/booster.1s");
        if client.find_exact(&path)?.is_none() {
            eprintln!(
                "openkart: warning: missing exhaust scene {path}; using stock booster effects"
            );
            exhaust = None;
        }
    }
    let tail_light = choose(CosmeticSlot::TailLight, &selection.parts_tail_lamp_id)?
        .map(|item| {
            let short_trail = visual["shortTrailTailLampSize"].as_f64().unwrap_or(0.) > 0.
                && visual["shortTrailAttachmentSlots"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_u64)
                    .any(|index| has_mount(index as usize));
            let main_lamps = visual["tailLampSize"].as_f64().unwrap_or(0.) > 0.
                && (has_mount(14) || has_mount(15));
            if locked("PartsTailLampLock") || !(main_lamps || short_trail) {
                return Err(incompatible(
                    CosmeticSlot::TailLight,
                    "no unlocked tail-lamp attachment",
                ));
            }
            let color = item.row.attr("color").unwrap_or_default();
            let bytes: Vec<_> = color
                .split_whitespace()
                .map(str::parse::<u8>)
                .collect::<Result<_, _>>()
                .map_err(|_| format!("{}:{} has invalid ARGB color", item.tag, item.id))?;
            if bytes.len() != 4 {
                return Err(format!("{}:{} has invalid ARGB color", item.tag, item.id));
            }
            Ok(color.split_whitespace().collect::<Vec<_>>().join(" "))
        })
        .transpose()?;
    let mut wrap = choose(CosmeticSlot::Wrap, &selection.parts_coating_id)?
        .map(|item| {
            if locked("PartsCoatingLock")
                || !matches!(
                    visual["envMapSource"].as_str(),
                    Some("false" | "true" | "1")
                )
            {
                return Err(incompatible(
                    CosmeticSlot::Wrap,
                    "coating slot is locked or uses a special EnvMap",
                ));
            }
            let index = item
                .row
                .attr("resIdx")
                .unwrap_or("0")
                .parse::<u16>()
                .map_err(|_| format!("{}:{} has invalid resIdx", item.tag, item.id))?
                as u8;
            if matches!(index, 0 | 255) {
                return Err(format!(
                    "{}:{} uses unsupported coating resource index {index}",
                    item.tag, item.id
                ));
            }
            Ok(index)
        })
        .transpose()?;
    if let Some(index) = wrap {
        let path = format!("effect/envMap/env{index}.png");
        if client.find_exact(&path)?.is_none() {
            eprintln!("openkart: warning: missing coating texture {path}; using the stock finish");
            wrap = None;
        }
    }
    Ok(RaceCosmetics {
        skid_mark,
        exhaust,
        tail_light,
        wrap,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pack_selectors_distinguish_compatible_category_and_missing_item() {
        let row = |tag, id, color| {
            json!({"name":tag,"attributes":[
                {"name":"id","value":id},{"name":"color","value":color}
            ]})
        };
        let catalog = CosmeticCatalog {
            base: json!({"children":[row("partsTailLamp", "2", "255 255 255 255"),
                row("partsTailLamp12", "2", "255 240 240 240")]}),
            local: Value::Null,
            titles: [(("77".into(), "2".into()), "迅 白色车灯部件".into())].into(),
        };
        let select = |name: &str, grade| {
            catalog.select(
                CosmeticSlot::TailLight,
                &EquipmentItem::Name(name.into()),
                grade,
                "whiteKnightXUN",
            )
        };
        assert_eq!(
            select("迅 白色车灯部件", 9.).unwrap().row.attr("color"),
            Some("255 240 240 240")
        );
        assert_eq!(select("2", 8.).unwrap().tag, "partsTailLamp");
        assert!(select("partsTailLamp:2", 9.)
            .err()
            .unwrap()
            .contains("incompatible"));
        assert!(select("9", 9.)
            .err()
            .unwrap()
            .contains("unknown tail light"));
    }
}
