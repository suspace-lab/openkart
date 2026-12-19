//! Material identity retains the canonical comparison bytes, including ordered
//! object fields, expanded Object47/Typed27 links and the decimal number spelling.
use super::{AssetGraph, ObjectRef};
use crate::AssetField;
use serde::ser::{
    self, Impossible, Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeTuple,
    SerializeTupleStruct, Serializer,
};
use serde_json::Value;
use smallvec::SmallVec;
use std::{fmt, ops::Range};

const RECURSION: &str = "Raw material key recursion";
const MAX_DEPTH: usize = 1024;

type Result<T> = std::result::Result<T, KeyError>;

#[derive(Clone, Copy, Debug)]
struct KeyError(&'static str);

impl fmt::Display for KeyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

impl std::error::Error for KeyError {}
impl ser::Error for KeyError {
    fn custom<T: fmt::Display>(_: T) -> Self {
        Self("Raw material key serialization")
    }
}

pub struct MaterialKey<'a> {
    graph: &'a AssetGraph,
    bytes: Vec<u8>,
    sorted: Vec<u8>,
}

impl<'a> MaterialKey<'a> {
    pub fn new(graph: &'a AssetGraph, reversed: bool) -> Self {
        Self {
            graph,
            bytes: if reversed {
                b"true|".to_vec()
            } else {
                b"false|".to_vec()
            },
            sorted: Vec::new(),
        }
    }

    pub fn object(&mut self, id: u16) -> std::result::Result<(), &'static str> {
        self.object_at(id, 0).map_err(|err| err.0)?;
        self.bytes.push(b'|');
        Ok(())
    }

    pub fn edited(&mut self, value: &Value) -> std::result::Result<(), &'static str> {
        self.edited_at(value, 0).map_err(|err| err.0)?;
        self.bytes.push(b'|');
        Ok(())
    }

    pub fn number(&mut self, value: f64) {
        self.append_number(value);
        self.bytes.push(b'|');
    }

    pub fn literal(&mut self, encoded: &'static str) {
        self.bytes.extend_from_slice(encoded.as_bytes());
        self.bytes.push(b'|');
    }

    pub fn finish(self) -> String {
        String::from_utf8(self.bytes).expect("material key emits UTF-8")
    }

    fn check(depth: usize) -> Result<()> {
        if depth > MAX_DEPTH {
            Err(KeyError(RECURSION))
        } else {
            Ok(())
        }
    }

    fn append_number(&mut self, value: f64) {
        if value.is_finite() {
            self.bytes
                .extend_from_slice(ryu_js::Buffer::new().format(value).as_bytes());
        } else {
            self.bytes.extend_from_slice(b"null");
        }
    }

    fn string(&mut self, value: &str, error: &'static str) -> Result<()> {
        serde_json::to_writer(&mut self.bytes, value).map_err(|_| KeyError(error))
    }

    fn native_at(&mut self, value: &impl Serialize, depth: usize) -> Result<()> {
        Self::check(depth)?;
        value.serialize(Encoder { key: self, depth })?;
        Ok(())
    }

    fn object_at(&mut self, id: u16, depth: usize) -> Result<()> {
        let graph = self.graph;
        match graph
            .object_ref(id)
            .ok_or(KeyError("Asset graph object reference is dangling"))?
        {
            ObjectRef::TrackRecord(record) => self.native_at(record, depth),
            ObjectRef::ModelRecord(record) => self.native_at(record, depth),
            ObjectRef::Track(node) => self.native_at(node, depth),
            ObjectRef::Model(node) => self.native_at(node, depth),
            ObjectRef::Course(course) => self.native_at(course, depth),
            ObjectRef::Placement(placement) => {
                self.native_at(&placement.wire(graph.road_records(id)), depth)
            }
            ObjectRef::Projected(row) if graph.road_records(id).is_none() => {
                self.edited_at(row, depth)
            }
            ObjectRef::Projected(_) => self.edited_at(
                graph.object(id).expect("validated edited road identity"),
                depth,
            ),
        }
    }

    fn field_at(&mut self, id: u16, depth: usize) -> Result<()> {
        let graph = self.graph;
        match graph
            .typed_field(id)
            .ok_or(KeyError("Asset graph field reference is dangling"))?
        {
            AssetField::Data(value) => self.edited_at(value, depth),
            field => self.native_at(field, depth),
        }
    }

    fn edited_target(&mut self, row: &Value, depth: usize) -> Result<()> {
        fn id(value: &Value) -> Result<u16> {
            value
                .as_u64()
                .and_then(|number| u16::try_from(number).ok())
                .ok_or(KeyError("Asset graph reference ID is outside u16"))
        }
        if let Some(reference) = row.get("$object").or_else(|| row.get("$objectValue")) {
            self.object_at(id(reference)?, depth)
        } else if let Some(reference) = row.get("$field").or_else(|| row.get("$fieldValue")) {
            self.field_at(id(reference)?, depth)
        } else {
            self.edited_at(row, depth)
        }
    }

    fn edited_at(&mut self, value: &Value, depth: usize) -> Result<()> {
        Self::check(depth)?;
        if value.get("$objectValue").is_some() || value.get("$fieldValue").is_some() {
            return self.edited_target(value, depth + 1);
        }
        if value.get("$object").is_some() || value.get("$field").is_some() {
            self.bytes.extend_from_slice(b"{occ:");
            self.edited_at(&value["encoding"], depth + 1)?;
            self.edited_at(&value["id"], depth + 1)?;
            self.edited_target(value, depth + 1)?;
            self.bytes.push(b'}');
            return Ok(());
        }
        if let Some(bits) = value["$float32"].as_u64() {
            self.append_number(f32::from_bits(bits as u32) as f64);
            return Ok(());
        }
        match value {
            Value::Null => self.bytes.extend_from_slice(b"null"),
            Value::Bool(value) => {
                self.bytes
                    .extend_from_slice(if *value { b"true" } else { b"false" })
            }
            Value::Number(number) => {
                self.append_number(number.as_f64().ok_or(KeyError("Raw material number"))?)
            }
            Value::String(value) => self.string(value, "Raw material string")?,
            Value::Array(values) => {
                self.bytes.push(b'[');
                for child in values {
                    self.edited_at(child, depth + 1)?;
                    self.bytes.push(b',');
                }
                self.bytes.push(b']');
            }
            Value::Object(values) => {
                self.bytes.push(b'{');
                for (name, child) in values {
                    if child.is_null() {
                        continue;
                    }
                    self.string(name, "Raw material key")?;
                    self.bytes.push(b':');
                    self.edited_at(child, depth + 1)?;
                    self.bytes.push(b',');
                }
                self.bytes.push(b'}');
            }
        }
        Ok(())
    }
}

// Native records keep their canonical Serde schema. Use spans into a single
// output buffer to order a map's fields, then reuse one scratch buffer at every
// nesting level. Byte rows and numeric arrays append directly.
#[derive(Clone, Copy)]
enum Scalar {
    Null,
    Unsigned(u64),
    Other,
}

struct Encoder<'a, 'graph> {
    key: &'a mut MaterialKey<'graph>,
    depth: usize,
}

struct Object<'a, 'graph> {
    encoder: Encoder<'a, 'graph>,
    start: usize,
    fields: SmallVec<[Member; 8]>,
    pending: Option<Range<usize>>,
}

struct Member {
    name: Range<usize>,
    value: Range<usize>,
    scalar: Result<Scalar>,
}

impl Object<'_, '_> {
    fn add(&mut self, name: Range<usize>, value: &impl Serialize) -> Result<()> {
        let key = &mut *self.encoder.key;
        let start = key.bytes.len();
        let scalar = value.serialize(Encoder {
            key,
            depth: self.encoder.depth + 1,
        });
        if scalar.is_err() {
            key.bytes.truncate(start);
        }
        self.fields.push(Member {
            name,
            value: start..key.bytes.len(),
            scalar,
        });
        Ok(())
    }

    fn finish(mut self) -> Result<Scalar> {
        let depth = self.encoder.depth + 1;
        let key = self.encoder.key;
        let member = |name: &[u8]| {
            self.fields
                .iter()
                .find(|field| &key.bytes[field.name.clone()] == name)
        };
        let object = member(b"\"$object\"").or_else(|| member(b"\"$objectValue\""));
        let field = member(b"\"$field\"").or_else(|| member(b"\"$fieldValue\""));
        if let Some(link) = object.or(field) {
            let Scalar::Unsigned(id) = *link.scalar.as_ref().map_err(|err| *err)? else {
                return Err(KeyError("Asset graph reference ID is outside u16"));
            };
            let id = u16::try_from(id)
                .map_err(|_| KeyError("Asset graph reference ID is outside u16"))?;
            let occurrence =
                member(b"\"$objectValue\"").is_none() && member(b"\"$fieldValue\"").is_none();
            if occurrence {
                MaterialKey::check(depth)?;
                let encoding = member(b"\"encoding\"").expect("native occurrence encoding");
                let identity = member(b"\"id\"").expect("native occurrence ID");
                key.sorted.extend_from_slice(b"{occ:");
                key.sorted
                    .extend_from_slice(&key.bytes[encoding.value.clone()]);
                key.sorted
                    .extend_from_slice(&key.bytes[identity.value.clone()]);
            }
            key.bytes.truncate(self.start);
            key.bytes.extend_from_slice(&key.sorted);
            key.sorted.clear();
            if object.is_some() {
                key.object_at(id, depth)?;
            } else {
                key.field_at(id, depth)?;
            }
            if occurrence {
                key.bytes.push(b'}');
            }
            return Ok(Scalar::Other);
        }
        if let Some(bits) = member(b"\"$float32\"") {
            if let Ok(Scalar::Unsigned(bits)) = bits.scalar {
                key.bytes.truncate(self.start);
                key.append_number(f32::from_bits(bits as u32) as f64);
                return Ok(Scalar::Other);
            }
        }
        self.fields
            .sort_unstable_by(|a, b| key.bytes[a.name.clone()].cmp(&key.bytes[b.name.clone()]));
        // Determine the compatibility walk's first error before touching the
        // reusable buffer. The parent can continue collecting sibling fields.
        for part in &self.fields {
            if !matches!(part.scalar?, Scalar::Null) {
                MaterialKey::check(depth)?;
            }
        }
        key.sorted.push(b'{');
        for part in self.fields {
            if !matches!(part.scalar, Ok(Scalar::Null)) {
                key.sorted.extend_from_slice(&key.bytes[part.name]);
                key.sorted.push(b':');
                key.sorted.extend_from_slice(&key.bytes[part.value]);
                key.sorted.push(b',');
            }
        }
        key.sorted.push(b'}');
        key.bytes.truncate(self.start);
        key.bytes.extend_from_slice(&key.sorted);
        key.sorted.clear();
        Ok(Scalar::Other)
    }
}

impl SerializeStruct for Object<'_, '_> {
    type Ok = Scalar;
    type Error = KeyError;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        name: &'static str,
        value: &T,
    ) -> Result<()> {
        let start = self.encoder.key.bytes.len();
        self.encoder.key.string(name, "Raw material key")?;
        self.add(start..self.encoder.key.bytes.len(), &value)
    }
    fn end(self) -> Result<Scalar> {
        self.finish()
    }
}

impl SerializeMap for Object<'_, '_> {
    type Ok = Scalar;
    type Error = KeyError;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, name: &T) -> Result<()> {
        let start = self.encoder.key.bytes.len();
        name.serialize(Encoder {
            key: self.encoder.key,
            depth: self.encoder.depth,
        })?;
        self.pending = Some(start..self.encoder.key.bytes.len());
        Ok(())
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        let name = self.pending.take().expect("Serde map key precedes value");
        self.add(name, &value)
    }
    fn end(self) -> Result<Scalar> {
        self.finish()
    }
}

impl SerializeSeq for Encoder<'_, '_> {
    type Ok = Scalar;
    type Error = KeyError;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        MaterialKey::check(self.depth + 1)?;
        value.serialize(Encoder {
            key: self.key,
            depth: self.depth + 1,
        })?;
        self.key.bytes.push(b',');
        Ok(())
    }
    fn end(self) -> Result<Scalar> {
        self.key.bytes.push(b']');
        Ok(Scalar::Other)
    }
}

macro_rules! sequence {
    ($name:ident) => {
        impl $name for Encoder<'_, '_> {
            type Ok = Scalar;
            type Error = KeyError;
            fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
                SerializeSeq::serialize_element(self, value)
            }
            fn end(self) -> Result<Scalar> {
                SerializeSeq::end(self)
            }
        }
    };
}
impl SerializeTuple for Encoder<'_, '_> {
    type Ok = Scalar;
    type Error = KeyError;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        SerializeSeq::serialize_element(self, value)
    }
    fn end(self) -> Result<Scalar> {
        SerializeSeq::end(self)
    }
}
sequence!(SerializeTupleStruct);

macro_rules! number {
    ($method:ident, $t:ty, $as:ident) => {
        fn $method(self, value: $t) -> Result<Scalar> {
            self.$as(value.into())
        }
    };
}

impl<'a, 'graph> Serializer for Encoder<'a, 'graph> {
    type Ok = Scalar;
    type Error = KeyError;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Impossible<Scalar, KeyError>;
    type SerializeMap = Object<'a, 'graph>;
    type SerializeStruct = Object<'a, 'graph>;
    type SerializeStructVariant = Impossible<Scalar, KeyError>;

    fn serialize_bool(self, value: bool) -> Result<Scalar> {
        self.key
            .bytes
            .extend_from_slice(if value { b"true" } else { b"false" });
        Ok(Scalar::Other)
    }
    number!(serialize_i8, i8, serialize_i64);
    number!(serialize_i16, i16, serialize_i64);
    number!(serialize_i32, i32, serialize_i64);
    number!(serialize_u8, u8, serialize_u64);
    number!(serialize_u16, u16, serialize_u64);
    number!(serialize_u32, u32, serialize_u64);
    number!(serialize_f32, f32, serialize_f64);
    fn serialize_i64(self, value: i64) -> Result<Scalar> {
        if let Ok(value) = u64::try_from(value) {
            self.serialize_u64(value)
        } else {
            self.serialize_f64(value as f64)
        }
    }
    fn serialize_u64(self, value: u64) -> Result<Scalar> {
        self.key.append_number(value as f64);
        Ok(Scalar::Unsigned(value))
    }
    fn serialize_f64(self, value: f64) -> Result<Scalar> {
        self.key.append_number(value);
        Ok(Scalar::Other)
    }
    fn serialize_char(self, value: char) -> Result<Scalar> {
        self.serialize_str(value.encode_utf8(&mut [0; 4]))
    }
    fn serialize_str(self, value: &str) -> Result<Scalar> {
        self.key.string(value, "Raw material string")?;
        Ok(Scalar::Other)
    }
    fn serialize_bytes(self, value: &[u8]) -> Result<Scalar> {
        value.serialize(self)
    }
    fn serialize_none(self) -> Result<Scalar> {
        self.key.bytes.extend_from_slice(b"null");
        Ok(Scalar::Null)
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<Scalar> {
        value.serialize(self)
    }
    fn serialize_unit(self) -> Result<Scalar> {
        self.serialize_none()
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<Scalar> {
        self.serialize_none()
    }
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
    ) -> Result<Scalar> {
        self.serialize_str(variant)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<Scalar> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<Scalar> {
        let mut object = self.serialize_map(Some(1))?;
        object.serialize_entry(variant, value)?;
        SerializeMap::end(object)
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self> {
        MaterialKey::check(self.depth)?;
        self.key.bytes.push(b'[');
        Ok(self)
    }
    fn serialize_tuple(self, len: usize) -> Result<Self> {
        self.serialize_seq(Some(len))
    }
    fn serialize_tuple_struct(self, _: &'static str, len: usize) -> Result<Self> {
        self.serialize_tuple(len)
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant> {
        Err(KeyError("Raw material key serialization"))
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Object<'a, 'graph>> {
        MaterialKey::check(self.depth)?;
        Ok(Object {
            start: self.key.bytes.len(),
            encoder: self,
            fields: SmallVec::new(),
            pending: None,
        })
    }
    fn serialize_struct(self, _: &'static str, len: usize) -> Result<Object<'a, 'graph>> {
        self.serialize_map(Some(len))
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant> {
        Err(KeyError("Raw material key serialization"))
    }
}
