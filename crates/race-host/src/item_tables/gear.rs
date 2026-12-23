//! Rider bonuses use the same base and regional ItemTable rows as the vehicle.
//! Keep the effective chances in the race, independent of model and scene handles.
use super::{attr, number, probability, rows, BTreeMap, Value};

use openkart_resources::equipment::catalog::EquipmentRow;
use openkart_rules::race_items::{Accessories, Goggles, ItemRules};

pub(super) fn fraction(value: &str) -> Option<f32> {
    value
        .trim()
        .parse()
        .ok()
        .filter(|x| (0.0..=1.0).contains(x))
}

fn lens(previous: Goggles, trans: Option<&str>, time: Option<&str>) -> Goggles {
    Goggles {
        trans: trans.and_then(fraction).unwrap_or(previous.trans),
        cloud_time: time.and_then(fraction).unwrap_or(previous.cloud_time),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Rider {
    pub character: Option<u16>,
    pub gear: Accessories,
    pub balloon: Option<(u32, u32)>,
}

impl Rider {
    pub(crate) fn character(
        id: Option<u16>,
        row: Option<&EquipmentRow<'_>>,
    ) -> Result<Self, String> {
        let chance = |key| match row.and_then(|r| r.row.attr(key)) {
            None => Ok(0),
            Some(raw) => probability(raw).ok_or_else(|| format!("invalid character {key}")),
        };
        Ok(Self {
            character: id,
            gear: Accessories {
                lucci_ufo: chance("lucciUfo")?,
                lucci_mine: chance("lucciMine")?,
                lucci_force_zone: chance("lucciForceZone")?,
                ..Default::default()
            },
            balloon: None,
        })
    }
    pub(crate) fn equip(&mut self, item: &EquipmentRow<'_>) -> Result<(), String> {
        match item.tag {
            "pet" => {
                let defense = |key| {
                    item.row
                        .attr(key)
                        .map(|raw| {
                            probability(raw)
                                .ok_or_else(|| format!("invalid pet {key} for {}", item.id))
                        })
                        .transpose()
                };
                self.gear.pet_devil = Some(defense("devil")?.unwrap_or(0));
                self.gear.pet_rocket = defense("rocket")?;
                self.gear.pet_water_bomb = defense("waterBomb")?;
                self.gear.pet_snow_bomb = defense("snowBomb")?;
                self.gear.pet_water_fly = defense("waterfly")?;
            }
            "goggle" if item.id != 0 => {
                self.gear.goggles = Some(lens(
                    Default::default(),
                    item.row.attr("trans"),
                    item.row.attr("cloudTime"),
                ));
            }
            "headBand" => {
                self.gear.headband = item
                    .row
                    .attr("probability")
                    .and_then(probability)
                    .ok_or_else(|| {
                        format!("missing or invalid headband probability for {}", item.id)
                    })?
            }
            "balloon" => {
                let get = |key| {
                    item.row
                        .attr(key)
                        .and_then(|v| v.parse::<u32>().ok())
                        .ok_or_else(|| format!("missing or invalid balloon {key} for {}", item.id))
                };
                // P3563's ordinary balloons (including #1) omit the chance
                // override. Preserve the original 80% rule for those rows.
                let p = if item.row.attr("prob").is_none() {
                    80
                } else {
                    get("prob")?
                };
                if p > 100 {
                    return Err("invalid balloon probability".into());
                }
                self.balloon = Some((p, get("effect")?));
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct RiderTable {
    characters: BTreeMap<u16, Accessories>,
    bands: BTreeMap<u16, u32>,
    goggles: BTreeMap<u16, Goggles>,
}

impl RiderTable {
    pub(crate) fn merge(&mut self, table: &Value) {
        let id = |row: &Value| number(row, "id").and_then(|n| u16::try_from(n).ok());
        for r in rows(table, "character") {
            let Some(id) = id(r) else {
                continue;
            };
            let previous = self.character(Some(id));
            let chance = |name, old| attr(r, name).and_then(probability).unwrap_or(old);
            let gear = Accessories {
                lucci_ufo: chance("lucciUfo", previous.lucci_ufo),
                lucci_mine: chance("lucciMine", previous.lucci_mine),
                lucci_force_zone: chance("lucciForceZone", previous.lucci_force_zone),
                ..previous
            };
            if gear != Accessories::default() {
                self.characters.insert(id, gear);
            } else {
                self.characters.remove(&id);
            }
        }
        for r in rows(table, "goggle") {
            if let Some(id) = id(r).filter(|&i| i != 0) {
                let entry = self.goggles.entry(id).or_default();
                *entry = lens(*entry, attr(r, "trans"), attr(r, "cloudTime"));
            }
        }
        for r in rows(table, "headBand") {
            if let (Some(id), Some(p)) = (id(r), attr(r, "probability").and_then(probability)) {
                self.bands.insert(id, p);
            }
        }
    }

    pub(crate) fn opponent(&self, actor: &Value) -> Accessories {
        let id = |key| number(actor, key).and_then(|n| u16::try_from(n).ok());
        Accessories {
            goggles: id("goggleId").and_then(|id| self.goggles.get(&id)).copied(),
            ..self.resolve(id("characterId"), id("headBandId"))
        }
    }

    pub(crate) fn resolve(&self, character: Option<u16>, headband: Option<u16>) -> Accessories {
        Accessories {
            headband: headband
                .and_then(|i| self.bands.get(&i))
                .copied()
                .unwrap_or_default(),
            ..self.character(character)
        }
    }

    fn character(&self, id: Option<u16>) -> Accessories {
        id.and_then(|id| self.characters.get(&id))
            .copied()
            .unwrap_or_default()
    }
}

impl Rider {
    pub(crate) fn apply_to_slot(self, rules: &mut ItemRules, slot: usize) -> Result<(), String> {
        self.character.ok_or("missing character item identity")?;
        if self.balloon.is_some() && rules.balloon_lives.contains(&0) {
            return Err("missing balloon recovery timing".into());
        }
        rules.gear[slot] = self.gear;
        Ok(())
    }

    /// Fill only the shared seats. Opponents and independent seats keep their own gear.
    pub(crate) fn apply_to_grid(self, rules: &mut ItemRules, count: usize) -> Result<(), String> {
        self.apply_to_slot(rules, 0)?;
        rules.gear[..count].fill(self.gear);
        rules.balloon = self.balloon;
        Ok(())
    }
}
