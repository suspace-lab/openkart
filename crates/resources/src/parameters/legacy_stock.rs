//! Validated stock parameter overrides supplied by the caller.
use crate::Result;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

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
}
