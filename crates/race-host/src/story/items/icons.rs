//! IDs are the slot texture numbers. Several items use different skins of
//! the same 3D model bank, but have distinct icons in both slot states.

pub(super) fn slot_icon(name: &str) -> f64 {
    let id = match name {
        "cloud" => 0,
        "darkCloud" => 1,
        "devil" => 2,
        "ufo" => 3,
        "waterFly" => 4,
        "magnet" => 5,
        "booster" => 6,
        "rocket" => 7,
        "banana" => 8,
        "waterBomb" => 9,
        "shield" => 10,
        "angel" => 11,
        "emp" => 12,
        "timeBomb" => 13,
        "teamBooster" => 14,
        "rocket5" => 15,
        "ghost" => 16,
        "mine" => 17,
        "superShield" => 18,
        "rollingBomb" => 19,
        "cokeBomb" => 20,
        "timeCokeBomb" => 21,
        "rollingCokeBomb" => 22,
        "drmad" => 23,
        "siren" => 24,
        "forceZone" => 25,
        "areaUfo" => 26,
        "infectedBomb" => 27,
        "timeInfectedBomb" => 28,
        "rollingInfectedBomb" => 29,
        "cokeRocket" | "cokeRocketWorldCup" => 30,
        "animalBooster" => 31,
        "goldRocket" | "goldRocketForBoss" => 32,
        "guideRocket" => 33,
        "snowBomb" => 34,
        "timeSnowBomb" => 35,
        "goldShield" => 36,
        "waterMine" => 37,
        "newDevil" => 38,
        "rainbowCloud" => 43,
        "pumpkinBomb" => 44,
        "oil" => 46,
        "prisonBomb" => 47,
        "straightRocket" => 73,
        "waterBombForBoss" => 74,
        "protectShield" => 81,
        "eggMine" => 82,
        "goldEggMine" => 83,
        "bigBanana" => 85,
        "tigerRocket" => 99,
        "tigerGhost" => 100,
        "duckMine" => 101,
        "candyRocket" => 102,
        "superMagnet" => 103,
        "lockdownRocket" => 104,
        "sirenShield" => 106,
        "dinoEggRocket" => 107,
        "dinoClawRocket" => 108,
        "scanning" => 109,
        "slotLock" => 110,
        "thunderbolt" => 111,
        "snowman" => 112,
        "barricade" => 113,
        "cloud2" => 114,
        "darkCloud2" => 115,
        "rainbowCloud2" => 116,
        "blockRocket" => 117,
        "snowWaterFly" => 118,
        "infectedWaterFly" => 119,
        "waterbombFly" => 120,
        "foxTailRocket" => 126,
        "randomRocket" => 127,
        "springMine" => 129,
        "cogWheelMine" => 130,
        "deliveryRocket" => 131,
        "honeyBee" => 132,
        "giantRobot" => 133,
        "lionMaskRocket" => 134,
        "abyssBarricade" => 135,
        "pantherRocket" => 136,
        "talisman" => 137,
        _ => return -1.,
    };
    f64::from(id)
}

#[cfg(test)]
mod tests {
    use super::slot_icon;
    use crate::story::{attr, document, Client, Region};
    use std::{collections::BTreeSet, path::Path};

    #[test]
    fn variant_icons_are_independent_of_model_aliases() {
        for (name, id) in [
            ("snowWaterFly", 118),
            ("waterbombFly", 120),
            ("prisonBomb", 47),
            ("superMagnet", 103),
            ("protectShield", 81),
            ("siren", 24),
            ("snowman", 112),
            ("blockRocket", 117),
        ] {
            assert_eq!(slot_icon(name), f64::from(id));
        }
        assert_eq!(slot_icon("unknownRocket"), -1.);
    }

    #[test]
    #[ignore = "requires OPENKART_P3563_DATA pointing at the CN client"]
    fn pack_pickups_conversions_and_rewards_have_both_icons() -> Result<(), String> {
        let data = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
        let mut client = Client::open_with_region(Path::new(&data), Region::Cn)?;
        let mut names = BTreeSet::new();
        for table in ["indi2", "team2"] {
            let drops = super::super::Draws::read(&mut client, table)?;
            names.extend(drops.names().cloned());
        }
        for suffix in ["", "@cn"] {
            for (table, key) in [
                ("transformByKart", "dstIdx"),
                ("firing2Gain", "gainItemIdx"),
                ("fired2Gain", "gainItemIdx"),
            ] {
                let doc = document(&mut client, &format!("item/slot/{table}{suffix}.bml"))?;
                names.extend(
                    doc["children"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|r| attr(r, key))
                        .map(str::to_owned),
                );
            }
        }
        for name in &names {
            let id = slot_icon(name);
            assert!(id >= 0., "no slot icon for {name}");
            for prefix in ["item", "itemd"] {
                let path = format!("item/slot/{prefix}{id}.png");
                let file = client
                    .find_exact(&path)?
                    .ok_or_else(|| format!("{name}: {path}"))?;
                let (_, _, pixels) = openkart_resources::image_codecs::decode_png(&file.bytes)
                    .map_err(|e| format!("{name} ({path}): {e}"))?;
                assert!(
                    pixels.chunks_exact(4).any(|pixel| pixel[3] != 0),
                    "invisible {path}"
                );
            }
        }
        println!("Verified both slot textures for {} item names", names.len());
        Ok(())
    }
}
