//! Cold admission decisions and occurrence identities. Provenance extensions
//! survive the public ledger round trip without participating in rule evaluation.
use super::event::{event, parsed_event};
use super::sections::{obstacle, parsed_obstacle, ObstacleAdmission};
use super::{arr, cstr, expand, movable_type, only_item, text};
pub(super) use crate::occurrence_value::OccurrenceValue;
use crate::{
    mesh_fields::ObjectOccurrence,
    object_parser::placement::{TrackObjectKind, TrackPlacement},
    AssetField, AssetGraph, Result,
};
use serde::Serialize;
use serde_json::{value::RawValue, Number, Value};
use std::borrow::Cow;

fn raw(value: &Value) -> Box<RawValue> {
    RawValue::from_string(value.to_string()).expect("serializable admission input")
}

#[derive(Serialize)]
#[serde(transparent)]
pub(super) struct Provenance {
    wire: Box<RawValue>,
    #[serde(skip)]
    pub(super) logical_path: String,
}

impl Provenance {
    pub(super) fn from_wire(value: &Value) -> Self {
        Self {
            wire: raw(value),
            logical_path: text(&value["logicalPath"]).to_owned(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum OccurrenceKind {
    TrackObject,
    RouteSurface,
    Weather,
    RoadDescriptor,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Occurrence {
    pub(super) kind: OccurrenceKind,
    pub(super) index: Number,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) encoding: Option<OccurrenceValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) object_id: Option<OccurrenceValue>,
    pub(super) class_name: OccurrenceValue,
    pub(super) name: OccurrenceValue,
    pub(super) detail: Option<String>,
}

#[derive(Serialize)]
pub(super) struct AdmissionBase<'a> {
    pub(super) occurrence: Occurrence,
    pub(super) mode: &'a str,
    pub(super) source: &'a Provenance,
}

#[derive(Clone, Copy, Default)]
pub(super) struct ParsedProperty<'a> {
    pub(super) movable_type: Option<&'a str>,
    pub(super) only_item: bool,
    pub(super) model: Option<&'a str>,
    pub(super) size: Option<&'a str>,
    pub(super) road_sound: Option<&'a str>,
    pub(super) vel_factor: Option<&'a str>,
    pub(super) sound: Option<&'a crate::BinaryXml>,
}

impl<'a> ParsedProperty<'a> {
    pub(super) fn read(graph: &'a AssetGraph, placement: &TrackPlacement) -> Option<Self> {
        let Some(reference) = placement.property else {
            return Some(Self::default());
        };
        let AssetField::Xml(xml) = graph.typed_field(reference.id)? else {
            return None;
        };
        let sound = xml.source.children.iter().find(|node| {
            cstr(&node.name) == "sound"
                && node
                    .attributes
                    .iter()
                    .any(|attr| cstr(&attr.name) == "filename" && !cstr(&attr.value).is_empty())
        });
        if placement.kind == TrackObjectKind::Movable {
            let object = xml
                .source
                .children
                .iter()
                .find(|node| cstr(&node.name) == "object");
            let attr = |name| {
                object?
                    .attributes
                    .iter()
                    .find(|attr| cstr(&attr.name) == name)
                    .map(|attr| attr.value.as_str())
            };
            return Some(Self {
                movable_type: attr("type").map(cstr),
                only_item: attr("onlyItemGame")
                    .is_some_and(|value| cstr(&value.to_lowercase()) == "true"),
                model: attr("model").map(cstr),
                size: attr("size").map(cstr),
                vel_factor: attr("velFactor"),
                road_sound: xml
                    .source
                    .children
                    .iter()
                    .filter(|node| cstr(&node.name) == "road")
                    .flat_map(|node| &node.attributes)
                    .find(|attr| cstr(&attr.name) == "sound")
                    .map(|attr| cstr(&attr.value).trim())
                    .filter(|name| !name.is_empty()),
                sound,
            });
        }
        Some(Self {
            sound: sound.filter(|_| placement.kind == TrackObjectKind::Dummy),
            ..Self::default()
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct ParsedPlacementSource<'a> {
    graph: &'a AssetGraph,
    id: u16,
    depth: usize,
}

impl<'a> ParsedPlacementSource<'a> {
    pub(super) fn native(graph: &'a AssetGraph, id: u16, depth: usize) -> Self {
        Self { graph, id, depth }
    }

    fn expand(self) -> Result<Value> {
        let object = self
            .graph
            .object(self.id)
            .ok_or("Asset graph object reference is dangling")?;
        expand(self.graph, object, self.depth)
    }
}

pub(super) enum PlacementIdentity {
    Native(ObjectOccurrence),
    Request {
        encoding: OccurrenceValue,
        id: OccurrenceValue,
    },
}

impl PlacementIdentity {
    pub(super) fn from_wire(wire: &Value) -> Self {
        Self::Request {
            encoding: OccurrenceValue::from_wire(&wire["encoding"]),
            id: OccurrenceValue::from_wire(&wire["id"]),
        }
    }

    fn occurrence_fields(&self) -> (OccurrenceValue, OccurrenceValue) {
        match self {
            Self::Native(occurrence) => (
                OccurrenceValue::text(occurrence.encoding.label()),
                OccurrenceValue::Number(occurrence.id.into()),
            ),
            Self::Request { encoding, id } => (encoding.clone(), id.clone()),
        }
    }
}

pub(super) enum OccurrenceInput<'a> {
    Projected {
        source: PlacementIdentity,
        object: &'a Value,
    },
    Parsed {
        source: PlacementIdentity,
        placement: &'a TrackPlacement,
        property: ParsedProperty<'a>,
        graph_source: ParsedPlacementSource<'a>,
    },
}

impl<'a> OccurrenceInput<'a> {
    pub(super) fn read(wire: &'a Value) -> Self {
        Self::Projected {
            source: PlacementIdentity::from_wire(wire),
            object: &wire["value"],
        }
    }

    pub(super) fn kind(&self) -> &str {
        match self {
            Self::Projected { object, .. } => text(&object["kind"]),
            Self::Parsed { placement, .. } => placement.kind.label(),
        }
    }

    pub(super) fn name(&self) -> &str {
        match self {
            Self::Projected { object, .. } => text(&object["name"]),
            Self::Parsed { placement, .. } => &placement.name,
        }
    }

    pub(super) fn movable_type(&self) -> &str {
        match self {
            Self::Projected { object, .. } => movable_type(object),
            Self::Parsed { property, .. } => super::movable_type_label(property.movable_type),
        }
    }

    pub(super) fn only_item(&self) -> bool {
        match self {
            Self::Projected { object, .. } => only_item(object),
            Self::Parsed { property, .. } => property.only_item,
        }
    }

    pub(super) fn has_sound(&self) -> bool {
        match self {
            Self::Projected { object, .. } => {
                arr(&object["property"]["children"]).iter().any(|child| {
                    child["name"] == "sound"
                        && arr(&child["attributes"]).iter().any(|attribute| {
                            attribute["name"] == "filename" && !text(&attribute["value"]).is_empty()
                        })
                })
            }
            Self::Parsed { property, .. } => property.sound.is_some(),
        }
    }

    pub(super) fn obstacle(&self) -> Result<ObstacleAdmission> {
        match self {
            Self::Projected { object, .. } => obstacle(object),
            Self::Parsed {
                graph_source,
                placement,
                property,
                ..
            } => {
                if let Some(result) =
                    parsed_obstacle(graph_source.graph, placement, property.vel_factor)
                {
                    return result;
                }
                obstacle(&graph_source.expand()?)
            }
        }
    }

    pub(super) fn event_detail(&self, shared: bool) -> Result<(bool, String)> {
        match self {
            Self::Projected { object, .. } => Ok(event(object).ledger_detail(shared)),
            Self::Parsed {
                graph_source,
                placement,
                ..
            } => {
                if let Some(admission) = parsed_event(graph_source.graph, placement) {
                    return Ok(admission.ledger_detail(shared));
                }
                let object = graph_source.expand()?;
                Ok(event(&object).ledger_detail(shared))
            }
        }
    }
}

pub(super) fn occurrence_base<'a>(
    occurrence: &OccurrenceInput<'_>,
    index: usize,
    mode: &'a str,
    source: &'a Provenance,
) -> AdmissionBase<'a> {
    let detail = (occurrence.kind() == "ToMovableObject").then(|| occurrence.movable_type().into());
    let occurrence = match occurrence {
        OccurrenceInput::Projected { source, object } => {
            let (encoding, object_id) = source.occurrence_fields();
            Occurrence {
                kind: OccurrenceKind::TrackObject,
                index: index.into(),
                encoding: Some(encoding),
                object_id: Some(object_id),
                class_name: OccurrenceValue::from_wire(&object["kind"]),
                name: OccurrenceValue::from_wire(&object["name"]),
                detail,
            }
        }
        OccurrenceInput::Parsed {
            source, placement, ..
        } => {
            let (encoding, object_id) = source.occurrence_fields();
            Occurrence {
                kind: OccurrenceKind::TrackObject,
                index: index.into(),
                encoding: Some(encoding),
                object_id: Some(object_id),
                class_name: OccurrenceValue::text(placement.kind.label()),
                name: OccurrenceValue::text(&placement.name),
                detail,
            }
        }
    };
    AdmissionBase {
        occurrence,
        mode,
        source,
    }
}

pub(super) fn weather_base<'a>(
    index: i32,
    class_name: &str,
    name: &str,
    detail: String,
    mode: &'a str,
    source: &'a Provenance,
) -> AdmissionBase<'a> {
    AdmissionBase {
        occurrence: Occurrence {
            kind: OccurrenceKind::Weather,
            index: index.into(),
            encoding: None,
            object_id: None,
            class_name: OccurrenceValue::text(class_name),
            name: OccurrenceValue::text(name),
            detail: Some(detail),
        },
        mode,
        source,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Decision {
    Admit,
    Omit,
    Block,
}

#[derive(Serialize)]
pub(super) struct Rule {
    pub(super) producer: &'static str,
    pub(super) consumer: Cow<'static, str>,
    pub(super) owner: &'static str,
    pub(super) lifecycle: &'static str,
    pub(super) order: &'static str,
    pub(super) decision: Decision,
    pub(super) reason: &'static str,
}

#[derive(Serialize)]
pub(super) struct AdmissionRecord<'a> {
    #[serde(flatten)]
    base: AdmissionBase<'a>,
    #[serde(flatten)]
    rule: Rule,
}

pub(super) fn record(base: AdmissionBase<'_>, rule: Rule) -> AdmissionRecord<'_> {
    AdmissionRecord { base, rule }
}
