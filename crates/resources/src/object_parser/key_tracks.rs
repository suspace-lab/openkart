use crate::{Reader, Result};
use serde::{
    ser::{SerializeSeq, SerializeStruct},
    Serialize,
};
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
#[derive(PartialEq, Eq)]
pub enum KeyCategory {
    Float,
    Color,
    Vec3,
    Rotation,
    Visibility,
    Integer,
}

impl KeyCategory {
    pub fn name(self) -> &'static str {
        match self {
            Self::Float => "float",
            Self::Color => "color",
            Self::Vec3 => "vec3",
            Self::Rotation => "rotation",
            Self::Visibility => "visibility",
            Self::Integer => "integer",
        }
    }
}

pub struct KeyTrack {
    pub kind: u32,
    category: KeyCategory,
    declared_count: usize,
    model: bool,
    data: KeyData,
    pub(crate) json: OnceLock<Value>,
}

enum KeyData {
    Fixed {
        width: usize,
        bytes: Vec<u8>,
    },
    Composite {
        header: Vec<u32>,
        components: Box<[KeyTrack; 3]>,
    },
}

struct KeyRecords<'a> {
    bytes: &'a [u8],
    width: usize,
}

impl Serialize for KeyRecords<'_> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct RawRecord<'a> {
            #[serde(rename = "$bytes")]
            bytes: &'a [u8],
        }
        let mut records = serializer.serialize_seq(Some(self.bytes.len() / self.width))?;
        for bytes in self.bytes.chunks_exact(self.width) {
            records.serialize_element(&RawRecord { bytes })?;
        }
        records.end()
    }
}

impl Serialize for KeyTrack {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        match (&self.data, self.model) {
            (KeyData::Fixed { width, bytes }, true) => {
                let mut value = serializer.serialize_struct("ModelKeys", 5)?;
                value.serialize_field("category", &self.category)?;
                value.serialize_field("declaredCount", &self.declared_count)?;
                value.serialize_field("keyType", &self.kind)?;
                value.serialize_field("kind", "fixed")?;
                value.serialize_field(
                    "records",
                    &KeyRecords {
                        width: *width,
                        bytes,
                    },
                )?;
                value.end()
            }
            (KeyData::Fixed { width, bytes }, false) => {
                let mut value = serializer.serialize_struct("SceneKeys", 2)?;
                value.serialize_field(
                    "records",
                    &KeyRecords {
                        width: *width,
                        bytes,
                    },
                )?;
                value.serialize_field("type", &self.kind)?;
                value.end()
            }
            (KeyData::Composite { header, components }, true) => {
                let mut value = serializer.serialize_struct("ModelCompositeKeys", 6)?;
                value.serialize_field("category", &self.category)?;
                value.serialize_field("components", components)?;
                value.serialize_field("declaredCount", &self.declared_count)?;
                value.serialize_field("header", header)?;
                value.serialize_field("keyType", &self.kind)?;
                value.serialize_field("kind", "composite")?;
                value.end()
            }
            (KeyData::Composite { header, components }, false) => {
                let mut value = serializer.serialize_struct("SceneCompositeKeys", 4)?;
                let channels = if matches!(self.category, KeyCategory::Rotation) {
                    "axes"
                } else {
                    "components"
                };
                value.serialize_field(channels, components)?;
                value.serialize_field("count", &self.declared_count)?;
                value.serialize_field("header", header)?;
                value.serialize_field("type", &self.kind)?;
                value.end()
            }
        }
    }
}

impl KeyTrack {
    pub fn model_category(&self) -> Option<KeyCategory> {
        self.model.then_some(self.category)
    }
    pub(crate) fn scene_kind(&self) -> Option<u32> {
        (!self.model).then_some(self.kind)
    }

    pub(crate) fn projection_height(&self) -> usize {
        match &self.data {
            KeyData::Fixed { bytes, .. } if bytes.is_empty() => 1,
            KeyData::Fixed { .. } => 4,
            KeyData::Composite { components, .. } => {
                // The component array adds two levels above its records.
                2 + components
                    .iter()
                    .map(Self::projection_height)
                    .max()
                    .unwrap_or(0)
            }
        }
    }

    pub(crate) fn summary_height(&self) -> usize {
        // The summary visits `records` but skips the byte wrappers inside it.
        match &self.data {
            KeyData::Fixed { bytes, .. } => 1 + usize::from(!bytes.is_empty()),
            KeyData::Composite { .. } => usize::from(self.model),
        }
    }

    pub fn components(&self) -> Option<&[KeyTrack; 3]> {
        match &self.data {
            KeyData::Composite { components, .. } => Some(components),
            KeyData::Fixed { .. } => None,
        }
    }

    pub fn fixed_records(&self) -> Option<std::slice::ChunksExact<'_, u8>> {
        match &self.data {
            KeyData::Fixed { width, bytes } => Some(bytes.chunks_exact(*width)),
            KeyData::Composite { .. } => None,
        }
    }

    pub(crate) fn read(
        r: &mut Reader<'_>,
        category: KeyCategory,
        model: bool,
        depth: usize,
    ) -> Result<Self> {
        use KeyCategory::{Color, Float, Integer, Rotation, Vec3, Visibility};
        if depth > 128 {
            return Err("keyframe recursion limit".into());
        }
        let kind = r.u32()?;
        let declared_count = r.count(1_000_000)?;
        let data = if matches!((category, kind), (Vec3, 5) | (Rotation, 4)) {
            let words = if matches!(category, Vec3) { 4 } else { 5 };
            let header = (0..words).map(|_| r.u32()).collect::<Result<_>>()?;
            let components = Box::new([
                Self::read(r, Float, model, depth + 1)?,
                Self::read(r, Float, model, depth + 1)?,
                Self::read(r, Float, model, depth + 1)?,
            ]);
            KeyData::Composite { header, components }
        } else {
            let width = match (category, kind) {
                (Float | Color, 0) => 16,
                (Float | Color, 1 | 3) => 8,
                (Float | Color, 2) => 20,
                (Vec3, 0) => 40,
                (Vec3, 1 | 3) => 16,
                (Vec3, 2) => 28,
                (Rotation, 0 | 1 | 3) => 20,
                (Rotation, 2) => 32,
                (Visibility, 3) => 5,
                (Integer, 3) => 8,
                _ => return Err(format!("unsupported {} key type {kind}", category.name())),
            };
            // Keep exact raw little-endian record bytes; typed SIMD decoding risks
            // interpolation rounding and order. Verify independent key/controller
            // sampling and cold allocation before changing this layout.
            let mut bytes = Vec::with_capacity(declared_count * width);
            for _ in 0..declared_count {
                bytes.extend_from_slice(r.take(width)?);
            }
            KeyData::Fixed { width, bytes }
        };
        Ok(Self {
            kind,
            category,
            declared_count,
            model,
            data,
            json: OnceLock::new(),
        })
    }
}
