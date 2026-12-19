pub(crate) mod key_tracks;
pub(crate) mod model;
pub(crate) mod nodes;
pub(crate) mod placement;
pub(crate) mod track;
pub(crate) mod track_auxiliary;
use key_tracks::{KeyCategory, KeyTrack};

use crate::asset_graph::{ObjectRef, ObjectTable};
use crate::mesh_fields::{
    FieldOccurrence, FieldValue, ObjectOccurrence, ObjectValue, OccurrenceEncoding, VertexMesh,
};
use crate::ResourceFloat;
use crate::{read_binary_xml, AssetField, AssetGraph, Reader, Result, RigidMesh, SkinMesh};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(super) struct Parser<'a> {
    pub(super) r: Reader<'a>,
    pub(super) objects: ObjectTable,
    pub(super) fields: BTreeMap<u16, AssetField>,
    pub(super) road_records: BTreeMap<u16, Arc<track::RoadRecords>>,
    object_ids: BTreeSet<u16>,
    field_ids: BTreeSet<u16>,
    depth: usize,
    model: bool,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ControllerBase {
    controller_base_word0: u32,
    cycle_mode: u32,
    reader_discarded_words: [u32; 2],
    frequency: ResourceFloat,
    #[serde(flatten)]
    phase: ControllerPhase,
    start_time_word: u32,
    stop_time_word: u32,
}

#[derive(serde::Serialize)]
struct PathTailBytes {
    #[serde(rename = "$bytes")]
    bytes: [u8; 5],
}

impl PathTailBytes {
    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            bytes: reader.take(5)?.try_into().unwrap(),
        })
    }
}

#[derive(serde::Serialize)]
#[serde(untagged)]
enum ControllerPhase {
    Model {
        phase: u32,
    },
    Track {
        #[serde(rename = "phaseWord")]
        phase_word: u32,
    },
}

impl<'a> Parser<'a> {
    pub(super) fn new(bytes: &'a [u8], model: bool) -> Self {
        Self {
            r: Reader::new(bytes, if model { 1_000_000 } else { 100_000 }),
            objects: ObjectTable::default(),
            fields: BTreeMap::new(),
            road_records: BTreeMap::new(),
            object_ids: BTreeSet::new(),
            field_ids: BTreeSet::new(),
            depth: 0,
            model,
        }
    }
    pub(super) fn occurrence(&mut self) -> Result<ObjectOccurrence> {
        let marker = self.r.u16()?;
        if marker == 0x47bb {
            let id = self.r.u16()?;
            if !self.objects.contains_key(&id) {
                return Err(format!("unknown Object47 reference {id}"));
            }
            return Ok(ObjectOccurrence::new(OccurrenceEncoding::Reference, id));
        }
        if marker != 0x47aa {
            return Err(format!("invalid Object47 marker {marker:x}"));
        }
        let stamp = self.r.u32()?;
        let id = self.r.u16()?;
        if !self.object_ids.insert(id) {
            return Err(format!("duplicate Object47 id {id}"));
        }
        if self.object_ids.len() > 200_000 || self.depth >= 256 {
            return Err("resource object/depth limit".into());
        }
        self.depth += 1;
        let decoded = self.decode_object(stamp, id);
        self.depth -= 1;
        decoded?;
        Ok(ObjectOccurrence::new(OccurrenceEncoding::New, id))
    }
    pub(super) fn value(&mut self) -> Result<ObjectValue> {
        self.occurrence().map(ObjectOccurrence::value)
    }
    pub(super) fn optional_occurrence(&mut self) -> Result<Option<ObjectOccurrence>> {
        self.optional(Self::occurrence)
    }
    fn optional_occurrences<const N: usize>(&mut self) -> Result<[Option<ObjectOccurrence>; N]> {
        let mut slots = [None; N];
        for slot in &mut slots {
            *slot = self.optional_occurrence()?;
        }
        Ok(slots)
    }
    pub(super) fn optional_value(&mut self) -> Result<Option<ObjectValue>> {
        self.optional(Self::value)
    }
    pub(super) fn optional<T>(
        &mut self,
        read: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<Option<T>> {
        (self.r.u8()? != 0).then(|| read(self)).transpose()
    }
    pub(super) fn typed_field<F>(&mut self, decode: F) -> Result<FieldOccurrence>
    where
        F: FnOnce(&mut Self) -> Result<AssetField>,
    {
        let marker = self.r.u16()?;
        let id = self.r.u16()?;
        if marker == 0x27bb {
            if !self.fields.contains_key(&id) {
                return Err(format!("unknown Typed27 reference {id}"));
            }
            return Ok(FieldOccurrence::new(OccurrenceEncoding::Reference, id));
        }
        if marker != 0x27aa {
            return Err(format!("invalid Typed27 marker {marker:x}"));
        }
        if !self.field_ids.insert(id) {
            return Err(format!("duplicate Typed27 id {id}"));
        }
        let value = decode(self)?;
        self.fields.insert(id, value);
        Ok(FieldOccurrence::new(OccurrenceEncoding::New, id))
    }
    pub(super) fn field_value<F>(&mut self, decode: F) -> Result<FieldValue>
    where
        F: FnOnce(&mut Self) -> Result<AssetField>,
    {
        self.typed_field(decode).map(FieldOccurrence::value)
    }
    pub(super) fn optional_field_value<F>(&mut self, decode: F) -> Result<Option<FieldValue>>
    where
        F: FnOnce(&mut Self) -> Result<AssetField>,
    {
        self.optional(|parser| parser.field_value(decode))
    }
    fn base(&mut self) -> Result<ControllerBase> {
        let controller_base_word0 = self.r.u32()?;
        let cycle_mode = self.r.u32()?;
        let reader_discarded_words = [self.r.u32()?, self.r.u32()?];
        let frequency = self.r.f32()?;
        let phase_word = self.r.u32()?;
        let phase = if self.model {
            ControllerPhase::Model { phase: phase_word }
        } else {
            ControllerPhase::Track { phase_word }
        };
        let start_time_word = self.r.u32()?;
        let stop_time_word = self.r.u32()?;
        Ok(ControllerBase {
            controller_base_word0,
            cycle_mode,
            reader_discarded_words,
            frequency,
            phase,
            start_time_word,
            stop_time_word,
        })
    }

    pub(super) fn xml_field(&mut self) -> Result<AssetField> {
        read_binary_xml(&mut self.r).map(AssetField::xml)
    }

    pub(super) fn optional_xml_value(&mut self) -> Result<Option<FieldValue>> {
        self.optional_field_value(Self::xml_field)
    }

    pub(super) fn rigid(&mut self) -> Result<AssetField> {
        Ok(AssetField::Rigid(Arc::new(RigidMesh::parse(
            &mut self.r,
            self.model,
        )?)))
    }
    pub(super) fn vertex_data(&mut self) -> Result<AssetField> {
        let columns = VertexMesh::read_columns(&mut self.r)?;
        let property = (self.r.u8()? != 0).then(|| self.occurrence()).transpose()?;
        Ok(AssetField::Vertex(Arc::new(VertexMesh::finish(
            &mut self.r,
            columns,
            property,
            self.model,
        )?)))
    }
    fn skin(&mut self) -> Result<AssetField> {
        Ok(AssetField::Skin(Arc::new(SkinMesh::parse(&mut self.r)?)))
    }
    pub(super) fn keys(&mut self, category: KeyCategory) -> Result<AssetField> {
        Ok(AssetField::Keys(Arc::new(KeyTrack::read(
            &mut self.r,
            category,
            self.model,
            0,
        )?)))
    }
    fn decode_object(&mut self, stamp: u32, id: u16) -> Result<()> {
        if self.model {
            let class = match stamp {
                0x078c0249 => Some("ReKart"),
                0x0e07033c => Some("Relement"),
                0x192a0446 => Some("ReToonRigid"),
                0x10d40382 => Some("ReTriList"),
                0x23330523 => Some("ReToonSkinned"),
                0x186f0444 => Some("ReCharacter"),
                124650002 => Some("RePet2"),
                _ => None,
            };
            if let Some(class) = class {
                let node = nodes::ModelNode::read(self, class)?;
                self.objects.insert_model_node(id, node);
            } else {
                let value = self.model_object(stamp)?;
                self.objects.insert_model_record(id, value);
            }
        } else if let Some(class) = track::node_class(stamp) {
            let node = nodes::TrackNode::read(self, class)?;
            self.objects.insert_track_node(id, node);
        } else if stamp == track::TRACK_CONTAINER_STAMP {
            let container = track::TrackContainer::read(self)?;
            self.objects.insert_track_container(id, container);
        } else if let Some(kind) = placement::TrackObjectKind::from_stamp(stamp) {
            let placement = placement::TrackPlacement::read(self, id, kind)?;
            self.objects.insert_track_placement(id, placement);
        } else {
            let value = self.track_object(stamp)?;
            self.objects.insert_track_record(id, value);
        }
        Ok(())
    }
}

pub fn parse_track(bytes: &[u8]) -> Result<AssetGraph> {
    let mut p = Parser::new(bytes, false);
    let root = p.occurrence()?;
    p.r.finish()?;
    let id = root.id;
    if !p.objects.is_track_node(id)
        && !matches!(p.objects.object_ref(id), Some(ObjectRef::Course(_)))
    {
        return Err("track root is not TrackContainer or Relement".into());
    }
    Ok(AssetGraph {
        base: None,
        road_records: p.road_records,
        root: json!({"root":root.value(),"rootOccurrence":root}),
        objects: p.objects,
        fields: p.fields,
    })
}

pub fn parse_model(bytes: &[u8], expected: &str) -> Result<AssetGraph> {
    let mut p = Parser::new(bytes, true);
    let root = p.occurrence()?;
    p.r.finish()?;
    let id = root.id;
    let primary_node = p.objects.model_node(id);
    let class = primary_node.map_or_else(
        || {
            p.objects
                .model_record(id)
                .map_or("", model::ModelRecord::class_name)
        },
        |node| node.core.class(),
    );
    let out = if expected == "model" {
        if primary_node.is_none() {
            return Err("model root is not Relement".into());
        }
        let mut pending = vec![id];
        let mut visited = BTreeSet::new();
        let mut nodes = 0;
        let mut meshes = 0;
        while let Some(id) = pending.pop() {
            if !visited.insert(id) {
                continue;
            }
            let Some(node) = p.objects.model_node(id) else {
                continue;
            };
            nodes += 1;
            meshes += usize::from(node.is_mesh());
            pending.extend(node.core.linked_objects().map(|object| object.id));
        }
        if nodes > 100_000 {
            return Err("model node limit".into());
        }
        json!({"root":root,"nodeCount":nodes,"meshCount":meshes})
    } else {
        let wanted = match expected {
            "kartAnimation" => "KartSequence",
            "characterAnimation" => "CharSequence",
            "petSequence" => "PetSequence",
            _ => return Err("unknown model resource kind".into()),
        };
        if class != wanted {
            return Err(format!("expected {wanted} root, got {class}"));
        }
        if expected == "petSequence" {
            json!(root.value())
        } else {
            json!({"root":root})
        }
    };
    Ok(AssetGraph {
        base: None,
        road_records: p.road_records,
        root: out,
        objects: p.objects,
        fields: p.fields,
    })
}
