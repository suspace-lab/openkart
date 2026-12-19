//! Portable KSV decoding and replay trajectory, timeline and presentation sampling.

use serde_json::{json, Value};

pub mod ghost;
pub mod krdata;
pub mod ksv;
pub mod scale;
pub mod timeline;

pub type Answer = Result<Value, String>;
pub fn error(s: &str) -> String {
    s.to_owned()
}
pub fn input(text: &str) -> Result<Value, String> {
    let mut value: Value = serde_json::from_str(text).map_err(|_| error("invalid replay JSON"))?;
    if value["$replayNetworkValue"] == true {
        let paths = value["negativeZeros"]
            .as_array()
            .ok_or_else(|| error("invalid replay JSON"))?
            .clone();
        for path in paths {
            let mut at = &mut value;
            for key in path
                .as_array()
                .ok_or_else(|| error("invalid replay JSON"))?
            {
                let key = key.as_str().ok_or_else(|| error("invalid replay JSON"))?;
                at = match at {
                    Value::Array(array) => array
                        .get_mut(
                            key.parse::<usize>()
                                .map_err(|_| error("invalid replay JSON"))?,
                        )
                        .ok_or_else(|| error("invalid replay JSON"))?,
                    Value::Object(object) => object
                        .get_mut(key)
                        .ok_or_else(|| error("invalid replay JSON"))?,
                    _ => return Err(error("invalid replay JSON")),
                };
            }
            if at.as_f64() != Some(0.) {
                return Err(error("invalid replay JSON"));
            }
            *at = json!(-0.);
        }
        return Ok(value
            .get_mut("value")
            .map(Value::take)
            .unwrap_or(Value::Null));
    }
    Ok(value)
}
