//! The starting item belongs to the vehicle. Cube draws and their conversions
//! are separate: the item stage receives a single, already selected item ID.
use super::*;

// The stock CN catalog lists the candidates in draw order. Keep only the
// gameplay mapping here. A pack test verifies the complete list against
// the shop text, without parsing localized descriptions on every room join.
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

pub(super) fn load(c: &mut Client<'_>, id: u16) -> Result<Vec<Item>, String> {
    if pool(id).is_empty() {
        return Ok(Vec::new());
    }
    if let Err(reason) = c.opening_catalog() {
        eprintln!("{reason} for kart {id}");
        return Ok(Vec::new());
    }
    // A shop label alone does not enable the feature on the stock kart.
    let Some(table) = crate::host::race_equipment::item_table(c, false)? else {
        return Ok(Vec::new());
    };
    let Some(model) = rows(&table, "kart")
        .find(|row| number(row, "id") == Some(id.into()))
        .and_then(|row| attr(row, "name"))
    else {
        return Ok(Vec::new());
    };
    if !eligible(c, model)? {
        return Ok(Vec::new());
    }
    Ok(pool(id).to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn candidates(effect: &str) -> Option<Vec<Item>> {
        use Item::*;
        let line = effect.split(['|', '\n']).find_map(|line| {
            let (_, list) = line.split_once("比赛开始时")?;
            let list = list
                .strip_prefix('可')
                .unwrap_or(list)
                .strip_prefix("获得")?;
            list.split_once("中的1种").map(|(list, _)| list)
        })?;
        let mut pool = Vec::new();
        for token in line.split(['，', ',']) {
            let label = token.trim().strip_prefix('[')?.strip_suffix(']')?.trim();
            let item = match label {
                "加速器" => Booster,
                "香蕉" | "香蕉皮" => Banana,
                "导弹" => Rocket,
                "黄金导弹" => GoldRocket,
                "乌云" => Cloud2,
                "大魔王" => Devil,
                "水炸弹" => WaterBomb,
                "定时水炸弹" => TimeBomb,
                "水苍蝇" => WaterFly,
                "冰冻水苍蝇" => SnowWaterFly,
                "毒性水苍蝇" => InfectedWaterFly,
                "水地雷" => WaterMine,
                "盾牌" => Shield,
                "黄金磁铁" => SuperMagnet,
                "符咒" => Talisman,
                _ => return None,
            };
            if !pool.contains(&item) {
                pool.push(item);
            }
        }
        Some(pool)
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
        c.opening_catalog()?;
        if let Some(other) = std::env::var_os("OPENKART_TEST_OTHER_DATA") {
            let mut other = Client::open_with_region(std::path::Path::new(&other), Region::Cn)?;
            assert!(other.opening_catalog().is_err());
            assert!(load(&mut other, 1555)?.is_empty());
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
                assert_eq!(load(&mut c, id)?, expected, "kart {id}");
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
        assert_eq!(load(&mut c, 1555)?, [Booster, Banana, Cloud2, WaterBomb]);
        assert_eq!(load(&mut c, 1513)?, [Rocket, Devil, Cloud2]);
        assert_eq!(load(&mut c, 1639)?, [Cloud2, Devil, Banana, WaterFly]);
        assert!(load(&mut c, 1605)?.is_empty());
        assert!(load(&mut c, 19)?.is_empty());
        Ok(())
    }
}
