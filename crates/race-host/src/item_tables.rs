//! Shared item pack tables for races and missions. Callers choose the mode,
//! the draw pool and whether to load starting items for the selected karts.
use crate::assets::{
    document, read_pack_document, required, rows, table_attr as attr, token, Client,
};
use openkart_rules::race_items::{validation, Bonus, Draws, Item, ItemMode};
#[cfg(test)]
use serde_json::json;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) mod draw;
mod gear;
mod opening;
pub(crate) use gear::{Rider, RiderTable};

pub(crate) struct ItemTables {
    pub mode: ItemMode,
    pub siren_resistance: bool,
    pub bonuses: BTreeMap<u16, Bonus>,
    pub accessories: RiderTable,
    pub unresolved_rewards: UnresolvedRewards,
}

impl ItemTables {
    pub(crate) fn load(
        c: &mut Client<'_>,
        track: &str,
        game_type: &str,
        opening_karts: Option<&[u16]>,
    ) -> Result<Self, String> {
        let mut bonuses = BTreeMap::new();
        let region = c.region().to_ascii_lowercase();
        let mut rewards = vec![];
        for suffix in [String::new(), format!("@{region}")] {
            for kind in ["firing", "fired"] {
                if let Some(f) = c.find_exact(&format!("item/slot/{kind}2Gain{suffix}.bml"))? {
                    rewards.push((kind, read_pack_document(&f.bytes)?));
                }
            }
            let path = format!("item/slot/transformByKart{suffix}.bml");
            if let Some(f) = c.find_exact(&path)? {
                conversions(&read_pack_document(&f.bytes)?, &mut bonuses)?;
            }
        }
        let unresolved_rewards = gains(&rewards, game_type, &mut bonuses)?;
        let mut accessories = RiderTable::default();
        for local in [false, true] {
            if let Some(t) = crate::host::race_equipment::item_table(c, local)? {
                accessories.merge(&t);
                for r in rows(&t, "kart") {
                    if let Some(id) = number(r, "id").and_then(|n| u16::try_from(n).ok()) {
                        let b = bonuses.entry(id).or_default();
                        if let Some(alpha) = attr(r, "trans").and_then(gear::fraction) {
                            b.cloud_alpha = Some(alpha);
                        }
                        for key in [
                            "siren",
                            "mineWithEggMine",
                            "mineWithKindOfEgg",
                            "rocket",
                            "banana",
                            "iceBanana",
                            "waterMine",
                            "mine",
                            "devil",
                            "useTwoRocket",
                            "useTwoGoldRocket",
                            "waterAngel",
                            "eatMine",
                            "eatForceZone",
                            "forceZone",
                            "waterflyToWaterBomb",
                            "waterfly",
                            "onlyWaterBomb",
                            "allflyToAllBomb",
                        ] {
                            if let Some(raw) = attr(r, key) {
                                b.chance.remove(key);
                                if let Some(p) = probability(raw) {
                                    b.chance.insert(key.into(), p);
                                }
                            }
                        }
                    }
                }
            }
        }
        // Both banana checks compare the same roll. Resolve the effective
        // threshold after regional overrides so the room digest and every
        // seat use one ordinary banana check, with no extra random draw.
        let ice = track
            .split_once('_')
            .is_some_and(|(theme, _)| theme.eq_ignore_ascii_case("ice"));
        for bonus in bonuses.values_mut() {
            if let Some(chance) = bonus.chance.remove("iceBanana").filter(|_| ice) {
                let normal = bonus.chance.entry("banana".into()).or_default();
                *normal = (*normal).max(chance);
            }
        }
        // Only the item room stages own the countdown grant. A scripted
        // mission can have its own ammo or a restricted draw list.
        if let Some(karts) = opening_karts {
            for (id, opening) in opening::load(c, karts)? {
                bonuses.entry(id).or_default().opening = opening;
            }
        }

        Ok(Self {
            mode: match game_type {
                "CrossoverIndi" | "72" | "0x48" => ItemMode::CrossoverIndi,
                "DeathMatchTeam" => ItemMode::DeathMatchTeam,
                _ => ItemMode::Ordinary,
            },
            // Resistance is a table capability, even if no kart in
            // this particular race has a nonzero chance.
            siren_resistance: bonuses.values().any(|b| b.chance.contains_key("siren")),
            bonuses,
            accessories,
            unresolved_rewards,
        })
    }
}

pub(crate) fn field_pool(c: &mut Client<'_>, teams: bool) -> Result<(Vec<String>, Draws), String> {
    let draws = Draws::for_field(teams, |name| draw::read(c, name))?;
    let pool = draws
        .names()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    Ok((pool, draws))
}

fn probability(raw: &str) -> Option<u32> {
    raw.split(',')
        .next()?
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|n| *n <= 100)
}

pub(crate) fn number(v: &Value, key: &str) -> Option<u32> {
    attr(v, key)?.parse().ok()
}

pub(crate) fn canonical(name: &str) -> String {
    if name == "Shild" {
        return "shield".into();
    }
    let mut s = name.to_owned();
    if let Some(first) = s.get_mut(..1) {
        first.make_ascii_lowercase()
    }
    s
}

pub(crate) fn table(c: &mut Client<'_>, key: &str) -> Result<Value, String> {
    document(c, &format!("item/{}/item.bml", token(key)?))
}

/// Keep the Eaten row available for optional media binding.
pub(crate) fn cube_parameters(cube: &Value) -> Result<(f64, u32, &Value), String> {
    let stay = rows(cube, "state")
        .find(|x| attr(x, "name") == Some("Stay"))
        .ok_or("invalid cube")?;
    let eaten = rows(cube, "state")
        .find(|x| attr(x, "name") == Some("Eaten"))
        .ok_or("invalid cube")?;
    let radius = required(stay, "size")?
        .parse::<f64>()
        .map_err(|_| "invalid cube radius")?;
    validation::radius("itemCube", radius)?;
    let cube_ms = number(eaten, "life").ok_or("missing cube recovery")?;
    Ok((radius, cube_ms, eaten))
}

pub(crate) fn balloon_states(table: &Value) -> [Option<&Value>; 2] {
    ["Affect", "Reborn"].map(|state| rows(table, "state").find(|r| attr(r, "name") == Some(state)))
}

pub(crate) fn model_path(
    c: &mut Client<'_>,
    kind: &str,
    node: &Value,
    fields: &[&str],
) -> Option<String> {
    for key in fields {
        let Some(name) = attr(node, key).filter(|s| !s.contains(['.', '/', '\\'])) else {
            continue;
        };
        for root in [kind, "common"] {
            let path = format!("item/{root}/{name}.1s");
            if c.find_exact(&path).ok().flatten().is_some() {
                return Some(path);
            }
        }
    }
    None
}

pub(crate) fn variant(name: &str) -> (&str, usize) {
    match name {
        "bigBanana" => ("banana", 3),
        "duckMine" => ("mine", 2),
        "eggMine" => ("mine", 3),
        "goldEggMine" => ("mine", 4),
        "springMine" => ("mine", 7),
        "cogWheelMine" => ("mine", 8),
        "darkCloud2" => ("cloud2", 1),
        "rainbowCloud2" => ("cloud2", 2),
        "tigerGhost" => ("ghost", 1),
        "randomRocket" => ("rocket", 2),
        "darkCloud" => ("cloud", 1),
        "rainbowCloud" => ("cloud", 2),
        "guideRocket" => ("rocket", 1),
        "superMagnet" => ("superMag", 0),
        "blockRocket" => ("rocket", 3),
        "protectShield" => ("goldShield", 1),
        "superShield" => ("shield", 1),
        "candyRocket" => ("goldRocket", 1),
        "dinoEggRocket" => ("goldRocket", 2),
        "foxTailRocket" => ("goldRocket", 3),
        "cokeRocketWorldCup" => ("cokeRocket", 1),
        "prisonBomb" => ("waterBomb", 2),
        "pumpkinBomb" => ("infectedBomb", 1),
        _ => (name, 0),
    }
}

pub(crate) fn reachable<'a>(
    pool: impl IntoIterator<Item = &'a String>,
    bonuses: impl Iterator<Item = &'a Bonus> + Clone,
) -> BTreeSet<String> {
    let pool = pool.into_iter().cloned().collect::<BTreeSet<_>>();
    let mut needed: BTreeSet<_> = pool.iter().cloned().collect();
    for b in bonuses.clone() {
        needed.extend(b.opening.iter().map(|item| item.name().to_owned()));
        for src in &pool {
            if let Some((dst, _)) = b.transforms.get(src) {
                needed.insert(dst.clone());
            }
        }
    }
    loop {
        let before = needed.len();
        let incoming = needed
            .iter()
            .filter_map(|name| Item::parse(name))
            .map(Item::recipient_key)
            .collect::<BTreeSet<_>>();
        for b in bonuses.clone() {
            // A transformed or awarded fly can arm another rider's timer.
            for fly in [
                Item::WaterFly,
                Item::WaterbombFly,
                Item::InfectedWaterFly,
                Item::SnowWaterFly,
            ] {
                if needed.contains(fly.name()) {
                    if let Some((timer, _)) = b.fly_timer(fly) {
                        needed.insert(timer.name().into());
                    }
                }
            }
            for (src, (dst, _)) in &b.fired {
                if incoming.contains(src.as_str()) {
                    needed.insert(dst.clone());
                }
            }
            for (src, (dst, _)) in &b.firing {
                if needed.contains(src) {
                    needed.insert(dst.clone());
                }
            }
        }
        if needed.len() == before {
            break;
        }
    }
    needed
}

fn conversions(t: &Value, bonuses: &mut BTreeMap<u16, Bonus>) -> Result<(), String> {
    for r in rows(t, "item") {
        // Missing mode covers all modes, including ordinary races.
        if !matches!(attr(r, "gitType"), None | Some("" | "no_flag")) {
            continue;
        }
        let kart = required(r, "kartId")?
            .parse()
            .map_err(|_| "invalid kart identity")?;
        let p = required(r, "probability")?
            .parse()
            .map_err(|_| "invalid probability")?;
        if p > 100 {
            return Err("invalid conversion probability".into());
        }
        let m = &mut bonuses.entry(kart).or_default().transforms;
        let key = required(r, "srcIdx")?;
        if p == 0 {
            m.remove(key);
        } else {
            m.insert(key.into(), (token(required(r, "dstIdx")?)?.into(), p));
        }
    }
    Ok(())
}

// A mission selects its driver after loading the opponents. Retain ambiguous
// legacy rows until a regional or mode override replaces them, then validate
// every selected vehicle, including a subsequently bound driver.
#[derive(Default)]
pub(crate) struct UnresolvedRewards(BTreeMap<(u16, String), String>);

impl UnresolvedRewards {
    pub(crate) fn check(&self, karts: &[u16], needed: &BTreeSet<String>) -> Result<(), String> {
        for ((id, src), value) in &self.0 {
            if karts.contains(id)
                && needed
                    .iter()
                    .filter_map(|s| Item::parse(s))
                    .any(|item| item.recipient_key() == src)
            {
                return Err(format!(
                    "fired2Gain: kart {id} hit by {src} has no probability (ambiguous probabiliity={value:?})"
                ));
            }
        }
        Ok(())
    }
}

pub(crate) fn gains(
    docs: &[(&str, Value)],
    game_type: &str,
    bonuses: &mut BTreeMap<u16, Bonus>,
) -> Result<UnresolvedRewards, String> {
    let mut unresolved = UnresolvedRewards::default();
    // Overlay regional rows within each scope. An explicit mode override
    // wins even when a regional default or a later row names the same kart.
    for scope in [None, Some(game_type)] {
        for &(kind, ref doc) in docs {
            for row in rows(doc, "item").filter(|r| attr(r, "gameType") == scope) {
                let id = required(row, "kartId")?
                    .parse()
                    .map_err(|_| "invalid reward kart id")?;
                let b = bonuses.entry(id).or_default();
                let m = if kind == "firing" {
                    &mut b.firing
                } else {
                    &mut b.fired
                };
                let src = required(row, &format!("{kind}ItemIdx"))?;
                let dst = token(required(row, "gainItemIdx")?)?;
                let mut raw = attr(row, "probability");
                if kind == "fired" {
                    let key = (id, src.to_owned());
                    unresolved.0.remove(&key);
                    if let (None, Some(legacy)) = (raw, attr(row, "probabiliity")) {
                        // Only accept the legacy spelling where the stored
                        // value and the original missing-key default agree.
                        // Other interpretations can change an actual roll.
                        if legacy != "100" {
                            unresolved.0.insert(key, legacy.to_owned());
                            m.remove(src);
                            continue;
                        }
                        raw = Some(legacy);
                    }
                }
                let raw = raw.ok_or_else(|| {
                    format!("{kind}2Gain: kart {id} missing probability for {src}")
                })?;
                match probability(raw) {
                    Some(p @ 1..=100) => {
                        m.insert(src.into(), (dst.into(), p));
                    }
                    _ => {
                        m.remove(src);
                    }
                }
            }
        }
    }
    Ok(unresolved)
}

#[test]
fn effective_reward_rows_preserve_regional_zero_and_reject_ambiguous_rolls() {
    let row = |id: &str, key: &str, value: &str, mode: Option<&str>| {
        let mut attrs = vec![
            ("kartId", id),
            ("firedItemIdx", "banana"),
            ("gainItemIdx", "booster"),
            (key, value),
        ];
        if let Some(mode) = mode {
            attrs.push(("gameType", mode));
        }
        json!({"name":"item", "attributes": attrs.into_iter().map(|(name,value)|
            json!({"name":name, "value":value})).collect::<Vec<_>>()})
    };
    let base = json!({"children":[
        row("1", "probabiliity", "100", None),
        row("2", "probabiliity", "50", None),
        row("3", "probability", "33", None),
        row("4", "probabiliity", "50", None),
        row("2", "probability", "25", Some("ItemTeam"))
    ]});
    let region = json!({"children":[
        row("3", "probability", "0", None),
        row("4", "probability", "0", None)
    ]});
    let docs = [("fired", base), ("fired", region)];
    let mut table = BTreeMap::new();
    let needed = BTreeSet::from(["banana".to_string()]);
    let issues = gains(&docs, "ItemIndi", &mut table).unwrap();
    issues.check(&[1, 3, 4], &needed).unwrap();
    issues
        .check(&[2], &BTreeSet::from(["rocket".to_string()]))
        .unwrap();
    assert!(issues
        .check(&[1, 2], &needed)
        .unwrap_err()
        .contains("kart 2"));
    assert_eq!(table[&1].fired["banana"], ("booster".into(), 100));
    for id in 2..=4 {
        assert!(table[&id].fired.is_empty());
    }
    let issues = gains(&docs, "ItemTeam", &mut table).unwrap();
    issues.check(&[2], &needed).unwrap();
    assert_eq!(table[&2].fired["banana"], ("booster".into(), 25));
    let mut wrong = row("1", "probabiliity", "100", None);
    wrong["attributes"][1]["name"] = json!("firingItemIdx");
    assert!(gains(
        &[("firing", json!({"children":[wrong]}))],
        "ItemIndi",
        &mut table
    )
    .is_err());
    let missing = row("1", "unrelated", "100", None);
    assert!(gains(
        &[("fired", json!({"children":[missing]}))],
        "ItemIndi",
        &mut table
    )
    .is_err());
}

#[test]
fn kart_conversion_rolls_and_region_override() {
    let mut b = Bonus::default();
    b.transforms
        .insert("rocket".into(), ("goldRocket".into(), 50));
    b.chance.insert("useTwoRocket".into(), 100);
    assert!(b.applies("useTwoRocket", 99));
    assert!(!b.applies("useTwoGoldRocket", 0));
    assert_eq!(b.convert("rocket", 49), "goldRocket");
    assert_eq!(b.convert("rocket", 50), "rocket");
    assert_eq!(canonical("Shild"), "shield");
    let mut table = BTreeMap::from([(1, b)]);
    let doc = json!({"children":[{"name":"item","attributes":[{"name":"kartId","value":"1"},{"name":"srcIdx","value":"rocket"},{"name":"probability","value":"0"},{"name":"gitType","value":"no_flag"}]}]});
    conversions(&doc, &mut table).unwrap();
    assert_eq!(table[&1].convert("rocket", 0), "rocket");
}

#[test]
fn ordinary_kart_conversions_include_unrestricted_rows() {
    let row = |kart: &str, src: &str, dst: &str, probability: &str, mode: Option<&str>| {
        let mut attrs = vec![
            ("kartId", kart),
            ("srcIdx", src),
            ("dstIdx", dst),
            ("probability", probability),
        ];
        if let Some(mode) = mode {
            attrs.push(("gitType", mode));
        }
        json!({"name":"item", "attributes":attrs.into_iter()
            .map(|(name,value)| json!({"name":name,"value":value})).collect::<Vec<_>>()})
    };
    let doc = json!({"children":[
        row("1", "waterBomb", "infectedBomb", "20", None),
        row("1", "banana", "waterMine", "100", Some("no_flag")),
        row("2", "banana", "mine", "100", None),
        row("2", "banana", "waterMine", "100", Some("bossOnly"))
    ]});
    let mut table = BTreeMap::new();
    conversions(&doc, &mut table).unwrap();
    assert_eq!(table[&1].convert("waterBomb", 19), "infectedBomb");
    assert_eq!(table[&1].convert("waterBomb", 20), "waterBomb");
    assert_eq!(table[&1].convert("banana", 99), "waterMine");
    assert_eq!(table[&2].convert("banana", 99), "mine");
}

#[test]
fn special_kart_water_conversion_and_resistance() {
    let mut bonus = Bonus::default();
    bonus.chance.insert("waterflyToWaterBomb".into(), 100);
    bonus
        .chance
        .insert("waterfly".into(), probability("20,80").unwrap());
    assert_eq!(bonus.convert("waterFly", 99), "waterFly");
    assert_eq!(bonus.fly_timer(Item::WaterFly), Some((Item::TimeBomb, 100)));
    assert!(bonus.resists("waterFly", 19));
    assert!(!bonus.resists("waterFly", 20));
    assert!(!bonus.resists("waterBomb", 0));
    assert_eq!(probability("-1,80"), None);
}
