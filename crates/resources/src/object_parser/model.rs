use super::{ControllerBase, KeyCategory, Parser, PathTailBytes};
use crate::mesh_fields::{FieldOccurrence, ObjectOccurrence};
use crate::{ResourceFloat, Result};
use serde::Serialize;
use serde_json::Value;

#[derive(Serialize)]
pub(crate) struct ModelRecord(ModelObject);

#[derive(Clone, Copy)]
pub struct ModelAlpha {
    pub blend_enable: u8,
    pub src_blend: u32,
    pub dst_blend: u32,
    pub alpha_test_enable: u8,
    pub alpha_func: u32,
    pub alpha_ref: u8,
}

#[derive(Clone, Copy)]
pub struct ModelDepth {
    pub mode: u32,
    pub enabled: u8,
}

#[derive(Clone, Copy)]
pub enum ModelPropertyRef<'a> {
    Alpha(ModelAlpha),
    Depth(ModelDepth),
    Edited(&'a Value),
    Other,
}

#[derive(Clone, Copy)]
pub struct ModelControllerClock {
    pub phase: u32,
    pub frequency: ResourceFloat,
    pub cycle: u32,
}

impl From<&ControllerBase> for ModelControllerClock {
    fn from(base: &ControllerBase) -> Self {
        let phase = match base.phase {
            super::ControllerPhase::Model { phase } => phase,
            super::ControllerPhase::Track { phase_word } => phase_word,
        };
        Self {
            phase,
            frequency: base.frequency,
            cycle: base.cycle_mode,
        }
    }
}

#[derive(Clone, Copy)]
pub struct ModelPrs {
    pub clock: ModelControllerClock,
    pub position: Option<u16>,
    pub rotation: Option<u16>,
    pub scale: Option<u16>,
    pub first_last: [u32; 6],
}

#[derive(Clone, Copy)]
pub struct ModelScalarController {
    pub clock: ModelControllerClock,
    pub keys: u16,
}

#[derive(Clone, Copy)]
pub struct CharacterSequenceRef<'a>(&'a CharacterSequence);

impl<'a> CharacterSequenceRef<'a> {
    pub fn channels(self) -> impl ExactSizeIterator<Item = u16> + 'a {
        self.0.channels.iter().map(|channel| channel.id)
    }
    pub fn root_channel(self) -> u16 {
        self.0.root_channel.id
    }
    pub fn span(self) -> u32 {
        self.0.header[2]
    }
    pub fn map(self) -> &'a [u32] {
        &self.0.map
    }
}

#[derive(Clone, Copy)]
pub struct KartSequenceRef<'a>(&'a [SequenceChannel]);

impl<'a> KartSequenceRef<'a> {
    pub fn channels(self) -> impl ExactSizeIterator<Item = (u16, u16)> + 'a {
        self.0
            .iter()
            .map(|channel| (channel.prs.id, channel.visibility.id))
    }
}

#[derive(Clone, Copy)]
pub enum ModelAnimationRef<'a> {
    Character(CharacterSequenceRef<'a>),
    Pet(CharacterSequenceRef<'a>),
    Kart(KartSequenceRef<'a>),
    Prs(ModelPrs),
    Integer(ModelScalarController),
    Visibility(ModelScalarController),
    Edited(&'a Value),
    Other,
}

impl ModelRecord {
    pub(crate) fn projection(&self) -> Value {
        serde_json::to_value(&self.0).expect("serializable model record")
    }

    pub(crate) fn animation(&self) -> ModelAnimationRef<'_> {
        match &self.0 {
            ModelObject::CharSequence(sequence) => {
                ModelAnimationRef::Character(CharacterSequenceRef(sequence))
            }
            ModelObject::PetSequence(sequence) => {
                ModelAnimationRef::Pet(CharacterSequenceRef(sequence))
            }
            ModelObject::KartSequence { channels, .. } => {
                ModelAnimationRef::Kart(KartSequenceRef(channels))
            }
            ModelObject::PrsTontroller {
                base,
                position,
                rotation,
                scale,
                first_last_cache,
            } => ModelAnimationRef::Prs(ModelPrs {
                clock: base.into(),
                position: position.map(|field| field.id()),
                rotation: rotation.map(|field| field.id()),
                scale: scale.map(|field| field.id()),
                first_last: *first_last_cache,
            }),
            ModelObject::IntTontroller { base, keys } => {
                ModelAnimationRef::Integer(ModelScalarController {
                    clock: base.into(),
                    keys: keys.id(),
                })
            }
            ModelObject::VisTontroller { base, visibility } => {
                ModelAnimationRef::Visibility(ModelScalarController {
                    clock: base.into(),
                    keys: visibility.id(),
                })
            }
            _ => ModelAnimationRef::Other,
        }
    }

    pub(crate) fn render_property(&self) -> ModelPropertyRef<'_> {
        match self.0 {
            ModelObject::AlphaProperty {
                blend_enable,
                src_blend,
                dst_blend,
                alpha_test_enable,
                alpha_func,
                alpha_ref,
            } => ModelPropertyRef::Alpha(ModelAlpha {
                blend_enable,
                src_blend,
                dst_blend,
                alpha_test_enable,
                alpha_func,
                alpha_ref,
            }),
            ModelObject::ZBufProperty { mode, enabled } => {
                ModelPropertyRef::Depth(ModelDepth { mode, enabled })
            }
            _ => ModelPropertyRef::Other,
        }
    }

    pub(crate) fn class_name(&self) -> &'static str {
        match self.0 {
            ModelObject::AlphaProperty { .. } => "AlphaProperty",
            ModelObject::ZBufProperty { .. } => "ZBufProperty",
            ModelObject::TontrollerGroup { .. } => "TontrollerGroup",
            ModelObject::PrsTontroller { .. } => "PRSTontroller",
            ModelObject::IntTontroller { .. } => "IntTontroller",
            ModelObject::VisTontroller { .. } => "VisTontroller",
            ModelObject::PathTontroller { .. } => "PathTontroller",
            ModelObject::KartSequence { .. } => "KartSequence",
            ModelObject::CharSequence(_) => "CharSequence",
            ModelObject::PetSequence(_) => "PetSequence",
        }
    }

    pub(crate) fn is_prs(&self) -> bool {
        matches!(self.0, ModelObject::PrsTontroller { .. })
    }

    pub(crate) fn is_visibility(&self) -> bool {
        matches!(self.0, ModelObject::VisTontroller { .. })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CharacterSequence {
    header: [u32; 3],
    channels: Vec<ObjectOccurrence>,
    root_channel: ObjectOccurrence,
    map: Vec<u32>,
}

#[derive(Serialize)]
struct SequenceChannel {
    prs: ObjectOccurrence,
    visibility: ObjectOccurrence,
}

#[derive(Serialize)]
#[serde(tag = "className", rename_all_fields = "camelCase")]
enum ModelObject {
    AlphaProperty {
        blend_enable: u8,
        src_blend: u32,
        dst_blend: u32,
        alpha_test_enable: u8,
        alpha_func: u32,
        alpha_ref: u8,
    },
    ZBufProperty {
        mode: u32,
        enabled: u8,
    },
    TontrollerGroup {
        value: String,
    },
    #[serde(rename = "PRSTontroller")]
    PrsTontroller {
        base: ControllerBase,
        position: Option<FieldOccurrence>,
        rotation: Option<FieldOccurrence>,
        scale: Option<FieldOccurrence>,
        first_last_cache: [u32; 6],
    },
    IntTontroller {
        base: ControllerBase,
        keys: FieldOccurrence,
    },
    VisTontroller {
        base: ControllerBase,
        visibility: FieldOccurrence,
    },
    PathTontroller {
        base: ControllerBase,
        vec3_keys: Option<FieldOccurrence>,
        float_keys: Option<FieldOccurrence>,
        tail_dword0: u32,
        tail_dword1: u32,
        tail_word0: u16,
        tail_dword2: u32,
        tail_word1: u16,
        tail_bytes: PathTailBytes,
    },
    KartSequence {
        cached_minimum: u32,
        cached_maximum: u32,
        cached_span: u32,
        channels: Vec<SequenceChannel>,
    },
    CharSequence(CharacterSequence),
    PetSequence(CharacterSequence),
}

impl Parser<'_> {
    pub(super) fn model_object(&mut self, stamp: u32) -> Result<ModelRecord> {
        let object = match stamp {
            0x2359054b => ModelObject::AlphaProperty {
                blend_enable: self.r.u8()?,
                src_blend: self.r.u32()?,
                dst_blend: self.r.u32()?,
                alpha_test_enable: self.r.u8()?,
                alpha_func: self.r.u32()?,
                alpha_ref: self.r.u8()?,
            },
            0x1de904dc => ModelObject::ZBufProperty {
                mode: self.r.u32()?,
                enabled: self.r.u8()?,
            },
            0x31ad0642 => ModelObject::TontrollerGroup {
                value: self.r.string()?,
            },
            0x224b052a => ModelObject::PrsTontroller {
                base: self.base()?,
                position: self.optional(|p| p.typed_field(|p| p.keys(KeyCategory::Vec3)))?,
                rotation: self.optional(|p| p.typed_field(|p| p.keys(KeyCategory::Rotation)))?,
                scale: self.optional(|p| p.typed_field(|p| p.keys(KeyCategory::Vec3)))?,
                first_last_cache: self.r.u32_words()?,
            },
            0x24ab0560 => ModelObject::IntTontroller {
                base: self.base()?,
                keys: self.typed_field(|p| p.keys(KeyCategory::Integer))?,
            },
            0x250d0567 => ModelObject::VisTontroller {
                base: self.base()?,
                visibility: self.typed_field(|p| p.keys(KeyCategory::Visibility))?,
            },
            0x2a1505c3 => ModelObject::PathTontroller {
                base: self.base()?,
                vec3_keys: self.optional(|p| p.typed_field(|p| p.keys(KeyCategory::Vec3)))?,
                float_keys: self.optional(|p| p.typed_field(|p| p.keys(KeyCategory::Float)))?,
                tail_dword0: self.r.u32()?,
                tail_dword1: self.r.u32()?,
                tail_word0: self.r.u16()?,
                tail_dword2: self.r.u32()?,
                tail_word1: self.r.u16()?,
                tail_bytes: PathTailBytes::read(&mut self.r)?,
            },
            0x1e8a04cb => {
                let cached_minimum = self.r.u32()?;
                let cached_maximum = self.r.u32()?;
                let cached_span = self.r.u32()?;
                let mut channels = Vec::with_capacity(55);
                for _ in 0..55 {
                    let prs = self.occurrence()?;
                    let visibility = self.occurrence()?;
                    if !self
                        .objects
                        .model_record(prs.id)
                        .is_some_and(ModelRecord::is_prs)
                        || !self
                            .objects
                            .model_record(visibility.id)
                            .is_some_and(ModelRecord::is_visibility)
                    {
                        return Err("KartSequence channel class mismatch".into());
                    }
                    channels.push(SequenceChannel { prs, visibility });
                }
                ModelObject::KartSequence {
                    cached_minimum,
                    cached_maximum,
                    cached_span,
                    channels,
                }
            }
            0x1dbb04b7 | 432604258 => {
                let pet = stamp == 432604258;
                let header = self.r.u32_words()?;
                let count = if pet { self.r.count(10_000)? } else { 24 };
                let channels = (0..count)
                    .map(|_| self.occurrence())
                    .collect::<Result<_>>()?;
                let root_channel = self.occurrence()?;
                let count = self.r.count(1_000_000)?;
                let map = (0..count).map(|_| self.r.u32()).collect::<Result<_>>()?;
                let sequence = CharacterSequence {
                    header,
                    channels,
                    root_channel,
                    map,
                };
                if pet {
                    ModelObject::PetSequence(sequence)
                } else {
                    ModelObject::CharSequence(sequence)
                }
            }
            _ => return Err(format!("unsupported model ClassStamp 0x{stamp:x}")),
        };
        Ok(ModelRecord(object))
    }
}
