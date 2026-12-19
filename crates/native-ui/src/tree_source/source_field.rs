//! Canonical comparison for accepted authored and compiled source fields.
use serde_json::{Map, Number, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SourceField(Box<[u8]>);

pub(crate) type SourceMetadata = BTreeMap<String, SourceField>;

pub(crate) fn source_metadata(values: &Map<String, Value>) -> SourceMetadata {
    values
        .iter()
        .map(|(key, value)| (key.clone(), SourceField::read(value)))
        .collect()
}

pub(crate) trait SourceFieldValue {
    fn encode(&self, out: &mut SourceFieldWriter);
}

impl SourceField {
    pub(crate) fn read(value: &impl SourceFieldValue) -> Self {
        let mut out = SourceFieldWriter(Vec::new());
        value.encode(&mut out);
        Self(out.0.into_boxed_slice())
    }
}

pub(crate) struct SourceFieldWriter(Vec<u8>);

impl SourceFieldWriter {
    fn length(&mut self, size: usize) {
        self.0.extend((size as u64).to_le_bytes());
    }

    fn string(&mut self, value: &str) {
        self.length(value.len());
        self.0.extend(value.as_bytes());
    }

    fn null(&mut self) {
        self.0.push(0);
    }

    fn number(&mut self, value: f64) {
        self.0.push(3);
        // Serialize the exact f64 bits, including signed zero.
        self.0.extend(value.to_bits().to_le_bytes());
    }

    fn sequence(&mut self, size: usize) {
        self.0.push(5);
        self.length(size);
    }

    pub(crate) fn object(&mut self, size: usize) {
        self.0.push(6);
        self.length(size);
    }

    pub(crate) fn field(&mut self, key: &str, value: &(impl SourceFieldValue + ?Sized)) {
        self.string(key);
        value.encode(self);
    }
}

impl SourceFieldValue for SourceField {
    fn encode(&self, out: &mut SourceFieldWriter) {
        out.0.extend_from_slice(&self.0);
    }
}

impl SourceFieldValue for bool {
    fn encode(&self, out: &mut SourceFieldWriter) {
        out.0.push(if *self { 2 } else { 1 });
    }
}

impl SourceFieldValue for usize {
    fn encode(&self, out: &mut SourceFieldWriter) {
        out.number(*self as f64);
    }
}

impl SourceFieldValue for Value {
    fn encode(&self, out: &mut SourceFieldWriter) {
        match self {
            Self::Null => out.null(),
            Self::Bool(value) => value.encode(out),
            Self::Number(value) => value.encode(out),
            Self::String(value) => value.encode(out),
            Self::Array(values) => values.encode(out),
            Self::Object(values) => {
                out.object(values.len());
                for (key, value) in values {
                    out.field(key, value);
                }
            }
        }
    }
}

impl SourceFieldValue for Number {
    fn encode(&self, out: &mut SourceFieldWriter) {
        out.number(self.as_f64().unwrap_or(f64::NAN));
    }
}

impl SourceFieldValue for f64 {
    fn encode(&self, out: &mut SourceFieldWriter) {
        if self.is_finite() {
            out.number(*self);
        } else {
            // The compiled representation uses null for these values.
            out.null();
        }
    }
}

impl SourceFieldValue for str {
    fn encode(&self, out: &mut SourceFieldWriter) {
        out.0.push(4);
        out.string(self);
    }
}

impl SourceFieldValue for String {
    fn encode(&self, out: &mut SourceFieldWriter) {
        self.as_str().encode(out);
    }
}

impl<T: SourceFieldValue> SourceFieldValue for Option<T> {
    fn encode(&self, out: &mut SourceFieldWriter) {
        match self {
            Some(value) => value.encode(out),
            None => out.null(),
        }
    }
}

impl<T: SourceFieldValue> SourceFieldValue for [T] {
    fn encode(&self, out: &mut SourceFieldWriter) {
        out.sequence(self.len());
        for value in self {
            value.encode(out);
        }
    }
}

impl<T: SourceFieldValue> SourceFieldValue for Vec<T> {
    fn encode(&self, out: &mut SourceFieldWriter) {
        self.as_slice().encode(out);
    }
}

impl<T: SourceFieldValue> SourceFieldValue for BTreeMap<String, T> {
    fn encode(&self, out: &mut SourceFieldWriter) {
        out.object(self.len());
        for (key, value) in self {
            out.field(key, value);
        }
    }
}

impl<T: SourceFieldValue> SourceFieldValue for BTreeMap<char, T> {
    fn encode(&self, out: &mut SourceFieldWriter) {
        out.object(self.len());
        for (key, value) in self {
            out.field(key.encode_utf8(&mut [0; 4]), value);
        }
    }
}
