//! Pure raw resource decoding, asset graphs, image codecs, track admission,
//! and vehicle parameter tables.
pub mod affine_math;
pub mod ai;
pub mod asset_graph;
pub mod body_spec;
pub mod equipment;
pub mod image_codecs;
mod object_parser;
pub mod occurrence_value;
pub mod parameter_wiring;
pub mod parameters;
pub mod reader;
pub mod road;
pub mod skid_metadata;
pub mod static_tables;
pub mod textures;
pub mod track_admission;
pub mod track_config;
pub mod track_summary;
pub mod vehicle;
pub mod xml_parser;

mod mesh_fields;
pub use asset_graph::{scene_settings, AssetGraph};
pub use mesh_fields::{AssetField, RigidMesh, SkinMesh, VertexColumns, VertexMesh};
pub use object_parser::key_tracks::{KeyCategory, KeyTrack};
pub use object_parser::track::RoadRecords;
pub use object_parser::{parse_model, parse_track};
pub use reader::{binary_xml, decode_utf16, read_binary_xml, BinaryXml, Reader};
pub use xml_parser::{
    text_archive_xml, text_content_config, text_shop_xml, text_xml, text_xml_mode, text_xml_root,
};

use serde_json::{json, Value};

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy)]
pub struct ResourceFloat(pub u32);

/// Decode the resource projection's IEEE-754 tag without sanitizing authored
/// NaN/Infinity. Semantic controls apply their own finite-value admission.
pub fn resource_number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| {
        let object = value.as_object()?;
        if object.len() != 1 {
            return None;
        }
        let bits = u32::try_from(object.get("$float32")?.as_u64()?).ok()?;
        Some(f32::from_bits(bits) as f64)
    })
}

impl serde::Serialize for ResourceFloat {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        let value = f32::from_bits(self.0) as f64;
        if value.is_finite() {
            serializer.serialize_f64(value)
        } else {
            use serde::ser::SerializeStruct;
            let mut bits = serializer.serialize_struct("ResourceFloat", 1)?;
            bits.serialize_field("$float32", &self.0)?;
            bits.end()
        }
    }
}

impl From<ResourceFloat> for Value {
    fn from(value: ResourceFloat) -> Self {
        let number = f32::from_bits(value.0) as f64;
        if number.is_finite() {
            Value::from(number)
        } else {
            json!({"$float32":value.0})
        }
    }
}

pub fn is_unicode_space(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000d}'
            | '\u{0020}'
            | '\u{00a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

pub fn parse_decimal_number(text: &str) -> Option<f64> {
    let t = text.trim_matches(is_unicode_space);
    if t.is_empty() {
        return Some(0.);
    }
    if t == "Infinity" || t == "+Infinity" {
        return Some(f64::INFINITY);
    }
    if t == "-Infinity" {
        return Some(f64::NEG_INFINITY);
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0b", 2),
        ("0B", 2),
        ("0o", 8),
        ("0O", 8),
    ] {
        if let Some(digits) = t.strip_prefix(prefix) {
            if digits.is_empty() {
                return None;
            }
            let mut n = 0f64;
            for c in digits.chars() {
                n = n * radix as f64 + c.to_digit(radix)? as f64
            }
            return Some(n);
        }
    }
    if t.eq_ignore_ascii_case("inf") || t.eq_ignore_ascii_case("infinity") {
        return None;
    }
    t.parse().ok()
}

pub fn rounded(v: f64) -> f64 {
    (v as f32) as f64
}

#[cfg(test)]
mod resource_number_tests {
    use crate::resource_number;
    use serde_json::json;

    #[test]
    fn projected_ieee_words_keep_their_original_values() {
        assert_eq!(resource_number(&json!(1.25)), Some(1.25));
        let nan = resource_number(&json!({"$float32":4290772992u32})).unwrap();
        assert!(nan.is_nan() && nan.is_sign_negative());
        assert_eq!(
            resource_number(&json!({"$float32":2139095040u32})),
            Some(f64::INFINITY)
        );
        assert_eq!(
            resource_number(&json!({"$float32":4286578688u32})),
            Some(f64::NEG_INFINITY)
        );
    }

    #[test]
    fn malformed_resource_numbers_are_not_coerced() {
        for value in [
            json!(null),
            json!("1"),
            json!({"$float32":-1}),
            json!({"$float32":4294967296u64}),
            json!({"$float32":1.5}),
            json!({"$float32":0,"extra":true}),
        ] {
            assert_eq!(resource_number(&value), None);
        }
    }
}
