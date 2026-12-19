//! ABI values for resource occurrence labels, including older projected inputs.
use serde::Serialize;
use serde_json::{value::RawValue, Number, Value};
use std::fmt;

#[derive(Clone, Serialize)]
#[serde(untagged)]
pub(crate) enum OccurrenceValue {
    Missing,
    Text(String),
    Number(Number),
    Flag(bool),
    External(Box<RawValue>),
}

impl OccurrenceValue {
    pub(crate) fn from_wire(value: &Value) -> Self {
        match value {
            Value::Null => Self::Missing,
            Value::String(value) => Self::Text(value.clone()),
            Value::Number(value) => Self::Number(value.clone()),
            Value::Bool(value) => Self::Flag(*value),
            _ => Self::External(
                RawValue::from_string(value.to_string()).expect("serializable occurrence value"),
            ),
        }
    }

    pub(crate) fn text(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl fmt::Display for OccurrenceValue {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => out.write_str("null"),
            Self::Text(text) => {
                out.write_str(&serde_json::to_string(text).map_err(|_| fmt::Error)?)
            }
            Self::Number(number) => number.fmt(out),
            Self::Flag(flag) => flag.fmt(out),
            Self::External(value) => out.write_str(value.get()),
        }
    }
}
