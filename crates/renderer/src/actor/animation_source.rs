//! Borrow the model parser's animation records; edited Object47/Typed27 rows
//! still use the host-compatible format.
use crate::{asset_core_scene::object_reference, asset_resources::AssetGraph};
use openkart_resources::{asset_graph::ModelAnimationRef, AssetField, KeyCategory, KeyTrack};
use serde_json::Value;
use std::borrow::Cow;

pub(super) fn animation_reference<'a>(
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

#[derive(Clone, Copy)]
pub(super) enum ModelKeys<'a> {
    Native(&'a KeyTrack),
    Edited(&'a Value),
    Other,
}

impl<'a> ModelKeys<'a> {
    fn from_field(field: &'a AssetField) -> Self {
        match field {
            AssetField::Keys(keys) => Self::Native(keys),
            AssetField::Data(value) => Self::Edited(value),
            _ => Self::Other,
        }
    }

    pub(super) fn authored(
        graph: &'a AssetGraph,
        field: Option<u16>,
    ) -> Result<Self, &'static str> {
        field.map_or(Ok(Self::Edited(&Value::Null)), |id| {
            graph
                .typed_field(id)
                .map(Self::from_field)
                .ok_or("Asset graph field reference is dangling")
        })
    }

    pub(super) fn read(graph: &'a AssetGraph, reference: &'a Value) -> Result<Self, &'static str> {
        if reference.get("$object").is_none() && reference.get("$objectValue").is_none() {
            if let Some(field) = graph.geometry_field(reference) {
                return Ok(Self::from_field(field));
            }
        }
        Ok(Self::Edited(graph.resolve(reference)?))
    }

    pub(super) fn is_null(self) -> bool {
        matches!(self, Self::Edited(v) if v.is_null())
    }

    pub(super) fn is_fixed(self, kind: u32, category: Option<KeyCategory>) -> bool {
        match self {
            Self::Native(keys) => {
                let authored = keys.model_category();
                authored.is_some()
                    && category.is_none_or(|category| authored == Some(category))
                    && keys.kind == kind
                    && keys.fixed_records().is_some()
            }
            Self::Edited(value) => {
                value["kind"] == "fixed"
                    && value["keyType"] == kind
                    && category.is_none_or(|category| value["category"] == category.name())
            }
            Self::Other => false,
        }
    }

    pub(super) fn rows(
        self,
        missing: &'static str,
        invalid: &'static str,
    ) -> Result<ModelKeyRows<'a>, &'static str> {
        match self {
            Self::Native(keys) => keys
                .fixed_records()
                .map(ModelKeyRows::Native)
                .ok_or(missing),
            Self::Edited(value) => {
                let values = value["records"].as_array().ok_or(missing)?;
                let rows = values
                    .iter()
                    .map(|row| {
                        row["$bytes"]
                            .as_array()
                            .ok_or(missing)?
                            .iter()
                            .map(|value| {
                                value
                                    .as_u64()
                                    .and_then(|byte| u8::try_from(byte).ok())
                                    .ok_or(invalid)
                            })
                            .collect()
                    })
                    .collect::<Result<Vec<Vec<u8>>, _>>()?;
                Ok(ModelKeyRows::Edited(rows.into_iter()))
            }
            Self::Other => Err(missing),
        }
    }
}

pub(super) enum ModelKeyRows<'a> {
    Native(std::slice::ChunksExact<'a, u8>),
    Edited(std::vec::IntoIter<Vec<u8>>),
}

impl<'a> Iterator for ModelKeyRows<'a> {
    type Item = Cow<'a, [u8]>;
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Native(rows) => rows.next().map(Cow::Borrowed),
            Self::Edited(rows) => rows.next().map(Cow::Owned),
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = match self {
            Self::Native(rows) => rows.len(),
            Self::Edited(rows) => rows.len(),
        };
        (len, Some(len))
    }
}
impl ExactSizeIterator for ModelKeyRows<'_> {}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[derive(Clone, Copy)]
    pub(in crate::actor) enum Fixture {
        Character,
        Pet,
        Kart,
    }

    pub(in crate::actor) fn sequence(fixture: Fixture) -> AssetGraph {
        struct Writer(Vec<u8>);
        impl Writer {
            fn words(&mut self, values: &[u32]) {
                self.0
                    .extend(values.iter().flat_map(|word| word.to_le_bytes()));
            }
            fn object(&mut self, id: u16, stamp: u32) {
                self.0.extend(0x47aa_u16.to_le_bytes());
                self.words(&[stamp]);
                self.0.extend(id.to_le_bytes());
            }
            fn reference(&mut self, id: u16) {
                self.0.extend(0x47bb_u16.to_le_bytes());
                self.0.extend(id.to_le_bytes());
            }
            fn field(&mut self, id: u16, kind: u32, count: u32) {
                self.0.extend(0x27aa_u16.to_le_bytes());
                self.0.extend(id.to_le_bytes());
                self.words(&[kind, count]);
            }
            fn clock(&mut self) {
                self.words(&[0, 2, 0, 0, 1_f32.to_bits(), 2, 0, 16]);
            }
        }
        let (stamp, expected) = match fixture {
            Fixture::Character => (0x1dbb04b7, "characterAnimation"),
            Fixture::Pet => (432604258, "petSequence"),
            Fixture::Kart => (0x1e8a04cb, "kartAnimation"),
        };
        let mut bytes = Writer(Vec::new());
        bytes.object(1, stamp);
        bytes.words(&[0, 16, 17]);
        if matches!(fixture, Fixture::Pet) {
            bytes.words(&[2]);
        }
        bytes.object(2, 0x224b052a);
        bytes.clock();
        bytes.0.push(1);
        bytes.field(40, 1, 2);
        bytes.words(&[1, (-0_f32).to_bits(), 1, 0, 16, 2_f32.to_bits(), 0, 0]);
        bytes.0.push(1);
        if matches!(fixture, Fixture::Kart) {
            bytes.field(41, 4, 2);
            bytes.words(&[0; 5]);
            for axis in 0..3 {
                bytes.words(&[3, 2, 1, (-0_f32).to_bits(), 16, (axis as f32).to_bits()]);
            }
            bytes.0.push(1);
            bytes.field(42, 0, 1);
            bytes.words(&[1, 1_f32.to_bits(), 1_f32.to_bits(), 1_f32.to_bits()]);
            bytes.words(&[0; 6]);
        } else {
            bytes.field(41, 1, 1);
            bytes.words(&[1, 1_f32.to_bits(), (-0_f32).to_bits(), 0, 0]);
            bytes.0.push(1);
            bytes.field(42, 1, 1);
            bytes.words(&[1, 1_f32.to_bits(), 1_f32.to_bits(), 1_f32.to_bits()]);
        }
        bytes.words(&[1, 16, 1, 16, 1, 16]);
        if matches!(fixture, Fixture::Kart) {
            bytes.object(3, 0x250d0567);
            bytes.clock();
            bytes.field(43, 3, 2);
            bytes.words(&[1]);
            bytes.0.push(1);
            bytes.words(&[16]);
            bytes.0.push(0);
            for _ in 1..55 {
                bytes.reference(2);
                bytes.reference(3);
            }
        } else {
            for _ in 1..if matches!(fixture, Fixture::Pet) {
                2
            } else {
                24
            } {
                bytes.reference(2);
            }
            bytes.object(3, 0x24ab0560);
            bytes.clock();
            bytes.field(43, 3, 2);
            bytes.words(&[1, 0, 16, 1, 2, 10, 11]);
        }
        openkart_resources::parse_model(&bytes.0, expected).unwrap()
    }

    pub(in crate::actor) fn edited(fixture: Fixture) -> AssetGraph {
        let mut graph = sequence(fixture);
        for id in graph.object_ids() {
            graph.object_mut(id).unwrap();
        }
        for id in graph.fields.keys().copied().collect::<Vec<_>>() {
            graph
                .fields
                .insert(id, graph.field(id).unwrap().clone().into());
        }
        graph
    }

    pub(in crate::actor) fn bits(values: &[f64]) -> Vec<u64> {
        values.iter().map(|value| value.to_bits()).collect()
    }
}
