//! Select authored item states once for rules, hit motion and optional media.
//! A variant is the same occurrence of each raw state name, in document order.
use super::{attr, number, rows, table, variant, BTreeMap, Client, Item, Value};
use openkart_rules::race_items::Definition;

pub(crate) fn sources<'a>(
    c: &mut Client<'_>,
    name: &'a str,
) -> Result<Vec<(&'a str, usize, Value)>, String> {
    let (root, index) = variant(name);
    // Free NPC draws use Cloud2 even when the pack only supplies the original cloud.
    // Only fall back for an absent document. A broken definition must still fail.
    let (root, doc) = if name == "cloud2" {
        match c.find_exact("item/cloud2/item.bml")? {
            Some(file) => (
                root,
                crate::assets::read_pack_document(&file.bytes)
                    .map_err(|e| format!("cloud2: {e}"))?,
            ),
            None => ("cloud", table(c, "cloud")?),
        }
    } else {
        (root, table(c, root).map_err(|e| format!("{name}: {e}"))?)
    };
    let mut docs = vec![(root, index, doc)];
    if name == "waterbombFly" {
        docs.push(("timeFlyBomb", 0, table(c, "timeFlyBomb")?));
    }
    Ok(docs)
}

pub(crate) struct Profile<'a> {
    pub root: &'a str,
    pub states: Vec<(&'a str, &'a Value)>,
    #[cfg(feature = "desktop")]
    pub doc: &'a Value,
}

impl<'a> Profile<'a> {
    pub(crate) fn new(root: &'a str, index: usize, doc: &'a Value) -> Self {
        let mut seen = BTreeMap::new();
        let mut states = Vec::new();
        for row in rows(doc, "state") {
            let Some(state) = attr(row, "name") else {
                continue;
            };
            let n = seen.entry(state).or_insert(0usize);
            if *n == index {
                states.push((state, row));
            }
            *n += 1;
        }
        Self {
            root,
            states,
            #[cfg(feature = "desktop")]
            doc,
        }
    }

    pub(crate) fn state(&self, key: &str) -> Option<&'a Value> {
        self.states
            .iter()
            .find(|(name, _)| *name == key)
            .map(|&(_, row)| row)
    }

    pub(crate) fn stages<'b>(
        &'b self,
        name: &'b str,
    ) -> impl Iterator<Item = (&'static str, &'a Value)> + 'b {
        self.states.iter().filter_map(move |&(state, row)| {
            let stage = match (self.root, phase(name, state)?) {
                // The fly's Use times the flight. The attached bomb's Use times its fuse.
                ("timeFlyBomb", "use") => "countdown",
                ("timeFlyBomb", p) if !matches!(p, "set" | "hit") => return None,
                ("waterbombFly", "countdown") => return None,
                (_, p) => p,
            };
            Some((stage, row))
        })
    }
}

pub(crate) fn phase(name: &str, state: &str) -> Option<&'static str> {
    Some(match state.strip_prefix("State").unwrap_or(state) {
        "EatBonus" => "eatBonus",
        "HeadBandAffect" => "headband",
        "BonusAffect" => "bonus",
        "BobusAffect" if name == "areaUfo" => "bonus",
        "AreaAffect" if name == "areaUfo" => "area",
        "RocketSpecialShield" => "rocketSpecial",
        "EmpSpecialShield" => "empSpecial",
        "EmpShield" => "empShield",
        "EmpIgnore" => "empIgnore",
        "Escape" | "EscapeAffect" => "escape",
        "Waiting" if name == "talisman" => "waiting",
        "5" if name.starts_with("cokeRocket") => "use",
        "Use" => "use",
        "Set" | "SetEmp" => "set",
        "Affect" | "AffectMain" => "hit",
        "AffectSub" => "sub",
        "Shield" | "Defend" | "RocketShield" => "guard",
        "AffectSmall" | "Balloon" => "small",
        "PostAffect" | "Postaffect" => "post",
        "AfterBoost" if name == "infectedWaterFly" => "post",
        "Remove" | "Disappear" | "End" => "disappear",
        "Warning" => "warn",
        "Preaffect" => "pre",
        "Active" => "active",
        "Explode" => "explode",
        "Eat" => "eat",
        "SpecialShield" => "special",
        "CountDown" => "countdown",
        "Siren" => "siren",
        _ => return None,
    })
}

pub(crate) fn parse(name: &str, profiles: &[Profile<'_>]) -> Result<Definition, String> {
    let item = Item::parse(name).ok_or_else(|| format!("unknown item: {name}"))?;
    let mut d = Definition::default();
    for profile in profiles {
        for (ph, row) in profile.stages(name) {
            d.duration
                .insert(ph, number(row, "life").unwrap_or_default());
            let size = || {
                attr(row, "size")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or_default()
            };
            if ph == "explode" || ph == "active" || (name == "areaUfo" && ph == "bonus") {
                d.blast = size();
            }
            if ph == "set" || (name == "areaUfo" && ph == "hit") {
                d.radius = size();
            }
        }
    }
    d.use_ms = d.life("use");
    d.affect_ms = d.life("hit");
    d.small_ms = d.duration.get("small").copied();
    d.validate(item)?;
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Native state numbers index the document in order. Check that order
    // and ensure production selects the right group for each rocket.
    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn p3563_lockdown_variants_and_area_ufo_states() -> Result<(), String> {
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
        let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
        let rockets = table(&mut client, "lockdownRocket")?;
        let states = rows(&rockets, "state")
            .map(|row| attr(row, "name").unwrap())
            .collect::<Vec<_>>();
        // GoItemLockdownRocket adds 12 to the state index for item 117.
        for (index, name) in ["lockdownRocket", "blockRocket"].into_iter().enumerate() {
            assert_eq!(variant(name), ("lockdownRocket", index));
            assert_eq!(
                [4, 5, 6, 10, 11].map(|state| states[index * 12 + state]),
                ["Balloon", "CountDown", "SetEmp", "AffectMain", "AffectSub"],
            );
            let profile = Profile::new("lockdownRocket", index, &rockets);
            let d = parse(name, &[profile])?;
            assert_eq!(d.radius, 15.);
            assert_eq!(
                ["use", "small", "countdown", "set", "hit", "sub"].map(|stage| d.life(stage)),
                [1500, 1000, 500, 1000, 2000, 3000],
            );
        }
        let area = table(&mut client, "areaUfo")?;
        let states = rows(&area, "state")
            .map(|row| attr(row, "name").unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            [1, 3, 4, 5].map(|state| states[state]),
            ["Affect", "BobusAffect", "HeadBandAffect", "AreaAffect"],
        );
        let d = parse("areaUfo", &[Profile::new("areaUfo", 0, &area)])?;
        assert_eq!((d.radius, d.blast), (10., 10.));
        assert_eq!(
            ["hit", "bonus", "headband", "area"].map(|stage| d.life(stage)),
            [3000, 3000, 1500, 1000],
        );
        Ok(())
    }

    fn doc(states: &[(&str, &str, &str)]) -> Value {
        json!({"children": states.iter().map(|&(state, life, size)| json!({
            "name":"state", "attributes":[
                {"name":"name","value":state}, {"name":"life","value":life},
                {"name":"size","value":size}
            ]
        })).collect::<Vec<_>>()})
    }

    #[test]
    fn variant_counts_each_raw_name_before_mapping_phases() {
        let source = doc(&[
            ("Use", "5", ""),
            ("Affect", "10", ""),
            ("Use", "1200", ""),
            ("StateAffect", "11", ""),
            ("Affect", "700", ""),
            ("StateAffect", "800", ""),
            ("Balloon", "20", ""),
            ("Balloon", "250", ""),
            ("Aim", "90", ""),
        ]);
        let profile = Profile::new("rocket", 1, &source);
        assert_eq!(number(profile.state("Affect").unwrap(), "life"), Some(700));
        assert!(profile.state("Aim").is_none());
        let d = parse("guideRocket", &[profile]).unwrap();
        assert_eq!((d.use_ms, d.affect_ms, d.small_ms), (1200, 800, Some(250)));
    }

    #[test]
    fn fly_flight_and_payload_fuse_are_separate() {
        let fly = doc(&[
            ("Use", "1200", ""),
            ("CountDown", "7", ""),
            ("Affect", "2", ""),
        ]);
        let payload = doc(&[
            ("Use", "3000", ""),
            ("Set", "200", "8"),
            ("Affect", "1000", ""),
            ("CountDown", "5", ""),
            ("Warning", "100", ""),
        ]);
        let primary = Profile::new("waterbombFly", 0, &fly);
        let missing = parse("waterbombFly", std::slice::from_ref(&primary));
        assert!(missing.is_err());
        let d = parse(
            "waterbombFly",
            &[primary, Profile::new("timeFlyBomb", 0, &payload)],
        )
        .unwrap();
        assert_eq!(
            (d.use_ms, d.life("countdown"), d.affect_ms),
            (1200, 3000, 1000)
        );
        assert_eq!((d.life("set"), d.radius), (200, 8.));
        assert!(!d.duration.contains_key("warn"));
    }

    #[test]
    fn block_rocket_requires_the_second_lockdown_profile() {
        let mut states = vec![];
        for life in ["1000", "2000"] {
            states.extend([
                ("Use", "1500", ""),
                ("Balloon", "1000", ""),
                ("CountDown", "500", ""),
                ("SetEmp", "1000", "15"),
                ("AffectMain", life, ""),
                ("AffectSub", "3000", ""),
                ("EmpIgnore", "1000", ""),
                ("RocketSpecialShield", "2000", ""),
                ("EmpSpecialShield", "2000", ""),
            ]);
        }
        let (root, index) = variant("blockRocket");
        assert_eq!(root, "lockdownRocket");
        let data = doc(&states);
        let d = parse("blockRocket", &[Profile::new(root, index, &data)]).unwrap();
        assert_eq!(d.affect_ms, 2000);
        assert_eq!(d.life("sub"), 3000);
        let old = doc(&[
            ("Use", "1500", ""),
            ("Affect", "1000", ""),
            ("AffectSmall", "200", ""),
        ]);
        assert!(parse("blockRocket", &[Profile::new("rocket", 0, &old)]).is_err());
    }

    #[test]
    fn end_aliases_all_remove_the_visual() {
        for state in ["Remove", "StateDisappear", "End"] {
            assert_eq!(phase("cloud", state), Some("disappear"));
        }
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn p3563_talisman_registration_uses_waiting_not_post() -> Result<(), String> {
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
        let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
        let t = table(&mut client, "talisman")?;
        let profile = Profile::new("talisman", 0, &t);
        let names: Vec<_> = profile.states.iter().take(5).map(|s| s.0).collect();
        assert_eq!(
            names,
            ["Use", "Affect", "Waiting", "EscapeAffect", "Postaffect"]
        );
        let d = parse("talisman", &[profile])?;
        assert_eq!((d.affect_ms, d.duration["waiting"]), (4000, 0));
        assert_eq!((d.life("escape"), d.life("post")), (500, 500));
        Ok(())
    }

    #[test]
    fn talisman_accepts_both_escape_names() {
        for state in ["Escape", "StateEscapeAffect"] {
            let t = doc(&[
                ("Use", "1200", ""),
                ("Affect", "600", ""),
                (state, "80", ""),
                ("PostAffect", "500", ""),
            ]);
            let d = parse("talisman", &[Profile::new("talisman", 0, &t)]).unwrap();
            assert_eq!(d.life("escape"), 80);
        }
    }

    #[test]
    fn area_ufo_requires_both_radii_without_any_media() {
        let source = |size| {
            doc(&[
                ("Use", "1500", ""),
                ("Affect", "3000", "10"),
                ("BobusAffect", "3000", size),
                ("AreaAffect", "1000", ""),
                ("Postaffect", "500", ""),
                ("Shield", "100", ""),
            ])
        };
        let load = |size| parse("areaUfo", &[Profile::new("areaUfo", 0, &source(size))]);
        let d = load("15").unwrap();
        assert_eq!((d.radius, d.blast), (10., 15.));
        assert!(load("0").err().unwrap().contains("radius"));
    }
}
