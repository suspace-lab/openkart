//! Read animation sequences and face identifiers without creating actors.
use crate::scene::object_reference;
use openkart_resources::asset_graph::{AssetGraph, CharacterSequenceRef, ModelAnimationRef};
use serde_json::Value;
type R<T> = Result<T, String>;

pub fn animation_reference<'a>(
    graph: &'a AssetGraph,
    reference: &'a Value,
) -> Result<ModelAnimationRef<'a>, &'static str> {
    if let Some(id) = object_reference(reference) {
        return graph
            .model_animation(id)
            .ok_or("Asset graph object reference is dangling");
    }
    Ok(ModelAnimationRef::Edited(graph.resolve(reference)?))
}

pub fn arr(v: &Value) -> R<&Vec<Value>> {
    v.as_array().ok_or("Raw actor array missing".into())
}
pub fn number_error(kind: &str, at: &std::panic::Location<'_>) -> String {
    format!(
        "Raw actor number invalid at {}:{} ({kind})",
        at.file(),
        at.line()
    )
}
#[track_caller]
pub fn num(v: &Value) -> R<f64> {
    let at = std::panic::Location::caller();
    v.as_f64().filter(|n| n.is_finite()).ok_or_else(|| {
        number_error(
            if v.is_null() {
                "missing"
            } else if v.is_object() {
                "encoded value"
            } else {
                "non-numeric or nonfinite"
            },
            at,
        )
    })
}
#[derive(Clone, Copy)]
pub enum Sequence<'a> {
    Native(CharacterSequenceRef<'a>),
    Edited(&'a Value),
}

impl<'a> Sequence<'a> {
    pub fn character(graph: &'a AssetGraph) -> R<Self> {
        match animation_reference(graph, &graph.root["root"])? {
            ModelAnimationRef::Character(sequence) if sequence.channels().len() == 24 => {
                Ok(Self::Native(sequence))
            }
            ModelAnimationRef::Edited(sequence)
                if sequence["className"] == "CharSequence"
                    && arr(&sequence["channels"])?.len() == 24 =>
            {
                Ok(Self::Edited(sequence))
            }
            _ => Err("Raw character clip root/channels".into()),
        }
    }

    pub fn pet(graph: &'a AssetGraph) -> R<Self> {
        match animation_reference(graph, &graph.root)? {
            ModelAnimationRef::Pet(sequence) => Ok(Self::Native(sequence)),
            ModelAnimationRef::Edited(sequence) if sequence["className"] == "PetSequence" => {
                Ok(Self::Edited(sequence))
            }
            _ => Err("Pet animation requires PetSequence".into()),
        }
    }

    pub fn channels(self) -> R<SequenceChannels<'a>> {
        match self {
            Self::Native(sequence) => Ok(SequenceChannels::Native(sequence)),
            Self::Edited(sequence) => Ok(SequenceChannels::Edited(arr(&sequence["channels"])?)),
        }
    }

    pub fn integer(self) -> ChannelLink<'a> {
        match self {
            Self::Native(sequence) => ChannelLink::Native(sequence.root_channel()),
            Self::Edited(sequence) => ChannelLink::Edited(&sequence["rootChannel"]),
        }
    }

    pub fn span(self) -> R<f64> {
        match self {
            Self::Native(sequence) => Ok(f64::from(sequence.span())),
            Self::Edited(sequence) => num(&sequence["header"][2]),
        }
    }

    pub fn map(self) -> R<SequenceMap<'a>> {
        match self {
            Self::Native(sequence) => Ok(SequenceMap::Native(sequence.map())),
            Self::Edited(sequence) => Ok(SequenceMap::Edited(arr(&sequence["map"])?)),
        }
    }
}

pub enum SequenceChannels<'a> {
    Native(CharacterSequenceRef<'a>),
    Edited(&'a [Value]),
}

impl<'a> SequenceChannels<'a> {
    pub fn len(&self) -> usize {
        match self {
            Self::Native(sequence) => sequence.channels().len(),
            Self::Edited(rows) => rows.len(),
        }
    }

    pub fn iter(self) -> impl Iterator<Item = ChannelLink<'a>> + 'a {
        let (authored, edited) = match self {
            Self::Native(sequence) => (Some(sequence), None),
            Self::Edited(rows) => (None, Some(rows)),
        };
        authored
            .into_iter()
            .flat_map(CharacterSequenceRef::channels)
            .map(ChannelLink::Native)
            .chain(edited.into_iter().flatten().map(ChannelLink::Edited))
    }
}

pub enum SequenceMap<'a> {
    Native(&'a [u32]),
    Edited(&'a [Value]),
}

impl SequenceMap<'_> {
    pub fn append(self, wire: &mut Vec<f64>) -> R<()> {
        match self {
            Self::Native(map) => {
                wire.push(map.len() as f64);
                wire.extend(map.iter().copied().map(f64::from));
            }
            Self::Edited(map) => {
                wire.push(map.len() as f64);
                wire.extend(map.iter().map(num).collect::<R<Vec<_>>>()?);
            }
        }
        Ok(())
    }

    pub fn into_vec(self) -> R<Vec<f64>> {
        match self {
            Self::Native(map) => Ok(map.iter().copied().map(f64::from).collect()),
            Self::Edited(map) => map.iter().map(num).collect(),
        }
    }
}

#[derive(Clone, Copy)]
pub enum ChannelLink<'a> {
    Native(u16),
    Edited(&'a Value),
}

impl<'a> ChannelLink<'a> {
    pub fn read(self, graph: &'a AssetGraph) -> R<ModelAnimationRef<'a>> {
        match self {
            Self::Native(id) => graph
                .model_animation(id)
                .ok_or_else(|| "Asset graph object reference is dangling".into()),
            Self::Edited(reference) => Ok(animation_reference(graph, reference)?),
        }
    }

    pub fn pet_id(self) -> R<u16> {
        match self {
            Self::Native(id) => Ok(id),
            Self::Edited(reference) => reference["id"]
                .as_u64()
                .and_then(|id| u16::try_from(id).ok())
                .ok_or("Pet controller identity".into()),
        }
    }
}

pub fn pet_faces(graph: &AssetGraph) -> R<Vec<u32>> {
    Sequence::pet(graph)?
        .map()?
        .into_vec()?
        .into_iter()
        .map(|id| {
            if !id.is_finite() || id.fract() != 0. || !(0. ..=u32::MAX as f64).contains(&id) {
                return Err("invalid Pet face identity".into());
            }
            Ok(id as u32)
        })
        .collect()
}
