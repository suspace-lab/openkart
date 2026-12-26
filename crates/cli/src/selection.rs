//! Resolve driver selectors before the host looks up physical equipment.
//! A model and an equipment row are different choices, even for the same kart.
use super::{machine, EquipmentItem, Profile, RaceEquipmentSelection, ResolvedConfig, RunArgs};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KartChoice {
    Model,
    Loadout(u16),
    Profile(u16),
    PerRace(u16),
}

impl KartChoice {
    // Keyword search and the final model lookup must agree on which row
    // survives a profile that specifies only a model.
    pub(super) fn inherited(config: &ResolvedConfig, profile: Option<&Profile>) -> Self {
        if let Some(p) = profile {
            if let Some(id) = p.equipment.kart_item_id {
                return Self::Profile(id);
            }
            if p.kart.is_some() {
                return Self::Model;
            }
        }
        config
            .loadout
            .as_ref()
            .and_then(|l| l.default.kart_item_id)
            .map_or(Self::Model, Self::Loadout)
    }

    pub(super) fn resolve(
        config: &ResolvedConfig,
        profile: Option<&Profile>,
        args: &RunArgs,
        per_race: &RaceEquipmentSelection,
    ) -> Self {
        if args.kart.is_some() {
            Self::Model
        } else if let Some(id) = per_race.kart_item_id {
            Self::PerRace(id)
        } else {
            Self::inherited(config, profile)
        }
    }

    pub(super) fn row(self) -> Option<u16> {
        match self {
            Self::Model => None,
            Self::Loadout(id) | Self::Profile(id) | Self::PerRace(id) => Some(id),
        }
    }
}

pub(super) fn per_race(args: &RunArgs) -> Result<RaceEquipmentSelection, String> {
    let mut per_race = args
        .race_equipment
        .as_ref()
        .map(|path| machine::race::read_equipment(path, args.one_shot))
        .transpose()?
        .unwrap_or_default();
    if let Some(row) = args.kart_item_id {
        if per_race.kart_item_id.replace(row).is_some() {
            return Err("--kart-item-id duplicates --race-equipment kartItemId".into());
        }
    }
    if let Some(id) = args.flying_pet {
        if per_race
            .flying_pet_id
            .replace(EquipmentItem::Id(id))
            .is_some()
        {
            return Err("--flying-pet duplicates --race-equipment flyingPetId".into());
        }
    }
    if args.parts.is_some() && per_race.xun_parts.is_some()
        || args.level.is_some() && per_race.xun_progression.is_some()
    {
        return Err(
            "--parts or --level duplicates the corresponding --race-equipment field".into(),
        );
    }
    Ok(per_race)
}

pub(super) fn apply_mission(
    args: &RunArgs,
    per_race: &mut RaceEquipmentSelection,
    kart: Option<u16>,
    character: Option<u16>,
) -> Result<(), String> {
    if let Some(id) = kart {
        if args.kart.is_some() {
            return Err("this story mission has a fixed kart".into());
        }
        per_race.kart_item_id = Some(id);
    }
    if let Some(id) = character {
        if args.character.is_some() {
            return Err("this story mission has a fixed character".into());
        }
        per_race.character_id = Some(EquipmentItem::Id(id));
    }
    Ok(())
}

// A model override also removes the old row from the equipment passed to the host.
pub(super) fn character_item<'a>(
    args: &RunArgs,
    profile: &Profile,
    single_race: bool,
    equipment: &'a mut RaceEquipmentSelection,
) -> Option<&'a EquipmentItem> {
    if args.character.is_some() || (!single_race && profile.character.is_some()) {
        equipment.character_id = None;
    }
    equipment.character_id.as_ref()
}

pub(super) fn race_loadout(
    resolved: &ResolvedConfig,
    args: &RunArgs,
    kart: &str,
    profile: &Profile,
    per_race: RaceEquipmentSelection,
) -> Result<RaceEquipmentSelection, String> {
    let persistent = resolved
        .loadout
        .as_ref()
        .map(|loadout| loadout.for_kart(kart))
        .transpose()?
        .unwrap_or_default();
    let mut base = persistent.overlay(profile.equipment.clone());
    if profile.stock_exceed {
        base.exceed = None;
    }
    if profile.kart.is_some() && profile.equipment.kart_item_id.is_none() {
        base.kart_item_id = None;
    }
    if args.no_inherited_performance {
        base = machine::reset_build(base)?;
        if args.kart.is_some() {
            base.kart_item_id = None;
        }
    }
    Ok(base
        .overlay(per_race)
        .overlay(args.appearance.selection(None)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ConfigFile;
    use std::path::Path;

    #[test]
    fn temporary_reset_preserves_cosmetics_and_explicit_parts() -> Result<(), String> {
        let config = ResolvedConfig::from_file(Path::new(""), None)?;
        let mut profile = Profile::default();
        profile.equipment.factory_abilities = Some(vec![123]);
        profile.equipment.kart_item_id = Some(7);
        profile.equipment.plate_id = Some(EquipmentItem::Id(12));
        let args = RunArgs {
            kart: Some("other".into()),
            no_inherited_performance: true,
            ..Default::default()
        };
        let clean = race_loadout(&config, &args, "other", &profile, Default::default())?;
        assert_eq!(clean.plate_id, profile.equipment.plate_id);
        assert!(clean.kart_item_id.is_none() && clean.factory_abilities.is_none());
        let gear = RaceEquipmentSelection {
            kart_item_id: Some(17),
            factory_abilities: Some(vec![456]),
            ..Default::default()
        };
        let custom = race_loadout(&config, &args, "other", &profile, gear)?;
        assert_eq!(custom.kart_item_id, Some(17));
        assert_eq!(custom.factory_abilities, Some(vec![456]));
        assert_eq!(profile.equipment.factory_abilities, Some(vec![123]));
        Ok(())
    }

    #[test]
    fn kart_row_precedence_and_profile_model_masking() -> Result<(), String> {
        let path = Path::new("config.yaml");
        let file = ConfigFile::parse("loadout:\n  default:\n    kartItemId: 1\n", path)?;
        let config = ResolvedConfig::from_file(path, Some(&file))?;
        let mut player = Profile::default();
        let mut args = RunArgs::default();
        let mut gear = RaceEquipmentSelection::default();
        let choose = |p: &Profile, a: &RunArgs, g: &RaceEquipmentSelection| {
            KartChoice::resolve(&config, Some(p), a, g)
        };
        assert_eq!(choose(&player, &args, &gear), KartChoice::Loadout(1));
        player.kart = Some("model".into());
        assert_eq!(choose(&player, &args, &gear), KartChoice::Model);
        assert_eq!(
            race_loadout(&config, &args, "model", &player, gear.clone())?.kart_item_id,
            None
        );
        player.equipment.kart_item_id = Some(2);
        assert_eq!(choose(&player, &args, &gear), KartChoice::Profile(2));
        gear.kart_item_id = Some(3);
        assert_eq!(choose(&player, &args, &gear), KartChoice::PerRace(3));
        args.kart = Some("explicit".into());
        assert_eq!(choose(&player, &args, &gear), KartChoice::Model);
        assert_eq!(
            race_loadout(&config, &args, "explicit", &player, gear)?.kart_item_id,
            Some(3)
        );
        Ok(())
    }

    #[test]
    fn fixed_mission_rows_replace_equipment_but_conflict_with_explicit_models() {
        let mut args = RunArgs::default();
        let mut gear = RaceEquipmentSelection {
            kart_item_id: Some(1),
            character_id: Some(EquipmentItem::Id(2)),
            ..Default::default()
        };
        let player = Profile {
            character: Some("pilot".into()),
            ..Default::default()
        };
        apply_mission(&args, &mut gear, Some(3), Some(4)).unwrap();
        assert_eq!(gear.kart_item_id, Some(3));
        assert_eq!(
            character_item(&args, &player, true, &mut gear),
            Some(&EquipmentItem::Id(4))
        );
        assert_eq!(character_item(&args, &player, false, &mut gear), None);
        assert_eq!(gear.character_id, None);
        args.character = Some("explicit".into());
        assert!(apply_mission(&args, &mut gear, None, Some(4))
            .unwrap_err()
            .contains("fixed character"));
        args.kart = Some("explicit".into());
        assert!(apply_mission(&args, &mut gear, Some(3), Some(4))
            .unwrap_err()
            .contains("fixed kart"));
    }
}
