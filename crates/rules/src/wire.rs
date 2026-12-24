use serde_json::Value;
#[cfg(test)]
use std::collections::BTreeMap;

/// Read non-null rows keyed by canonical decimal IDs.
#[cfg(test)]
pub(crate) fn by_id<T>(wire: &Value, read: impl Fn(&Value) -> T) -> BTreeMap<i32, T> {
    wire.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            let item: i32 = key.parse().ok()?;
            (item.to_string() == *key && !value.is_null()).then(|| (item, read(value)))
        })
        .collect()
}

pub(crate) fn err(value: impl ToString) -> String {
    value.to_string()
}
/// Fields that carry defaults opt into the appropriate conversion at decode time.
/// Exact integer identities use `json_number` instead.
pub fn number_or_zero(value: &Value) -> f64 {
    value.as_f64().unwrap_or(0.)
}
pub fn boolean_or_nonzero(value: &Value) -> bool {
    value
        .as_bool()
        .unwrap_or_else(|| number_or_zero(value) != 0.)
}
pub fn boolean_or_false(value: &Value) -> bool {
    value.as_bool().unwrap_or(false)
}
pub fn text_or_empty(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}
pub(crate) use openkart_simulation::app_runtime::number_word as tick;
pub fn decode_numbers(value: &mut Value) {
    match value {
        Value::String(s) if s == "$native-negative-zero" => {
            *value = Value::Number(serde_json::Number::from_f64(-0.).unwrap())
        }
        Value::Array(items) => items.iter_mut().for_each(decode_numbers),
        Value::Object(items) => items.values_mut().for_each(decode_numbers),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_boundary_keeps_negative_zero_and_opaque_payload_fields() {
        let mut source: Value = serde_json::from_str(
            r#"{
            "op":"authoritative",
            "elapsedMs":"$native-negative-zero",
            "listener":{"id":"extension","fields":["$native-negative-zero",false,{"someKey":42}]}
        }"#,
        )
        .unwrap();
        decode_numbers(&mut source);
        let crate::race_lifecycle::LifecycleCommand::Authoritative { elapsed_ms } =
            crate::race_lifecycle::LifecycleCommand::from_wire(&source).unwrap()
        else {
            panic!("expected authoritative command");
        };
        assert_eq!(elapsed_ms.to_bits(), (-0.0_f64).to_bits());
        assert_eq!(source["listener"]["id"], "extension");
        assert_eq!(source["listener"]["fields"][2]["someKey"], 42);
        assert_eq!(
            source["listener"]["fields"][0].as_f64().unwrap().to_bits(),
            (-0.0_f64).to_bits(),
        );
        assert!(serde_json::from_str::<Value>(r#"{"elapsedMs":NaN}"#).is_err());
        source["op"] = Value::String("unregistered".into());
        assert!(crate::race_lifecycle::LifecycleCommand::from_wire(&source).is_err());
    }

    #[test]
    fn legacy_switches_keep_their_own_defaults_at_decode_time() {
        let value: Value = serde_json::from_str(
            r#"{"negativeZero":"$native-negative-zero","number":-1,"boolean":false}"#,
        )
        .unwrap();
        let mut value = value;
        decode_numbers(&mut value);
        assert_eq!(
            number_or_zero(&value["negativeZero"]).to_bits(),
            (-0.0_f64).to_bits()
        );
        assert!(!boolean_or_nonzero(&value["negativeZero"]));
        assert!(boolean_or_nonzero(&value["number"]));
        assert!(!boolean_or_false(&value["number"]));
        assert!(!boolean_or_nonzero(&value["boolean"]));
        assert_eq!(text_or_empty(&value["number"]), "");
        assert_eq!(crate::json_number::u32(&value["negativeZero"]), Some(0));
        assert_eq!(crate::json_number::u32(&value["number"]), None);
    }
}
