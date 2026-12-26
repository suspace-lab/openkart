use super::{add, f, normalize, scale, source::Source, sub, TrackNumber, TrackPoint, V};
use crate::object_parser::{
    placement::{TrackObjectKind, TrackPlacement},
    track::TrackContainer,
};
use crate::{AssetField, AssetGraph, BinaryXml, Result};
use serde::Serialize;
#[cfg(test)]
use serde_json::json;
use std::collections::BTreeMap;

#[derive(Clone, Serialize)]
struct CourseFrame {
    position: TrackPoint,
    forward: TrackPoint,
    up: TrackPoint,
}

struct StoredFrame {
    position: V,
    forward: V,
    up: V,
}

struct RoadRecord<'a> {
    name: Option<&'a str>,
    surface: &'a str,
    positions: Vec<V>,
    gate_indices: Vec<[usize; 3]>,
    surface_indices: Vec<Vec<usize>>,
    frames: Vec<StoredFrame>,
}

struct Road<'a> {
    name: &'a str,
    cyclic: bool,
    records: Vec<RoadRecord<'a>>,
}

impl<'a> Road<'a> {
    fn from_source(row: Source<'a>, recorded: bool) -> Self {
        if let Some(road) = row.road() {
            return Self::from_records(
                row.field("name").text(),
                row.field("cyclic").boolean(),
                road,
                recorded,
            );
        }
        Self {
            name: row.field("name").text(),
            cyclic: row.field("cyclic").boolean(),
            records: row
                .field("records")
                .array()
                .map(|record| RoadRecord {
                    name: record.field("name").string(),
                    surface: record.field("surface").text(),
                    positions: record
                        .field("positions")
                        .array()
                        .map(Source::vector)
                        .collect(),
                    gate_indices: record
                        .field("gateIndices")
                        .array()
                        .map(|indices| {
                            std::array::from_fn(|index| indices.index(index).number() as usize)
                        })
                        .collect(),
                    surface_indices: if recorded {
                        record
                            .field("surfaceIndices")
                            .array()
                            .map(|indices| {
                                indices
                                    .array()
                                    .map(|index| index.number() as usize)
                                    .collect()
                            })
                            .collect()
                    } else {
                        Vec::new()
                    },
                    frames: record
                        .field("frames")
                        .array()
                        .map(|frame| StoredFrame {
                            position: frame.field("position").vector(),
                            forward: frame.field("storedForward").vector(),
                            up: frame.field("up").vector(),
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    fn from_records(
        name: &'a str,
        cyclic: bool,
        road: &'a crate::RoadRecords,
        recorded: bool,
    ) -> Self {
        let vector =
            |source: [crate::ResourceFloat; 3]| source.map(|value| f32::from_bits(value.0) as f64);
        Self {
            name,
            cyclic,
            records: road
                .records
                .iter()
                .map(|record| RoadRecord {
                    name: Some(&record.name),
                    surface: &record.surface,
                    positions: record.positions.iter().copied().map(vector).collect(),
                    gate_indices: record
                        .gate_indices
                        .iter()
                        .map(|indices| indices.map(usize::from))
                        .collect(),
                    surface_indices: if recorded {
                        record
                            .surface_indices
                            .iter()
                            .map(|indices| {
                                indices.iter().map(|&index| usize::from(index)).collect()
                            })
                            .collect()
                    } else {
                        Vec::new()
                    },
                    frames: record
                        .frames
                        .iter()
                        .map(|frame| StoredFrame {
                            position: vector(frame.position),
                            forward: vector(frame.stored_forward),
                            up: vector(frame.up),
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

enum CourseDirective<'a> {
    Road {
        name: Option<&'a str>,
        start: Option<&'a str>,
        end: Option<&'a str>,
        final_record: Option<&'a str>,
        reverse: bool,
    },
    Branch(Vec<Vec<CourseDirective<'a>>>),
}

fn read_directives(source: Source<'_>) -> Vec<CourseDirective<'_>> {
    source
        .field("children")
        .array()
        .filter_map(|child| match child.field("name").text() {
            "road" => Some(CourseDirective::Road {
                name: child.attribute("name"),
                start: child.attribute("start"),
                end: child.attribute("end"),
                final_record: child.attribute("final"),
                reverse: matches!(
                    child
                        .attribute("reverse")
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .as_str(),
                    "1" | "true" | "yes"
                ),
            }),
            "branch" => Some(CourseDirective::Branch(
                child
                    .field("children")
                    .array()
                    .map(read_directives)
                    .collect(),
            )),
            _ => None,
        })
        .collect()
}

fn read_xml_directives(source: &BinaryXml) -> Vec<CourseDirective<'_>> {
    source
        .children
        .iter()
        .filter_map(|child| {
            let attr = |name: &str| {
                child
                    .attributes
                    .iter()
                    .find(|row| row.name == name)
                    .map(|row| row.value.as_str())
            };
            match child.name.as_str() {
                "road" => Some(CourseDirective::Road {
                    name: attr("name"),
                    start: attr("start"),
                    end: attr("end"),
                    final_record: attr("final"),
                    reverse: matches!(
                        attr("reverse").unwrap_or("").to_ascii_lowercase().as_str(),
                        "1" | "true" | "yes"
                    ),
                }),
                "branch" => Some(CourseDirective::Branch(
                    child.children.iter().map(read_xml_directives).collect(),
                )),
                _ => None,
            }
        })
        .collect()
}

fn frame(row: &StoredFrame, reverse: bool) -> CourseFrame {
    CourseFrame {
        position: TrackPoint::from_client(row.position),
        forward: TrackPoint::from_client(if reverse {
            scale(row.forward, -1.)
        } else {
            row.forward
        }),
        up: TrackPoint::from_client(row.up),
    }
}

fn length(frames: &[CourseFrame]) -> f64 {
    let mut length = 0.;
    for w in frames.windows(2) {
        let a = w[0].position.world();
        let b = w[1].position.world();
        let d = sub(b, a);
        let n = f(f(f(f(d[0] * d[0]) + f(d[2] * d[2])) + f(d[1] * d[1])).sqrt());
        length = f(length + f(n))
    }
    length
}

#[derive(Clone, Copy, Serialize)]
struct CourseGate<'a> {
    triangles: [[TrackPoint; 3]; 2],
    normal: TrackPoint,
    #[serde(rename = "final")]
    is_final: bool,
    name: &'a str,
}

#[derive(Clone)]
struct Edge {
    gate: usize,
    section: Option<usize>,
}

#[derive(Clone)]
struct Section {
    sequence: usize,
    frames: Vec<CourseFrame>,
    length: f64,
    surface: String,
    outgoing: Vec<Edge>,
    incoming: Vec<Edge>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RouteEdge<'a> {
    gate: CourseGate<'a>,
    gate_id: usize,
    section: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RouteSection<'a> {
    sequence_index: usize,
    frames: Vec<CourseFrame>,
    length: TrackNumber,
    surface: String,
    outgoing: Vec<RouteEdge<'a>>,
    incoming: Vec<RouteEdge<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RouteSummary<'a> {
    sections: Vec<RouteSection<'a>>,
    recorded_course_triangles: Vec<Vec<TrackPoint>>,
    first_section: usize,
    last_section: usize,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    reverse_podium: bool,
    start: CourseFrame,
}

struct Course<'a, 'roads> {
    roads: &'roads BTreeMap<&'a str, Vec<Road<'a>>>,
    sections: Vec<Section>,
    order: Vec<usize>,
    gates: Vec<CourseGate<'a>>,
    recorded: Vec<Vec<TrackPoint>>,
}

impl<'a> Course<'a, '_> {
    fn section(&mut self, sequence: usize) -> usize {
        let id = self.sections.len();
        self.sections.push(Section {
            sequence,
            frames: vec![],
            length: 0.,
            surface: String::new(),
            outgoing: vec![],
            incoming: vec![],
        });
        id
    }
    fn connect(&mut self, from: &[usize], to: usize, gate: usize) {
        if from.is_empty() {
            self.sections[to].incoming.push(Edge {
                gate,
                section: None,
            })
        } else {
            for &s in from {
                self.sections[s].outgoing.push(Edge {
                    gate,
                    section: Some(to),
                });
                self.sections[to].incoming.push(Edge {
                    gate,
                    section: Some(s),
                })
            }
        }
    }
    fn gate(&mut self, record: &RoadRecord<'a>, reverse: bool, final_: bool) -> Result<usize> {
        let name = record.name.unwrap_or("");
        if record.gate_indices.len() < 2 || record.frames.is_empty() {
            return Err(format!(
                "ToRoad record {} is missing gate or route frames",
                name
            ));
        }
        let get = |index| -> Result<V> {
            record
                .positions
                .get(index)
                .copied()
                .ok_or_else(|| format!("ToRoad record {} gate index out of bounds", name))
        };
        let [a, b, c] = record.gate_indices[0];
        let [d, e, g] = record.gate_indices[1];
        let (a, b, c) = (get(a)?, get(b)?, get(c)?);
        let (d, e, g) = (get(d)?, get(e)?, get(g)?);
        let left = scale(normalize(sub(a, b)), 0.5);
        let right = scale(normalize(sub(e, g)), 0.5);
        let first = if reverse {
            [b, a, add(c, left)]
        } else {
            [a, b, add(c, left)]
        };
        let second = if reverse {
            [add(d, right), g, e]
        } else {
            [add(d, right), e, g]
        };
        let normal = record.frames[0].forward;
        let id = self.gates.len();
        self.gates.push(CourseGate {
            triangles: [
                first.map(TrackPoint::from_client),
                second.map(TrackPoint::from_client),
            ],
            normal: TrackPoint::from_client(if reverse { scale(normal, -1.) } else { normal }),
            is_final: final_,
            name,
        });
        Ok(id)
    }
    fn parse(
        &mut self,
        directives: &[CourseDirective<'a>],
        start: usize,
        sequence: &mut usize,
        close: bool,
    ) -> Result<Vec<usize>> {
        let mut b = Vec::new();
        let mut d = self.section(start);
        *sequence = start;
        for directive in directives {
            match *directive {
                CourseDirective::Road {
                    name,
                    start: begin,
                    end,
                    final_record,
                    reverse,
                } => {
                    let roads = self.roads;
                    let candidates = name.and_then(|n| roads.get(n));
                    let mut selected = None;
                    let mut score = -1;
                    for road in candidates.into_iter().flatten() {
                        let records = &road.records;
                        let contains = |s: Option<&str>| {
                            s.is_some_and(|s| records.iter().any(|r| r.name == Some(s)))
                        };
                        let s = (if contains(begin) { 2 } else { 0 })
                            + (if contains(end) { 2 } else { 0 })
                            + (if !records.is_empty() { 1 } else { 0 });
                        if s > score {
                            score = s;
                            selected = Some(road)
                        }
                    }
                    let road = selected.ok_or_else(|| {
                        format!(
                            "<course> references missing ToRoad: {}",
                            name.unwrap_or("<missing name>")
                        )
                    })?;
                    let records = &road.records;
                    let count = records.len();
                    if count == 0 {
                        return Err(format!("ToRoad {} has no records", road.name));
                    }
                    let index = |name: Option<&str>, fallback: isize| {
                        name.and_then(|name| records.iter().position(|r| r.name == Some(name)))
                            .map(|n| n as isize)
                            .unwrap_or(fallback)
                    };
                    let first = index(begin, 0) as usize;
                    let last = index(end, -1);
                    let last = if last >= 0 {
                        last as usize
                    } else if road.cyclic && first != 0 {
                        first - 1
                    } else {
                        count - 1
                    };
                    let final_ = index(final_record, -1);
                    let mut current = first;
                    let mut emitted = 0;
                    loop {
                        let next = if reverse {
                            (current + count - 1) % count
                        } else {
                            (current + 1) % count
                        };
                        let record = &records[current];
                        for indices in &record.surface_indices {
                            let mut triangle = Vec::with_capacity(indices.len());
                            for i in indices {
                                let position = record
                                    .positions
                                    .get(*i)
                                    .ok_or("ToRoad surface triangle references a missing vertex")?;
                                triangle.push(TrackPoint::from_client(*position));
                            }
                            self.recorded.push(triangle);
                        }
                        let gate = self.gate(record, reverse, current as isize == final_)?;
                        self.connect(&b, d, gate);
                        if !reverse {
                            self.sections[d].frames =
                                record.frames.iter().map(|v| frame(v, false)).collect();
                            self.sections[d].surface = record.surface.into()
                        } else {
                            let next_record = &records[next];
                            let next_frames = &next_record.frames;
                            if next_frames.is_empty() {
                                return Err(format!(
                                    "ToRoad {}/{} is missing reverse frames",
                                    road.name,
                                    next_record.name.unwrap_or("")
                                ));
                            }
                            if current == first {
                                let initial = record
                                    .frames
                                    .first()
                                    .ok_or("ToRoad reverse first frame missing")?;
                                self.sections[d].frames.push(frame(initial, true))
                            }
                            self.sections[d]
                                .frames
                                .extend(next_frames.iter().rev().map(|v| frame(v, true)));
                            self.sections[d].surface = next_record.surface.into()
                        }
                        self.sections[d].length = length(&self.sections[d].frames);
                        self.order.push(d);
                        b = vec![d];
                        *sequence += 1;
                        d = self.section(*sequence);
                        emitted += 1;
                        if current == last {
                            break;
                        }
                        if emitted > count {
                            return Err(format!("ToRoad {} has an invalid loop range", road.name));
                        }
                        current = next;
                    }
                }
                CourseDirective::Branch(ref children) => {
                    if children.is_empty() {
                        return Err("<course><branch> has no representable alternative".into());
                    }
                    let mut max = start;
                    let initial = *sequence;
                    for (j, alternative) in children.iter().enumerate() {
                        let offset = self.order.len();
                        let mut next = initial;
                        self.parse(alternative, initial, &mut next, false)?;
                        let ids = self.order.split_off(offset);
                        if ids.is_empty() {
                            return Err("<course><branch> alternative has no route sections".into());
                        }
                        max = max.max(next);
                        let first = ids[0];
                        let entry =
                            self.sections[first].incoming.first().cloned().ok_or(
                                "branch alternative first section is missing an entry gate",
                            )?;
                        self.sections[first].incoming.clear();
                        self.connect(&b, first, entry.gate);
                        let last = *ids.last().unwrap();
                        let incoming = self.sections[last].incoming.clone();
                        for edge in &incoming {
                            let source = edge.section.ok_or(
                                "branch terminal incoming edge is missing its source outgoing[0]",
                            )?;
                            let outgoing = self.sections[source].outgoing.first_mut().ok_or(
                                "branch terminal incoming edge is missing its source outgoing[0]",
                            )?;
                            outgoing.section = Some(d)
                        }
                        let edge = incoming
                            .first()
                            .cloned()
                            .filter(|e| e.section.is_some())
                            .ok_or("branch terminal is missing a copyable incoming edge")?;
                        self.sections[d].incoming.push(edge);
                        self.order.extend(ids);
                        if j == 0 {
                            self.sections[d].frames = self.sections[last].frames.clone();
                            self.sections[d].length = length(&self.sections[d].frames)
                        }
                    }
                    self.sections[d].sequence = max - 1;
                    self.order.push(d);
                    b = vec![d];
                    *sequence = max;
                    d = self.section(max);
                }
            }
        }
        if close {
            let first = *self.order.first().ok_or("route graph cannot be closed")?;
            let last = *b.first().ok_or("route graph cannot be closed")?;
            let gate = self.sections[first]
                .incoming
                .first()
                .ok_or("route graph cannot be closed")?
                .gate;
            self.sections[first].incoming[0].section = Some(last);
            self.sections[last].outgoing.push(Edge {
                gate,
                section: Some(first),
            })
        }
        Ok(b)
    }
    fn reverse(&mut self) -> Result<()> {
        let first = *self.order.first().ok_or("route graph is empty")?;
        let last = *self.order.last().ok_or("route graph is empty")?;
        let last_index = self.sections[last].sequence;
        let last_exit = self.sections[last].outgoing.first().map(|e| e.gate);
        let first_entry = self.sections[first].incoming.first().map(|e| e.gate);
        let toggle = last_exit.is_some_and(|i| self.gates[i].is_final);
        for (i, gate) in self.gates.iter_mut().enumerate() {
            for triangle in &mut gate.triangles {
                triangle.swap(1, 2);
            }
            gate.normal = gate.normal.reversed();
            if toggle && (Some(i) == last_exit || Some(i) == first_entry) {
                gate.is_final = Some(i) == first_entry;
            }
        }
        for &id in &self.order {
            let s = &mut self.sections[id];
            if s.sequence != 0 {
                s.sequence = last_index - s.sequence + 1
            }
            std::mem::swap(&mut s.incoming, &mut s.outgoing);
            s.frames.reverse();
            for frame in &mut s.frames {
                frame.forward = frame.forward.reversed();
            }
            s.length = length(&s.frames)
        }
        self.order[1..].reverse();
        Ok(())
    }
    fn result(mut self, reverse_podium: bool) -> Result<RouteSummary<'a>> {
        let first = *self.order.first().ok_or("route graph is empty")?;
        let frame = self.sections[first]
            .frames
            .first()
            .cloned()
            .ok_or("route graph is empty")?;
        let ids: BTreeMap<usize, usize> = self
            .order
            .iter()
            .enumerate()
            .map(|(i, s)| (*s, i))
            .collect();
        let edge = |e: &Edge| -> Result<RouteEdge<'a>> {
            let s = e
                .section
                .ok_or("route graph contains an unresolved edge target")?;
            let section = *ids
                .get(&s)
                .ok_or("route edge references an unknown section")?;
            Ok(RouteEdge {
                gate: self.gates[e.gate],
                gate_id: e.gate,
                section,
            })
        };
        let mut sections = Vec::with_capacity(self.order.len());
        for &id in &self.order {
            let s = &mut self.sections[id];
            sections.push(RouteSection {
                sequence_index: s.sequence,
                frames: std::mem::take(&mut s.frames),
                length: TrackNumber::new(s.length),
                surface: std::mem::take(&mut s.surface),
                outgoing: s.outgoing.iter().map(&edge).collect::<Result<Vec<_>>>()?,
                incoming: s.incoming.iter().map(&edge).collect::<Result<Vec<_>>>()?,
            });
        }
        let p = frame.forward.client();
        let right = super::normalize(super::cross(p, [0., 0., 1.]));
        let up = super::normalize(super::cross(right, p));
        // Canonical start pose; route consumers apply their own offsets.
        let position = add(frame.position.client(), scale(p, -0.5));
        Ok(RouteSummary {
            reverse_podium,
            sections,
            recorded_course_triangles: self.recorded,
            first_section: 0,
            last_section: self.order.len() - 1,
            start: CourseFrame {
                position: TrackPoint::from_client(position),
                forward: TrackPoint::from_client(p),
                up: TrackPoint::from_client(up),
            },
        })
    }
}

pub(super) fn route(
    objects: Source<'_>,
    reverse: bool,
    recorded: bool,
) -> Result<RouteSummary<'_>> {
    route_from_sources(objects.array(), reverse, recorded)
}

pub(super) fn route_from_sources<'a>(
    objects: impl Iterator<Item = Source<'a>> + Clone,
    reverse: bool,
    recorded: bool,
) -> Result<RouteSummary<'a>> {
    let course = objects
        .clone()
        .find(|object| {
            object.field("kind").string() == Some("TrackObject")
                && object.field("name").string() == Some("track")
        })
        .and_then(projected_course)
        .ok_or("TrackObject \"track\" is missing its <course> definition")?;
    let (directives, reverse_podium) = course_settings(course);
    let mut roads = BTreeMap::<_, Vec<_>>::new();
    for object in objects.filter(|object| object.field("kind").string() == Some("ToRoad")) {
        let road = Road::from_source(object, recorded);
        roads.entry(road.name).or_default().push(road);
    }
    compile(&directives, &roads, reverse, reverse_podium)
}

fn podium_reversed(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes")
    })
}

fn course_settings(course: Source<'_>) -> (Vec<CourseDirective<'_>>, bool) {
    (
        read_directives(course),
        podium_reversed(course.attribute("reversePodium")),
    )
}

fn projected_course(object: Source<'_>) -> Option<Source<'_>> {
    object
        .field("property")
        .field("children")
        .array()
        .find(|child| child.field("name").string() == Some("course"))
}

enum CourseObject<'a> {
    Parsed(&'a TrackPlacement),
    Edited(Source<'a>),
}

pub(super) fn native_route<'a>(
    graph: &'a AssetGraph,
    course: &TrackContainer,
    reverse: bool,
    recorded: bool,
) -> Result<RouteSummary<'a>> {
    let mut roads = BTreeMap::<_, Vec<_>>::new();
    let mut track = None;
    for &occurrence in &course.objects {
        if let Some(object) = graph.track_placement(occurrence.id) {
            if track.is_none() && object.kind == TrackObjectKind::Basic && object.name == "track" {
                track = Some(CourseObject::Parsed(object));
            }
            if let Some(cyclic) = object.road_cycle() {
                let road = match graph.road_records(occurrence.id) {
                    Some(records) => Road::from_records(&object.name, cyclic, records, recorded),
                    // A compatibility graph may remove the road override.
                    None => {
                        Road::from_source(Source::object_occurrence(graph, occurrence), recorded)
                    }
                };
                roads.entry(road.name).or_default().push(road);
            }
        } else {
            let object = Source::object_occurrence(graph, occurrence);
            if track.is_none()
                && object.field("kind").string() == Some("TrackObject")
                && object.field("name").string() == Some("track")
            {
                track = Some(CourseObject::Edited(object));
            }
            if object.field("kind").string() == Some("ToRoad") {
                let road = Road::from_source(object, recorded);
                roads.entry(road.name).or_default().push(road);
            }
        }
    }
    let (directives, reverse_podium) = match track {
        Some(CourseObject::Parsed(track)) => {
            track
                .property
                .and_then(|property| match graph.typed_field(property.id) {
                    Some(AssetField::Xml(xml)) => xml
                        .source
                        .children
                        .iter()
                        .find(|node| node.name == "course")
                        .map(|node| {
                            let value = node.attributes.iter().find(|a| a.name == "reversePodium");
                            (
                                read_xml_directives(node),
                                podium_reversed(value.map(|a| a.value.as_str())),
                            )
                        }),
                    Some(field) => Source::graph(graph, field.compatibility_value())
                        .field("children")
                        .array()
                        .find(|child| child.field("name").string() == Some("course"))
                        .map(course_settings),
                    None => None,
                })
        }
        Some(CourseObject::Edited(track)) => projected_course(track).map(course_settings),
        None => None,
    }
    .ok_or("TrackObject \"track\" is missing its <course> definition")?;
    compile(&directives, &roads, reverse, reverse_podium)
}

fn compile<'a>(
    directives: &[CourseDirective<'a>],
    roads: &BTreeMap<&'a str, Vec<Road<'a>>>,
    reverse: bool,
    reverse_podium: bool,
) -> Result<RouteSummary<'a>> {
    let mut owner = Course {
        roads,
        sections: vec![],
        order: vec![],
        gates: vec![],
        recorded: vec![],
    };
    owner.parse(directives, 0, &mut 0, true)?;
    if reverse {
        owner.reverse()?
    }
    owner.result(reverse_podium)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_points_keep_signed_zero_and_nonfinite_words_when_reversed() {
        let point = TrackPoint::from_client([-0.0, f64::INFINITY, 0.0]);
        let original = json!(point);
        assert_eq!(
            original["x"].as_f64().unwrap().to_bits(),
            (-0.0_f64).to_bits()
        );
        assert_eq!(original["y"].as_f64().unwrap().to_bits(), 0.0_f64.to_bits());
        assert_eq!(
            original["z"],
            json!({"$float32": f32::NEG_INFINITY.to_bits()})
        );

        let reversed = json!(point.reversed());
        assert_eq!(reversed["x"].as_f64().unwrap().to_bits(), 0.0_f64.to_bits());
        assert_eq!(
            reversed["y"].as_f64().unwrap().to_bits(),
            (-0.0_f64).to_bits()
        );
        assert_eq!(reversed["z"], json!({"$float32": f32::INFINITY.to_bits()}));
    }
}
