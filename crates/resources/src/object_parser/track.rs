use super::Parser;
use crate::{
    asset_graph::ObjectRef,
    mesh_fields::{ObjectOccurrence, ObjectValues},
};
use crate::{Reader, ResourceFloat, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::OnceLock;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RoadFrame {
    pub(crate) position: [ResourceFloat; 3],
    pub(crate) stored_forward: [ResourceFloat; 3],
    pub(crate) up: [ResourceFloat; 3],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RoadRecord {
    pub(crate) name: String,
    pub(crate) positions: Vec<[ResourceFloat; 3]>,
    pub(crate) gate_indices: Vec<[u16; 3]>,
    pub(crate) surface: String,
    pub(crate) surface_indices: Vec<[u16; 3]>,
    pub(crate) frames: Vec<RoadFrame>,
}

pub struct RoadRecords {
    pub(crate) records: Vec<RoadRecord>,
    wire: OnceLock<Value>,
    pub(crate) wire_height: usize,
}

impl RoadRecords {
    pub(super) fn read(reader: &mut Reader<'_>) -> Result<Self> {
        let records = (0..reader.count(1_000_000)?)
            .map(|_| read_road_record(reader))
            .collect::<Result<_>>()?;
        Ok(Self::new(records))
    }

    fn new(records: Vec<RoadRecord>) -> Self {
        let marker = |value: &ResourceFloat| !f32::from_bits(value.0).is_finite();
        let mut height = if records.is_empty() { 1 } else { 3 };
        for record in &records {
            if !record.gate_indices.is_empty() || !record.surface_indices.is_empty() {
                height = height.max(5);
            }
            if !record.positions.is_empty() {
                height = height.max(5 + usize::from(record.positions.iter().flatten().any(marker)));
            }
            if !record.frames.is_empty() {
                let special = record.frames.iter().any(|frame| {
                    frame
                        .position
                        .iter()
                        .chain(&frame.stored_forward)
                        .chain(&frame.up)
                        .any(marker)
                });
                height = height.max(6 + usize::from(special));
            }
        }
        Self {
            records,
            wire: OnceLock::new(),
            wire_height: height,
        }
    }

    pub(crate) fn compatibility(&self, base: &Value) -> &Value {
        self.wire.get_or_init(|| {
            let mut wire = base.clone();
            wire["records"] = json!(self.records);
            wire
        })
    }
}

fn read_road_record(r: &mut Reader<'_>) -> Result<RoadRecord> {
    let name = r.string()?;
    let positions = (0..r.count(1_000_000)?)
        .map(|_| r.vec3_words())
        .collect::<Result<_>>()?;
    let gate_indices = (0..r.count(1_000_000)?)
        .map(|_| r.triple_u16())
        .collect::<Result<_>>()?;
    let surface = r.string()?;
    let surface_indices = (0..r.count(1_000_000)?)
        .map(|_| r.triple_u16())
        .collect::<Result<_>>()?;
    let frames = (0..r.count(1_000_000)?)
        .map(|_| {
            Ok(RoadFrame {
                position: r.vec3_words()?,
                stored_forward: r.vec3_words()?,
                up: r.vec3_words()?,
            })
        })
        .collect::<Result<_>>()?;
    Ok(RoadRecord {
        name,
        positions,
        gate_indices,
        surface,
        surface_indices,
        frames,
    })
}

pub(super) fn node_class(stamp: u32) -> Option<&'static str> {
    match stamp {
        0xe07033c => Some("Relement"),
        0x10d40382 => Some("ReTriList"),
        0x14fc03f8 => Some("ReTriStrip"),
        0x192a0446 => Some("ReToonRigid"),
        0x189f0442 => Some("ReBillboard"),
        0xcf20300 => Some("ReCamera"),
        _ => None,
    }
}

pub(crate) const TRACK_CONTAINER_STAMP: u32 = 0x28f90598;

pub(crate) struct TrackContainer {
    pub(crate) name: String,
    pub(crate) scene: ObjectOccurrence,
    pub(crate) objects: Vec<ObjectOccurrence>,
}

impl TrackContainer {
    pub(super) fn read(parser: &mut Parser<'_>) -> Result<Self> {
        let name = parser.r.string()?;
        let scene = parser.occurrence()?;
        if !parser.objects.is_track_node(scene.id) {
            return Err("TrackContainer scene is not Relement".into());
        }
        let objects = (0..parser.r.count(1_000_000)?)
            .map(|_| parser.occurrence())
            .collect::<Result<Vec<_>>>()?;
        if objects.iter().any(|row| {
            !matches!(
                parser.objects.object_ref(row.id),
                Some(ObjectRef::Placement(_))
            )
        }) {
            return Err("TrackContainer has invalid TrackObject".into());
        }
        Ok(Self {
            name,
            scene,
            objects,
        })
    }

    pub(crate) fn projection(&self) -> Value {
        serde_json::to_value(self).expect("serializable track container")
    }
}

impl Serialize for TrackContainer {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut out = serializer.serialize_struct("TrackContainer", 6)?;
        out.serialize_field("kind", "track")?;
        out.serialize_field("name", &self.name)?;
        out.serialize_field("scene", &self.scene.value())?;
        out.serialize_field("sceneOccurrence", &self.scene)?;
        out.serialize_field("trackObjects", &ObjectValues(&self.objects))?;
        out.serialize_field("trackObjectOccurrences", &self.objects)?;
        out.end()
    }
}
