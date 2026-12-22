use super::*;
pub(super) fn read(c: &mut Client<'_>, table: &str) -> Result<Draws, String> {
    for lang in [c.region().to_lowercase(), "zz".to_owned()] {
        let path = format!("item/slot/itemProb_{table}@{lang}.bml");
        let Some(asset) = c.find_exact(&path)? else {
            continue;
        };
        let doc = read_pack_document(&asset.bytes)?;
        let mut tiers: [Vec<_>; 4] = Default::default();
        for row in rows(&doc, "item") {
            let name = canonical(required(row, "name")?);
            for (pool, col) in tiers
                .iter_mut()
                .zip(["toprank", "highrank", "midrank", "lowrank"])
            {
                let weight = number(row, col)
                    .filter(|&n| n <= 100)
                    .ok_or_else(|| format!("invalid {path} {name} {col}"))?;
                pool.extend(std::iter::repeat_n(name.clone(), weight as usize));
            }
        }
        if tiers.iter().any(Vec::is_empty) {
            return Err(format!("empty rank pool in {path}"));
        }
        return Ok(Draws { tiers });
    }
    Err(format!("missing probability table {table}"))
}
