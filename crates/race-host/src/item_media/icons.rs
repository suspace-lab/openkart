use super::slot_icon;
#[cfg(test)]
mod tests {
    use super::slot_icon;
    use crate::{
        assets::{document, table_attr as attr, Client},
        Region,
    };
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
            let drops = super::super::draw::read(&mut client, table)?;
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
