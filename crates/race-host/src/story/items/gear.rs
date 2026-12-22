//! Rider bonuses use the same base and regional ItemTable rows as the vehicle.
//! Keep the effective chances in the race, independent of model and scene handles.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Accessories {
    pub(super) headband: u32,
    pub(super) lucci_ufo: u32,
    pub(super) lucci_mine: u32,
    pub(super) lucci_force_zone: u32,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Rider {
    character: Option<u16>,
    headband: Option<u16>,
    balloon: Option<(u32, u32)>,
}

impl Rider {
    pub(crate) fn selected(
        metadata: Option<&crate::host::ghost::RecordMetadata>,
        visuals: &crate::VisualAssets,
    ) -> Self {
        Self {
            character: metadata.and_then(|m| m.character_item_id),
            headband: visuals.decorations.iter().find_map(|d| d.headband_gear),
            balloon: visuals.decorations.iter().find_map(|d| d.balloon_gear),
        }
    }
}

#[derive(Default)]
pub(super) struct Tables {
    characters: BTreeMap<u16, Accessories>,
    bands: BTreeMap<u16, u32>,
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
        for r in rows(table, "headBand") {
            if let (Some(id), Some(p)) = (id(r), attr(r, "probability").and_then(probability)) {
                self.bands.insert(id, p);
            }
        }
    }

    pub(super) fn opponent(&self, actor: &Value) -> Accessories {
        let id = |key| number(actor, key).and_then(|n| u16::try_from(n).ok());
        self.resolve(id("characterId"), id("headBandId"))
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
    pub(crate) fn equip(&mut self, rider: Rider, count: usize) {
        let gear = self.accessories.resolve(rider.character, rider.headband);
        self.gear[..count].fill(gear);
        self.balloon = rider.balloon;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn story_applies_selected_gear_without_overwriting_opponents() -> Result<(), String> {
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
        let (mut pack, _) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
        let mut mission = pack.story_mission("Castle_Episode1:5")?;
        pack.prepare_story_kart(&mut mission, "solid4")?;
        let ai = mission.items.as_ref().unwrap().gear[1];
        let mut race = crate::Race::load_from_pack(
            pack.with_records(crate::Records::Disabled),
            &mission.track,
            "solid4",
            "taki",
            crate::RaceOptions::new(mission.laps),
            Some(crate::RaceEquipmentSelection {
                head_band_id: Some(crate::EquipmentItem::Id(55)),
                ..Default::default()
            }),
            None,
            &mut |_| {},
        )?;
        race.attach_story(mission)?;
        let bank = race.story.as_ref().unwrap().items.as_ref().unwrap();
        assert_eq!(
            bank.gear[0],
            Accessories {
                headband: 100,
                lucci_ufo: 100,
                ..Default::default()
            }
        );
        assert_eq!(bank.gear[1], ai);
        let gear = bank.accessories.resolve(Some(16), Some(529));
        assert_eq!(
            gear,
            Accessories {
                headband: 50,
                lucci_mine: 100,
                lucci_force_zone: 100,
                ..Default::default()
            }
        );
        assert_eq!(bank.accessories.resolve(Some(94), None).lucci_ufo, 10);
        Ok(())
    }
}
