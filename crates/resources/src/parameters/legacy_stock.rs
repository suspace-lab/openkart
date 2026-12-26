//! Validated stock parameter overrides and embedded legacy time-attack tables.
use crate::Result;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

const FIELDS: [&str; 25] = [
    "mass",
    "airFriction",
    "dragFactor",
    "forwardAccel",
    "backwardAccel",
    "gripBrake",
    "slipBrake",
    "maxSteerDeg",
    "steerConstraint",
    "frontGripFactor",
    "rearGripFactor",
    "driftTrigFactor",
    "driftTrigTime",
    "driftSlipFactor",
    "driftEscapeForce",
    "cornerDrawFactor",
    "driftLeanFactor",
    "steerLeanFactor",
    "driftMaxGauge",
    "normalBoosterTime",
    "teamBoosterTime",
    "transAccelFactor",
    "boostAccelFactor",
    "startBoosterTimeSpeed",
    "startForwardAccelSpeed",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StockFile {
    fields: Vec<String>,
    vehicles: Vec<(u16, String, [Vec<f64>; 4])>,
}

pub struct P872Stock {
    fields: Vec<String>,
    vehicles: BTreeMap<u16, (String, [[f32; 25]; 4])>,
}

impl P872Stock {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let StockFile { fields, vehicles } =
            serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        let expected: BTreeSet<_> = FIELDS.into_iter().collect();
        let actual: BTreeSet<_> = fields.iter().map(String::as_str).collect();
        if fields.len() != FIELDS.len() || actual != expected {
            return Err("expected each of the 25 P872 stock fields exactly once".into());
        }
        if vehicles.is_empty() {
            return Err("P872 stock has no vehicle rows".into());
        }
        let mut entries = BTreeMap::new();
        for (id, model, specs) in vehicles {
            if id > 779 || model.trim().is_empty() || model.trim() != model {
                return Err(format!("invalid P872 stock vehicle identity for item {id}"));
            }
            let mut converted = [[0.; 25]; 4];
            for (index, (out, spec)) in converted.iter_mut().zip(specs).enumerate() {
                if spec.len() != fields.len() {
                    return Err(format!(
                        "item {id} selector {} requires 25 values",
                        index + 1
                    ));
                }
                for (slot, value) in out.iter_mut().zip(spec) {
                    *slot = value as f32;
                    if !slot.is_finite() {
                        return Err(format!(
                            "item {id} selector {} has a non-finite float32 value",
                            index + 1
                        ));
                    }
                }
            }
            if entries.insert(id, (model, converted)).is_some() {
                return Err(format!("duplicate P872 stock item {id}"));
            }
        }
        Ok(Self {
            fields,
            vehicles: entries,
        })
    }

    pub fn fields_for(&self, id: u16, model: &str, selector: u8) -> Option<Map<String, Value>> {
        let (expected, specs) = self.vehicles.get(&id)?;
        if !expected.eq_ignore_ascii_case(model) {
            return None;
        }
        let spec = specs.get(usize::from(selector.checked_sub(1)?))?;
        Some(
            self.fields
                .iter()
                .cloned()
                .zip(spec.iter().map(|value| Value::from(f64::from(*value))))
                .collect(),
        )
    }
}

static EMBEDDED_P872: OnceLock<Result<P872Stock>> = OnceLock::new();

fn embedded_p872() -> Result<&'static P872Stock> {
    // Values follow the stock configuration for this release.
    EMBEDDED_P872
        .get_or_init(|| P872Stock::parse(include_bytes!("p872_time_attack_stock.json")))
        .as_ref()
        .map_err(Clone::clone)
}

/// The original P872 time-attack table. Returns `None` for identities that are
/// not present in the source table; callers can then keep the clean-room
/// baseline and its existing ghost restriction.
pub fn p872_fields(id: u16, model: &str, selector: u8) -> Result<Option<Map<String, Value>>> {
    Ok(embedded_p872()?.fields_for(id, model, selector))
}

#[derive(Deserialize)]
struct LegacyStockFile {
    p1141: LegacyStockTable,
    p1616: LegacyStockTable,
}

#[derive(Deserialize)]
struct LegacyStockTable {
    fields: Vec<String>,
    vehicles: Vec<(u16, String, [Vec<f64>; 3])>,
}

impl LegacyStockTable {
    fn validate(&self) -> Result<()> {
        if self.fields.is_empty()
            || self.fields.iter().any(|field| field.is_empty())
            || self.fields.iter().collect::<BTreeSet<_>>().len() != self.fields.len()
        {
            return Err("legacy stock schema has empty or duplicate fields".into());
        }
        let mut previous_id = None;
        for (id, model, specs) in &self.vehicles {
            if model.trim().is_empty() || model.trim() != model {
                return Err(format!("invalid legacy stock identity for item {id}"));
            }
            if previous_id.is_some_and(|previous| previous >= *id) {
                return Err(format!(
                    "legacy stock item ids are not strictly ordered at {id}"
                ));
            }
            previous_id = Some(*id);
            for (selector, spec) in specs.iter().enumerate() {
                if spec.len() != self.fields.len() {
                    return Err(format!(
                        "item {id} selector {} has {} values for {} fields",
                        selector + 1,
                        spec.len(),
                        self.fields.len()
                    ));
                }
                if spec.iter().any(|value| !(*value as f32).is_finite()) {
                    return Err(format!(
                        "item {id} selector {} has an invalid float32 value",
                        selector + 1
                    ));
                }
            }
        }
        Ok(())
    }

    fn fields_for(&self, id: u16, model: &str, selector: usize) -> Option<Map<String, Value>> {
        let index = self.vehicles.binary_search_by_key(&id, |row| row.0).ok()?;
        let (_, expected_model, specs) = &self.vehicles[index];
        if !expected_model.eq_ignore_ascii_case(model) {
            return None;
        }
        let spec = specs.get(selector)?;
        Some(
            self.fields
                .iter()
                .cloned()
                .zip(
                    spec.iter()
                        .map(|value| Value::from(f64::from(*value as f32))),
                )
                .collect(),
        )
    }
}

static LEGACY_STOCK: OnceLock<Result<LegacyStockFile>> = OnceLock::new();
static P2626_STOCK: OnceLock<Result<LegacyStockTable>> = OnceLock::new();

fn legacy_stock() -> Result<&'static LegacyStockFile> {
    // Values follow the stock configuration for this release.
    LEGACY_STOCK
        .get_or_init(|| {
            let tables: LegacyStockFile =
                serde_json::from_str(include_str!("legacy_time_attack.json"))
                    .map_err(|error| error.to_string())?;
            tables.p1141.validate()?;
            tables.p1616.validate()?;
            Ok(tables)
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// The P1141 CN pack includes older karts with its own S-series stock.
/// Keep these rows out of the general Classic lookup used by other packs.
pub fn p1141_stock(id: u16, model: &str, selector: u8) -> Result<StockRow> {
    use super::Era;
    let tables = legacy_stock()?;
    let index = usize::from(selector);
    if let Some(fields) = tables.p1141.fields_for(id, model, index) {
        return Ok(Some((Era::Classic, fields)));
    }
    static EARLY: OnceLock<Result<LegacyStockTable>> = OnceLock::new();
    Ok(
        embedded_table(&EARLY, include_str!("p1141_early_stock.json"))?
            .fields_for(id, model, index)
            .map(|fields| (Era::Origin, fields)),
    )
}

fn embedded_table(
    cache: &'static OnceLock<Result<LegacyStockTable>>,
    data: &'static str,
) -> Result<&'static LegacyStockTable> {
    cache
        .get_or_init(|| {
            let table: LegacyStockTable =
                serde_json::from_str(data).map_err(|error| error.to_string())?;
            table.validate()?;
            Ok(table)
        })
        .as_ref()
        .map_err(Clone::clone)
}

pub type StockRow = Option<(super::Era, Map<String, Value>)>;

pub fn p1243_stock(id: u16, model: &str, selector: u8) -> Result<StockRow> {
    static STOCK: OnceLock<Result<LegacyStockTable>> = OnceLock::new();
    Ok(embedded_table(&STOCK, include_str!("p1243_stock.json"))?
        .fields_for(id, model, usize::from(selector))
        .map(|fields| (super::Era::Peak, fields)))
}

/// Keep pack-specific S grades separate from the generic driving-era lookup.
pub fn p1616_stock(id: u16, model: &str, selector: u8) -> Result<StockRow> {
    use super::Era;
    if let Some(fields) = stock_fields(Era::Wide, id, model, selector)? {
        return Ok(Some((Era::Wide, fields)));
    }
    static EARLY: OnceLock<Result<LegacyStockTable>> = OnceLock::new();
    Ok(
        embedded_table(&EARLY, include_str!("p1616_early_stock.json"))?
            .fields_for(id, model, usize::from(selector))
            .map(|fields| (Era::Peak, fields)),
    )
}

fn p2626_stock() -> Result<&'static LegacyStockTable> {
    embedded_table(&P2626_STOCK, include_str!("p2626_stock.json"))
}

/// Resolve one legacy TA stock row. `selector` is the zero-based S1/S2/S3
/// index for P1141, P1243, P1616, and P2626; P872 uses its 1..=4 license selector.
pub fn legacy_time_attack_fields(
    profile: &str,
    id: u16,
    internal_id: &str,
    selector: u8,
) -> Result<Option<Map<String, Value>>> {
    use super::Era;
    let era = match profile {
        "p872" => Era::Origin,
        "p1141" => return Ok(p1141_stock(id, internal_id, selector)?.map(|(_, fields)| fields)),
        "p1243" => return Ok(p1243_stock(id, internal_id, selector)?.map(|(_, fields)| fields)),
        "p1616" => return Ok(p1616_stock(id, internal_id, selector)?.map(|(_, fields)| fields)),
        "p2626" => Era::Dual,
        _ => return Err(format!("unknown legacy stock profile {profile:?}")),
    };
    stock_fields(era, id, internal_id, selector)
}

/// A missing historical row leaves the pack body and speed baseline intact.
pub fn stock_fields(
    era: super::Era,
    id: u16,
    internal_id: &str,
    selector: u8,
) -> Result<Option<Map<String, Value>>> {
    use super::Era;
    let index = usize::from(selector);
    Ok(match era {
        Era::Origin => p872_fields(id, internal_id, selector)?,
        Era::Classic => legacy_stock()?.p1141.fields_for(id, internal_id, index),
        Era::Wide => legacy_stock()?.p1616.fields_for(id, internal_id, index),
        Era::Dual => p2626_stock()?.fields_for(id, internal_id, index),
        Era::WidePack | Era::Modern => None,
        Era::Auto | Era::Peak => return Err("resolve era before looking up stock".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn stock() -> Value {
        let specs: [[f64; 25]; 4] = std::array::from_fn(|speed| {
            std::array::from_fn(|field| (speed * 25 + field) as f64 + 0.12345)
        });
        json!({"fields": FIELDS, "vehicles": [[42, "sampleKart", specs]]})
    }

    fn parse(value: &Value) -> Result<P872Stock> {
        P872Stock::parse(&serde_json::to_vec(value).unwrap())
    }

    #[test]
    fn extracts_only_an_exact_identity_and_selector_with_float32_values() {
        let table = parse(&stock()).unwrap();
        for speed in 1..=4 {
            let fields = table.fields_for(42, "SAMPLEKART", speed).unwrap();
            let expected = (f64::from((speed - 1) * 25) + 0.12345) as f32;
            assert_eq!(fields["mass"], json!(f64::from(expected)));
            assert_eq!(fields.len(), 25);
        }
        assert!(table.fields_for(42, "different", 4).is_none());
        assert!(table.fields_for(43, "sampleKart", 4).is_none());
        assert!(table.fields_for(42, "sampleKart", 0).is_none());
        assert!(table.fields_for(42, "sampleKart", 5).is_none());
    }

    #[test]
    fn rejects_duplicate_schema_rows_and_unrepresentable_values() {
        let mut data = stock();
        data["fields"][0] = data["fields"][1].clone();
        assert!(parse(&data).is_err());
        let mut data = stock();
        let row = data["vehicles"][0].clone();
        data["vehicles"].as_array_mut().unwrap().push(row);
        assert!(parse(&data).is_err());
        let mut data = stock();
        data["vehicles"][0][2][0][0] = json!(1e100);
        assert!(parse(&data).is_err());
        data["vehicles"][0][2][0].as_array_mut().unwrap().pop();
        assert!(parse(&data).is_err());
    }

    #[test]
    fn early_s_series_rows_are_pack_specific() {
        use super::super::Era;
        for (id, model, force) in [
            (5, "burst5", 2500.),
            (10, "saber5", 2490.),
            (15, "cotton5", 2490.),
            (25, "marathon5", 2510.),
            (20, "solid5", 2495.),
        ] {
            let (policy, fields) = p1141_stock(id, model, 1).unwrap().unwrap();
            assert_eq!(policy, Era::Origin);
            assert_eq!(fields["forwardAccel"], force);
            assert_eq!(fields.len(), 30);
            assert!(stock_fields(Era::Classic, id, model, 1).unwrap().is_none());
            for (profile, count) in [("p1243", 29), ("p1616", 32)] {
                let row = legacy_time_attack_fields(profile, id, model, 1)
                    .unwrap()
                    .unwrap();
                assert_eq!(row.len(), count);
                assert_eq!(row["forwardAccel"], force);
                assert!(legacy_time_attack_fields(profile, id, model, 3)
                    .unwrap()
                    .is_none());
                assert!(legacy_time_attack_fields(profile, id, "other", 1)
                    .unwrap()
                    .is_none());
            }
            assert!(p1141_stock(id, model, 3).unwrap().is_none());
        }
        assert!(p1141_stock(5, "solid5", 1).unwrap().is_none());
    }

    #[test]
    fn embedded_legacy_tables_match_the_reference_vehicle_rows() {
        let p872 = p872_fields(82, "cotton6", 1).unwrap().unwrap();
        assert_eq!(p872["startForwardAccelSpeed"], 2000.0);
        assert_eq!(
            p872_fields(82, "cotton6", 4).unwrap().unwrap()["startForwardAccelSpeed"],
            2700.0
        );

        let p1141 = legacy_time_attack_fields("p1141", 544, "monster10", 0)
            .unwrap()
            .unwrap();
        assert_eq!(p1141["cornerDrawFactor"], f64::from(0.271_f32));
        assert_eq!(p1141["transAccelFactor"], f64::from(1.71_f32));
        assert!(legacy_time_attack_fields("p1141", 544, "cotton13", 0)
            .unwrap()
            .is_none());

        let tables = legacy_stock().unwrap();
        assert_eq!(tables.p1141.vehicles.len(), 79);
        assert_eq!(tables.p1616.vehicles.len(), 259);
        let p2626 = p2626_stock().unwrap();
        assert_eq!(p2626.fields.len(), 47);
        assert_eq!(p2626.vehicles.len(), 347);
    }
}
