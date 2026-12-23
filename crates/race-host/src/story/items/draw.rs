use super::*;

pub(super) fn read(c: &mut Client<'_>, table: &str) -> Result<Draws, String> {
    // Prefer the explicit leader table, including its shared locale. A
    // malformed selected file is an error, never a reason to switch formats.
    let older = match table {
        "indi2" => Some("indi"),
        "team2" => Some("team"),
        _ => None,
    };
    for key in std::iter::once(table).chain(older) {
        for lang in [c.region().to_lowercase(), "zz".to_owned()] {
            let path = format!("item/slot/itemProb_{key}@{lang}.bml");
            if let Some(asset) = c.find_exact(&path)? {
                let doc = read_pack_document(&asset.bytes)?;
                return parse(&doc, &path, key != table);
            }
        }
    }
    Err(format!("missing probability table {table}"))
}

fn parse(doc: &Value, path: &str, three_ranks: bool) -> Result<Draws, String> {
    let mut tiers: [Vec<_>; 4] = Default::default();
    for row in rows(doc, "item") {
        let name = canonical(required(row, "name")?);
        if three_ranks && attr(row, "toprank").is_some() {
            return Err(format!("unexpected toprank in {path}"));
        }
        for (pool, col) in tiers
            .iter_mut()
            .zip(["toprank", "highrank", "midrank", "lowrank"])
        {
            // Older ordinary pools are sparse. A missing cell contributes
            // nothing, but each complete rank must still total 100.
            if three_ranks && attr(row, col).is_none() {
                continue;
            }
            let weight = number(row, col)
                .filter(|&n| n <= 100)
                .ok_or_else(|| format!("invalid {path} {name} {col}"))?;
            pool.extend(std::iter::repeat_n(name.clone(), weight as usize));
        }
    }
    if three_ranks {
        if tiers[1..].iter().any(|pool| pool.len() != 100) {
            return Err(format!("invalid three-rank weights in {path}"));
        }
        // The leader draws from the high group when no separate leader
        // tier exists. Keep the same weighted draw and distance bands.
        tiers[0] = tiers[1].clone();
    }
    if tiers.iter().any(Vec::is_empty) {
        return Err(format!("empty rank pool in {path}"));
    }
    Ok(Draws { tiers })
}

#[test]
fn ordinary_rank_tables_keep_sparse_and_explicit_leader_contracts_separate() {
    let row = |name, col, n| {
        json!({"name":"item","attributes":[
            {"name":"name","value":name},{"name":col,"value":n}
        ]})
    };
    let mut doc = json!({"children":[row("banana","highrank","100"),row("rocket","midrank","100"),row("shield","lowrank","100")]});
    let pools = parse(&doc, "old", true).unwrap().tiers;
    assert_eq!(pools[0], pools[1]);
    assert_eq!(pools[1][99], "banana");
    assert_eq!(pools[2][99], "rocket");
    assert_eq!(pools[3][99], "shield");
    assert!(parse(&doc, "new", false).is_err());
    for value in ["99", "invalid", "101"] {
        doc["children"][0]["attributes"][1]["value"] = json!(value);
        assert!(parse(&doc, "old", true).is_err());
    }
    doc["children"][0]["attributes"][1]["value"] = json!("100");
    doc["children"][0]["attributes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"toprank","value":"0"}));
    assert!(parse(&doc, "old", true).is_err());
}
