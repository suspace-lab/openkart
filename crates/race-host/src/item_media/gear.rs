use super::*;
use crate::item_tables::Rider;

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

impl RaceItems {
    pub(crate) fn equip(&mut self, rider: Rider, count: usize) -> Result<(), String> {
        rider.apply_to_grid(&mut self.rules, count)?;
        let kart = self
            .rules
            .bonuses
            .get(&self.rules.karts[0])
            .and_then(|b| b.cloud_alpha)
            .unwrap_or(1.);
        let alpha = kart.min(rider.gear.goggles.map_or(1., |g| g.trans));
        self.media.cloud_alpha = (alpha < 1.).then_some(alpha);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use game::{Accessories, Definition, Goggles};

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
                crate::item_digest::digest(
                    &bank.rules,
                    &bank.motion,
                    parameters,
                    Default::default(),
                )?,
                bank.rules.gear,
                outcomes,
            ))
        };
        assert_eq!(play(true)?, play(false)?);
        let resolve_without_models = |table| {
            let catalog = EquipmentCatalog::new(table, Value::Null, Default::default());
            resolve_rows(&catalog, "pilot", &selection, Some(4), |_| Ok(false))
        };
        let mut decorative = table.clone();
        decorative["children"][1] = row("headBand", &[("id", "5"), ("name", "band")]);
        let (rider, _) = resolve_without_models(decorative)?;
        assert_eq!(rider.gear.headband, 0);

        let mut invalid_headband = table.clone();
        invalid_headband["children"][1] = row(
            "headBand",
            &[("id", "5"), ("name", "band"), ("probability", "101")],
        );
        assert_eq!(
            resolve_without_models(invalid_headband).err().as_deref(),
            Some("invalid headband probability for 5")
        );

        let mut missing_balloon_effect = table;
        missing_balloon_effect["children"][2] =
            row("balloon", &[("id", "6"), ("name", "orb"), ("prob", "100")]);
        assert_eq!(
            resolve_without_models(missing_balloon_effect)
                .err()
                .as_deref(),
            Some("missing or invalid balloon effect for 6")
        );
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
        let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
        let accessories =
            ItemTables::load(&mut client, "village_R01", "ItemIndi", None)?.accessories;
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
