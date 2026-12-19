use super::track::{RoadRecord, RoadRecords};
use super::Parser;
use crate::mesh_fields::{nonfinite, vector_projection_height, FieldValue, ObjectValue};
use crate::{Reader, ResourceFloat, Result};
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;

type Point = [ResourceFloat; 3];

#[derive(Clone, Copy, Serialize)]
pub struct PlacementTransform {
    pub(crate) basis: [Point; 3],
    pub(crate) position: Point,
    pub(crate) scale: Point,
}

impl PlacementTransform {
    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            basis: [
                reader.vec3_words()?,
                reader.vec3_words()?,
                reader.vec3_words()?,
            ],
            position: reader.vec3_words()?,
            scale: reader.vec3_words()?,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrackObjectKind {
    Basic,
    Road,
    Dummy,
    BlackPlane,
    Mesh,
    EventMesh,
    Minimap,
    ItemCube,
    Lucci,
    Movable,
}

impl TrackObjectKind {
    pub(super) fn from_stamp(stamp: u32) -> Option<Self> {
        Some(match stamp {
            0x1953044c => Self::Basic,
            0x7de0249 => Self::Road,
            0xaa802cf => Self::Dummy,
            0x1cf80490 => Self::BlackPlane,
            0x7d40250 => Self::Mesh,
            0x195b0452 => Self::EventMesh,
            0x1140038e => Self::Minimap,
            0x14b603d1 => Self::ItemCube,
            0xa8e02b3 => Self::Lucci,
            0x2e6105e0 => Self::Movable,
            _ => return None,
        })
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Basic => "TrackObject",
            Self::Road => "ToRoad",
            Self::Dummy => "ToDummy",
            Self::BlackPlane => "ToBlackPlane",
            Self::Mesh => "ToMesh",
            Self::EventMesh => "ToEventMesh",
            Self::Minimap => "ToMinimap",
            Self::ItemCube => "ToItemCube",
            Self::Lucci => "ToLucci",
            Self::Movable => "ToMovableObject",
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlackPlane {
    pub vertices: [Point; 4],
    pub plane_normal: Point,
    pub edge_enabled: [u8; 4],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Minimap {
    pub(crate) center_x: ResourceFloat,
    pub(crate) center_y: ResourceFloat,
    pub(crate) scale: ResourceFloat,
    pub(crate) canvas_width: u32,
    pub(crate) canvas_height: u32,
    pub(crate) padding: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Mesh {
    indices: Vec<u16>,
    positions: Vec<Point>,
    #[serde(skip_serializing_if = "Option::is_none")]
    event_name: Option<String>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum PlacementFields {
    Basic {},
    Road {
        cyclic: bool,
    },
    Transformed {
        transform: PlacementTransform,
        #[serde(rename = "instanceOrdinal", skip_serializing_if = "Option::is_none")]
        instance_ordinal: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        object: Option<ObjectValue>,
    },
    BlackPlane(BlackPlane),
    Minimap(Minimap),
    Mesh(Mesh),
}

pub(crate) struct TrackPlacement {
    pub(crate) kind: TrackObjectKind,
    pub(crate) name: String,
    pub(crate) property: Option<FieldValue>,
    fields: PlacementFields,
}

impl TrackPlacement {
    pub(super) fn read(parser: &mut Parser<'_>, id: u16, kind: TrackObjectKind) -> Result<Self> {
        let name = parser.r.string()?;
        let property = parser.optional_xml_value()?;
        let fields = match kind {
            TrackObjectKind::Basic => PlacementFields::Basic {},
            TrackObjectKind::Road => {
                let cyclic = parser.r.u8()? != 0;
                let rows = RoadRecords::read(&mut parser.r)?;
                parser.road_records.insert(id, Arc::new(rows));
                PlacementFields::Road { cyclic }
            }
            TrackObjectKind::Dummy
            | TrackObjectKind::ItemCube
            | TrackObjectKind::Lucci
            | TrackObjectKind::Movable => {
                let transform = PlacementTransform::read(&mut parser.r)?;
                let object = matches!(kind, TrackObjectKind::Movable)
                    .then(|| parser.value())
                    .transpose()?;
                let instance_ordinal = (!matches!(kind, TrackObjectKind::Dummy))
                    .then(|| parser.r.u32())
                    .transpose()?;
                PlacementFields::Transformed {
                    transform,
                    instance_ordinal,
                    object,
                }
            }
            TrackObjectKind::BlackPlane => PlacementFields::BlackPlane(BlackPlane {
                vertices: [
                    parser.r.vec3_words()?,
                    parser.r.vec3_words()?,
                    parser.r.vec3_words()?,
                    parser.r.vec3_words()?,
                ],
                plane_normal: parser.r.vec3_words()?,
                edge_enabled: [
                    parser.r.u8()?,
                    parser.r.u8()?,
                    parser.r.u8()?,
                    parser.r.u8()?,
                ],
            }),
            TrackObjectKind::Minimap => PlacementFields::Minimap(Minimap {
                center_x: parser.r.f32()?,
                center_y: parser.r.f32()?,
                scale: parser.r.f32()?,
                canvas_width: parser.r.u32()?,
                canvas_height: parser.r.u32()?,
                padding: parser.r.u32()?,
            }),
            TrackObjectKind::Mesh | TrackObjectKind::EventMesh => PlacementFields::Mesh(Mesh {
                indices: (0..parser.r.u16()?)
                    .map(|_| parser.r.u16())
                    .collect::<Result<_>>()?,
                positions: (0..parser.r.u16()?)
                    .map(|_| parser.r.vec3_words())
                    .collect::<Result<_>>()?,
                event_name: matches!(kind, TrackObjectKind::EventMesh)
                    .then(|| parser.r.string())
                    .transpose()?,
            }),
        };
        Ok(Self {
            kind,
            name,
            property,
            fields,
        })
    }

    pub(crate) fn transform(&self) -> Option<PlacementTransform> {
        match self.fields {
            PlacementFields::Transformed { transform, .. } => Some(transform),
            _ => None,
        }
    }

    pub(crate) fn instance_ordinal(&self) -> Option<u32> {
        match self.fields {
            PlacementFields::Transformed {
                instance_ordinal, ..
            } => instance_ordinal,
            _ => None,
        }
    }

    pub(crate) fn minimap(&self) -> Option<&Minimap> {
        match &self.fields {
            PlacementFields::Minimap(settings) => Some(settings),
            _ => None,
        }
    }

    pub(crate) fn black_plane(&self) -> Option<&BlackPlane> {
        match &self.fields {
            PlacementFields::BlackPlane(plane) => Some(plane),
            _ => None,
        }
    }

    pub(crate) fn object(&self) -> Option<u16> {
        match self.fields {
            PlacementFields::Transformed { object, .. } => object.map(|object| object.id),
            _ => None,
        }
    }

    pub(crate) fn road_cycle(&self) -> Option<bool> {
        match self.fields {
            PlacementFields::Road { cyclic } => Some(cyclic),
            _ => None,
        }
    }

    /// Local wire fields in key order around the nested object and XML links.
    pub(crate) fn admission_heights(&self) -> (usize, usize) {
        match &self.fields {
            PlacementFields::Basic {} | PlacementFields::Road { .. } => (1, 0),
            PlacementFields::Transformed { transform, .. } => (
                1,
                (1 + vector_projection_height(&transform.basis)).max(
                    3 + usize::from(
                        transform
                            .position
                            .iter()
                            .chain(&transform.scale)
                            .any(nonfinite),
                    ),
                ),
            ),
            PlacementFields::BlackPlane(plane) => (
                2 + usize::from(plane.plane_normal.iter().any(nonfinite)),
                vector_projection_height(&plane.vertices),
            ),
            PlacementFields::Minimap(settings) => (
                1 + usize::from(
                    [&settings.center_x, &settings.center_y]
                        .into_iter()
                        .any(nonfinite),
                ),
                1 + usize::from(nonfinite(&settings.scale)),
            ),
            PlacementFields::Mesh(mesh) => (
                vector_projection_height(&mesh.positions)
                    .max(1 + usize::from(!mesh.indices.is_empty())),
                0,
            ),
        }
    }

    pub(crate) fn summary_positions_height(&self) -> usize {
        match &self.fields {
            PlacementFields::Mesh(mesh) => vector_projection_height(&mesh.positions),
            _ => 1,
        }
    }

    pub(crate) fn wire<'a>(&'a self, road: Option<&'a RoadRecords>) -> impl Serialize + 'a {
        #[derive(Serialize)]
        struct Wire<'a> {
            kind: &'static str,
            name: &'a str,
            property: Option<FieldValue>,
            #[serde(flatten)]
            fields: &'a PlacementFields,
            #[serde(skip_serializing_if = "Option::is_none")]
            records: Option<&'a [RoadRecord]>,
        }

        Wire {
            kind: self.kind.label(),
            name: &self.name,
            property: self.property,
            fields: &self.fields,
            records: road.map(|road| road.records.as_slice()),
        }
    }

    pub(crate) fn projection(&self) -> Value {
        serde_json::to_value(self.wire(None)).expect("serializable track placement")
    }
}
