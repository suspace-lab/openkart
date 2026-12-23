//! The starting item belongs to the vehicle. Cube draws and their conversions
//! are separate: the item stage receives a single, already selected item ID.
use super::*;

// The stock CN catalog lists the candidates in draw order. Keep only the
// gameplay mapping here. A pack test verifies the complete list against
// the shop text. Unsupported rows never supply guessed choices.
fn pool(id: u16) -> &'static [Item] {
    use Item::*;
    match id {
        1513 => &[Rocket, Devil, Cloud2],
        1522 => &[WaterBomb, Booster, Banana, Cloud2],
        1524 | 1557 | 1563 | 1569 | 1571 | 1601 | 1607 | 1630 | 1633 | 1638 => {
            &[Booster, Banana, Devil, Rocket]
        }
        1526 => &[Booster, Devil, Cloud2, WaterBomb],
        1536 | 1573 | 1579 | 1591 => &[Booster, Devil, Banana, WaterBomb],
        1543 => &[Booster, Banana, Cloud2, Shield],
        1548 => &[WaterFly, Banana, Booster, Cloud2],
        1551 | 1554 => &[Booster, Banana, Cloud2, Rocket],
        1555 | 1592 | 1593 | 1594 | 1597 | 1610 | 1631 => &[Booster, Banana, Cloud2, WaterBomb],
        1561 => &[Booster, WaterMine, Cloud2, Devil],
        1565 => &[Booster, Banana, Devil, Talisman],
        1567 => &[Booster, Banana, Devil, WaterBomb],
        1575 => &[Booster, Devil, Banana, InfectedWaterFly],
        1581 | 1620 | 1622 => &[Booster, Devil, Banana, Rocket],
        1585 | 1639 => &[Cloud2, Devil, Banana, WaterFly],
        1588 => &[Booster, Devil, Cloud2, GoldRocket],
        1590 => &[Booster, Devil, Banana, Shield],
        1600 => &[Booster, Banana, Cloud2, SuperMagnet],
        1612 | 1625 => &[Booster, Cloud2, Devil, Rocket],
        1613 | 1635 => &[Booster, Banana, Devil, Shield],
        1615 => &[Booster, Banana, Devil, GoldRocket],
        1627 => &[Booster, Banana, Cloud2, TimeBomb],
        1637 => &[Booster, Banana, Devil, SnowWaterFly],
        _ => &[],
    }
}

fn eligible(c: &mut Client<'_>, model: &str) -> Result<bool, String> {
    let Some((_, bytes)) = c.find_parameter(&format!("kart_/{}", token(model)?))? else {
        return Ok(false);
    };
    let root = read_pack_document(&bytes)?;
    let body = if root["name"] == "BodyParam" {
        &root
    } else if let Some(body) = rows(&root, "BodyParam").next() {
        body
    } else {
        return Ok(false);
    };
    Ok(number(body, "defaultExceedType") == Some(1))
}

// Validate only the selected skills, once per grid. An index identifies a
// distribution, not the winning shop, model and parameter rows after mounts.
pub(super) fn load(c: &mut Client<'_>, ids: &[u16]) -> Result<BTreeMap<u16, Vec<Item>>, String> {
    let mut selected = ids
        .iter()
        .copied()
        .filter(|&id| !pool(id).is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .peekable();
    let Some(&first) = selected.peek() else {
        return Ok(BTreeMap::new());
    };
    let unavailable = |reason: &str| format!("Opening item unavailable for kart {first}: {reason}");
    if c.region() != "cn" || c.pack_region() != "cn" {
        return Err(unavailable("requires CN opening item definitions"));
    }
    let bytes = c
        .find("zeta_/cn/shop/data/item.kml")
        .map_err(|e| unavailable(&e))?
        .ok_or_else(|| unavailable("missing CN shop definitions"))?;
    let shop = openkart_resources::text_shop_xml(&bytes).map_err(|e| unavailable(&e))?;
    let table = crate::host::race_equipment::item_table(c, false)
        .map_err(|e| unavailable(&e))?
        .ok_or_else(|| unavailable("missing kart table"))?;
    selected
        .map(|id| {
            let items = verify(c, id, &shop, &table)
                .map_err(|reason| format!("Opening item unavailable for kart {id}: {reason}"))?;
            Ok((id, items))
        })
        .collect()
}

fn verify(c: &mut Client<'_>, id: u16, shop: &Value, table: &Value) -> Result<Vec<Item>, String> {
    let mut models = rows(table, "kart").filter(|r| number(r, "id") == Some(id.into()));
    let model = models
        .next()
        .and_then(|r| attr(r, "name"))
        .ok_or("missing kart model")?;
    if models.next().is_some() {
        return Err("ambiguous kart model".into());
    }
    if !eligible(c, model)? {
        return Err("missing eligible BodyParam (defaultExceedType=1)".into());
    }
    let mut listings = rows(shop, "item")
        .filter(|r| number(r, "itemCatId") == Some(3) && number(r, "itemId") == Some(id.into()));
    let effect = listings
        .next()
        .and_then(|r| attr(r, "itemEffect"))
        .ok_or("missing shop effect")?;
    if listings.next().is_some() {
        return Err("ambiguous shop effect".into());
    }
    confirmed_pool(id, effect)
}

fn confirmed_pool(id: u16, effect: &str) -> Result<Vec<Item>, String> {
    candidates(effect)
        .filter(|items| !items.is_empty() && items == pool(id))
        .ok_or_else(|| "unsupported opening choices or draw order".into())
}

// Keep localized shop syntax separate from the allowed per-kart order.
// The dictionary is part of the reader, never supplied by the selected pack.
#[derive(serde::Deserialize)]
struct OpeningText {
    start: String,
    optional: String,
    receive: String,
    one_of: String,
    separator: char,
    labels: BTreeMap<String, Item>,
}

fn candidates(effect: &str) -> Option<Vec<Item>> {
    static TEXT: std::sync::OnceLock<OpeningText> = std::sync::OnceLock::new();
    let text = TEXT.get_or_init(|| {
        serde_json::from_str(include_str!("opening.cn.json")).expect("valid CN opening item labels")
    });
    let mut lines = effect.split(['|', '\n']).filter_map(|line| {
        let (_, list) = line.split_once(&text.start)?;
        let list = list
            .strip_prefix(&text.optional)
            .unwrap_or(list)
            .strip_prefix(&text.receive)?;
        list.split_once(&text.one_of).map(|(list, _)| list)
    });
    let line = lines.next()?;
    if lines.next().is_some() {
        return None;
    }
    let mut pool = Vec::new();
    for token in line.split([text.separator, ',']) {
        let label = token.trim().strip_prefix('[')?.strip_suffix(']')?.trim();
        let item = *text.labels.get(label)?;
        if !pool.contains(&item) {
            pool.push(item);
        }
    }
    Some(pool)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Region;
    #[test]
    fn require_exact_pool_order_and_one_listing() {
        let line = "比赛开始时可获得[导弹]，[大魔王]，[乌云]中的1种";
        assert_eq!(confirmed_pool(1513, line).unwrap(), pool(1513));
        for invalid in [
            format!("{line}|{line}"),
            "比赛开始时可获得[大魔王]，[导弹]，[乌云]中的1种".into(),
            line.replace("导弹", "未知"),
        ] {
            assert!(confirmed_pool(1513, &invalid).is_err());
        }
        assert!(confirmed_pool(1555, line).is_err());
    }

    #[test]
    fn only_one_explicit_starting_choice_is_supported() {
        assert_eq!(
            candidates("比赛开始时可获得[香蕉皮]，[香蕉]，[乌云]中的1种|防御[导弹]"),
            Some(vec![Item::Banana, Item::Cloud2])
        );
        for line in [
            "比赛开始时获得[香蕉]，[未知]中的1种",
            "比赛开始时获得[香蕉]，[导弹]中的2种",
            "被攻击时获得[导弹]中的1种",
        ] {
            assert_eq!(candidates(line), None);
        }
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn opening_catalog_matches_stock_karts() -> Result<(), String> {
        let dir = std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
        let mut c = Client::open_with_region(&dir, Region::Cn)?;
        if let Some(other) = std::env::var_os("OPENKART_TEST_OTHER_DATA") {
            let mut other = Client::open_with_region(std::path::Path::new(&other), Region::Cn)?;
            let common = (0..=1631)
                .filter(|&id| !pool(id).is_empty())
                .collect::<Vec<_>>();
            assert_eq!(common.len(), 42);
            assert_eq!(load(&mut other, &common)?, load(&mut c, &common)?);
            for id in [1633, 1635, 1637, 1638, 1639] {
                assert!(load(&mut other, &[id])
                    .unwrap_err()
                    .contains(&id.to_string()));
            }
        }
        use Item::*;
        let bytes = c.find("zeta_/cn/shop/data/item.kml")?.unwrap();
        let shop = openkart_resources::text_shop_xml(&bytes)?;
        let table = crate::host::race_equipment::item_table(&mut c, false)?.unwrap();
        let mut count = 0;
        for row in rows(&shop, "item").filter(|r| number(r, "itemCatId") == Some(3)) {
            let Some(expected) = attr(row, "itemEffect").and_then(candidates) else {
                continue;
            };
            let id = number(row, "itemId").unwrap() as u16;
            let kart = rows(&table, "kart")
                .find(|r| number(r, "id") == Some(id.into()))
                .unwrap();
            if eligible(&mut c, required(kart, "name")?)? {
                assert_eq!(verify(&mut c, id, &shop, &table)?, expected, "kart {id}");
                count += 1;
            } else {
                assert!(pool(id).is_empty());
            }
        }
        assert_eq!(count, 47);
        assert_eq!(
            (0..=u16::MAX).filter(|&id| !pool(id).is_empty()).count(),
            count
        );
        let loaded = load(&mut c, &[1555, 1513, 1639, 1605, 19])?;
        assert_eq!(loaded[&1555], [Booster, Banana, Cloud2, WaterBomb]);
        assert_eq!(loaded[&1513], [Rocket, Devil, Cloud2]);
        assert_eq!(loaded[&1639], [Cloud2, Devil, Banana, WaterFly]);
        assert_eq!(loaded.len(), 3);
        Ok(())
    }
}
