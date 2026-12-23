//! Rider bonuses use the same base and regional ItemTable rows as the vehicle.
//! Keep the effective chances in the race, independent of model and scene handles.
use super::*;

use game::{Accessories, Goggles};
use openkart_resources::equipment::catalog::EquipmentRow;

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

// Both the story driver and the shared direct roster use the selected kart.
// A negative conversion probability does not remove the item's artwork.
#[cfg(feature = "desktop")]
pub(super) fn animal_icon(c: &mut Client<'_>, kart: u16) -> Result<Option<u16>, String> {
    let region = c.region().to_ascii_lowercase();
    for suffix in [format!("@{region}"), String::new()] {
        let path = format!("item/slot/animalBooster{suffix}.bml");
        let Some(file) = c.find_exact(&path)? else {
            continue;
        };
        let table = read_pack_document(&file.bytes)?;
        let icon = rows(&table, "animalBooster")
            .filter(|r| number(r, "kartId") == Some(kart.into()))
            .find_map(|r| number(r, "iconId").and_then(|n| u16::try_from(n).ok()));
        if icon.is_some() {
            return Ok(icon);
        }
    }
    Ok(None)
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
pub(super) struct Tables {
    characters: BTreeMap<u16, Accessories>,
    bands: BTreeMap<u16, u32>,
    goggles: BTreeMap<u16, Goggles>,
}

impl Tables {
    pub(super) fn merge(&mut self, table: &Value) {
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

    pub(super) fn opponent(&self, actor: &Value) -> Accessories {
        let id = |key| number(actor, key).and_then(|n| u16::try_from(n).ok());
        Accessories {
            goggles: id("goggleId").and_then(|id| self.goggles.get(&id)).copied(),
            ..self.resolve(id("characterId"), id("headBandId"))
        }
    }

    fn resolve(&self, character: Option<u16>, headband: Option<u16>) -> Accessories {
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

impl RaceItems {
    /// A direct race shares the prepared vehicle and outfit across the roster.
    /// A mission supplies separate opponent rows, leaving only the driver to fill.
    pub(crate) fn equip_slot(&mut self, rider: Rider, slot: usize) -> Result<(), String> {
        rider.character.ok_or("missing character item identity")?;
        if rider.balloon.is_some() && self.rules.balloon_lives.contains(&0) {
            return Err("missing balloon recovery timing".into());
        }
        self.rules.gear[slot] = rider.gear;
        Ok(())
    }
    pub(crate) fn equip(&mut self, rider: Rider, count: usize) -> Result<(), String> {
        self.equip_slot(rider, 0)?;
        self.rules.gear[..count].fill(rider.gear);
        let kart = self
            .rules
            .bonuses
            .get(&self.rules.karts[0])
            .and_then(|b| b.cloud_alpha)
            .unwrap_or(1.);
        let alpha = kart.min(rider.gear.goggles.map_or(1., |g| g.trans));
        self.media.cloud_alpha = (alpha < 1.).then_some(alpha);
        self.rules.balloon = rider.balloon;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "desktop")]
    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn animal_art_follows_kart_selection() -> Result<(), String> {
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
        let mut c = Client::open_with_region(data.as_ref(), Region::Cn)?;
        assert_eq!(animal_icon(&mut c, 243)?, Some(241));
        assert_eq!(animal_icon(&mut c, 112)?, Some(266));
        assert_eq!(animal_icon(&mut c, 0)?, None);
        for path in ["item/slot/animal241.png", "item/slot/animald241.png"] {
            assert!(c.find_exact(path)?.is_some());
        }
        Ok(())
    }

    #[test]
    fn rider_model_absence_preserves_defenses_hits_and_digest() -> Result<(), String> {
        use crate::{
            host::{cosmetics::resolve_rows, session::ItemParameters},
            EquipmentItem, RaceEquipmentSelection,
        };
        use openkart_resources::equipment::catalog::EquipmentCatalog;
        let row = |tag: &str, attrs: &[(&str, &str)]| json!({"name":tag,"attributes":attrs.iter().map(|(k,v)|json!({"name":k,"value":v})).collect::<Vec<_>>()});
        let table = json!({"children":[
            row("character",&[("id","4"),("name","pilot"),("lucciUfo","25")]),
            row("headBand",&[("id","5"),("name","band"),("probability","50")]),
            row("balloon",&[("id","6"),("name","orb"),("prob","100"),("effect","1")]),
            row("pet",&[("id","7"),("name","buddy")]),
        ]});
        let local = json!({"children":[row("pet",&[("id","7"),("devil","85,100"),("rocket","20,80"),("waterBomb","40"),("waterfly","0,80")]),row("headBand",&[("id","5"),("probability","100")])]});
        let selection = RaceEquipmentSelection {
            pet_id: Some(EquipmentItem::Id(7)),
            head_band_id: Some(EquipmentItem::Id(5)),
            balloon_id: Some(EquipmentItem::Id(6)),
            ..Default::default()
        };
        let catalog = EquipmentCatalog::new(table.clone(), local, Default::default());
        let play = |models: bool| -> Result<_, String> {
            let (rider, mounts) = resolve_rows(&catalog, "pilot", &selection, Some(4), |path| {
                Ok(models && path.starts_with("stuff/"))
            })?;
            assert_eq!(mounts.len(), if models { 2 } else { 0 });
            assert_eq!(rider.gear.pet_devil, Some(85));
            assert_eq!(rider.gear.pet_rocket, Some(20));
            assert_eq!(rider.gear.pet_water_bomb, Some(40));
            assert_eq!(rider.gear.pet_water_fly, Some(0));
            assert_eq!(rider.gear.headband, 100);
            assert_eq!(rider.gear.lucci_ufo, 25);
            assert_eq!(rider.balloon, Some((100, 1)));
            let mut bank = RaceItems {
                rules: ItemRules {
                    mode: Default::default(),
                    siren_resistance: true,
                    draws: Draws::list(&["ufo".into()]),
                    defs: Default::default(),
                    gear: vec![Default::default(); 2],
                    karts: vec![1; 2],
                    bonuses: Default::default(),
                    cubes: vec![],
                    cube_ms: 2000,
                    radius: 2.,
                    balloon: None,
                    balloon_lives: [1000; 2],
                },
                purpose: Purpose::Grid,
                pool: vec![],
                unresolved_rewards: Default::default(),
                target_radius: 0.,
                media: Default::default(),
                motion: Default::default(),
            };
            bank.equip(rider, 2)?;
            let parameters = ItemParameters::new(2., 3000., 3000.)?;
            let mut outcomes = vec![];
            for (item, phase) in [(Item::Ufo, "hit"), (Item::GuideRocket, "small")] {
                bank.rules.defs.insert(
                    item.name().into(),
                    Definition {
                        use_ms: 1504,
                        affect_ms: 2000,
                        small_ms: Some(1000),
                        duration: BTreeMap::from([("headband", 500)]),
                        ..Default::default()
                    },
                );
                bank.motion.0.insert(item.name().into(), Default::default());
                let cars = [0, 1].map(|slot| Racer {
                    slot,
                    team: None,
                    pos: [0., 0., slot as f64],
                    anchor: identity_mat4(),
                    distance: slot as f64,
                    active: true,
                    pressed: slot == 0,
                    held: false,
                    cancel: false,
                    parameters,
                    balloon: bank.rules.balloon,
                });
                let mut game = ItemState::new(2, 0, 77);
                game.cars[0].slot = Some(item);
                for (now, step) in [(0, 0), (1504, 94)] {
                    game.tick(&bank.rules, &cars, now, step, 0, |_, _| {
                        Err("unexpected route sample")
                    })?;
                }
                assert_eq!(game.casts[0].phase, phase);
                assert_eq!(game.events[0].outcome, game::Outcome::Hit);
                let hash = game.checksum(95)?;
                let snapshot = game.clone();
                game.history.events.clear();
                assert_eq!(hash, game.checksum(95)?);
                outcomes.push((snapshot, hash));
            }
            Ok((
                bank.item_digest(parameters, Default::default())?,
                bank.rules.gear,
                outcomes,
            ))
        };
        assert_eq!(play(true)?, play(false)?);
        for (index, column) in [(1, 2), (2, 3)] {
            let mut bad = table.clone();
            bad["children"][index]["attributes"]
                .as_array_mut()
                .unwrap()
                .remove(column);
            let catalog = EquipmentCatalog::new(bad, Value::Null, Default::default());
            assert!(resolve_rows(&catalog, "pilot", &selection, Some(4), |_| Ok(false)).is_err());
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn story_applies_selected_gear_without_overwriting_opponents() -> Result<(), String> {
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
        let (mut pack, _) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
        let mut mission = pack.story_mission("Castle_Episode1:5")?;
        pack.prepare_story_kart(&mut mission, "solid4")?;
        let ai = mission.items.as_ref().unwrap().bank.rules.gear[1];
        let mut race = crate::Race::load_from_pack(
            pack.with_records(crate::Records::Disabled),
            &mission.track,
            "solid4",
            "taki",
            crate::RaceOptions::new(mission.laps),
            Some(crate::RaceEquipmentSelection {
                goggle_id: Some(crate::EquipmentItem::Id(252)),
                head_band_id: Some(crate::EquipmentItem::Id(55)),
                kart_item_id: Some(19),
                pet_id: Some(crate::EquipmentItem::Id(87)),
                ..Default::default()
            }),
            None,
            &mut |_| {},
        )?;
        race.attach_story(mission)?;
        let bank = &race.story.as_ref().unwrap().items.as_ref().unwrap().bank;
        assert_eq!(
            bank.rules.gear[0],
            Accessories {
                goggles: Some(Goggles {
                    trans: 0.7,
                    cloud_time: 0.35
                }),
                headband: 100,
                lucci_ufo: 100,
                pet_devil: Some(100),
                ..Default::default()
            }
        );
        assert_eq!(bank.rules.gear[1], ai);
        let mut accessories = Tables::default();
        let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
        for local in [false, true] {
            if let Some(table) = crate::host::race_equipment::item_table(&mut client, local)? {
                accessories.merge(&table);
            }
        }
        let gear = accessories.resolve(Some(16), Some(529));
        assert_eq!(
            gear,
            Accessories {
                headband: 50,
                lucci_mine: 100,
                lucci_force_zone: 100,
                ..Default::default()
            }
        );
        assert_eq!(accessories.resolve(Some(94), None).lucci_ufo, 10);
        Ok(())
    }
}
