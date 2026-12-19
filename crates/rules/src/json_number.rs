//! Integer deserializers accept integral JSON numbers regardless of spelling:
//! Rust producers may encode an exact integer as `0.0`, so integer fields validate
//! value and range rather than lexical form.
use serde_json::Value;

pub fn u32(value: &Value) -> Option<u32> {
    let value = value.as_f64()?;
    (value.is_finite() && value.fract() == 0. && value >= 0. && value <= u32::MAX as f64)
        .then_some(value as u32)
}

pub(crate) fn deserialize_u32<'de, D: serde::Deserializer<'de>>(input: D) -> Result<u32, D::Error> {
    use serde::Deserialize;
    let number = Value::deserialize(input)?;
    if let Some(value) = u32(&number) {
        return Ok(value);
    }
    // Keep serde's error for wrong types and out-of-range integers.
    u32::deserialize(number).map_err(serde::de::Error::custom)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn json_unsigned_integer_semantics_do_not_depend_on_float_spelling() {
        for value in [
            json!(0),
            json!(0.0),
            json!(1),
            json!(1.0),
            json!(4294967295u64),
            json!(4294967295.0),
        ] {
            assert_eq!(u32(&value), Some(value.as_f64().unwrap() as u32));
        }
        for value in [
            json!(-1),
            json!(-0.5),
            json!(0.25),
            json!(4294967296u64),
            json!(1e100),
            json!("0"),
            json!(null),
            json!(false),
        ] {
            assert_eq!(u32(&value), None);
        }
    }
}
