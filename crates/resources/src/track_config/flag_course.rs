//! Flag course layout is authored resource configuration, shared by the initial
//! grid and its one golden restart. It never derives possession, score or results.
use crate::{
    object_parser::{
        placement::{PlacementTransform, TrackObjectKind, TrackPlacement},
        track::TrackContainer,
    },
    resource_number, AssetGraph, ResourceFloat, Result,
};
use serde::Serialize;
use serde_json::Value;

fn vector(v: &Value) -> Result<[f64; 3]> {
    let rows = v.as_array().ok_or("Flag course vector")?;
    if rows.len() != 3 {
        return Err("Flag course vector width".into());
    }
    let mut out = [0.; 3];
    for (i, v) in rows.iter().enumerate() {
        out[i] = resource_number(v).ok_or("Flag course coordinate")?;
        if !out[i].is_finite() {
            return Err("Flag course non-finite coordinate".into());
        }
    }
    Ok(out)
}

fn authored_vector(words: [ResourceFloat; 3]) -> Result<[f64; 3]> {
    let vector = words.map(|word| f64::from(f32::from_bits(word.0)));
    if vector.iter().any(|axis| !axis.is_finite()) {
        return Err("Flag course non-finite coordinate".into());
    }
    Ok(vector)
}

fn authored_basis([a, b, c]: [[ResourceFloat; 3]; 3]) -> Result<[[f64; 3]; 3]> {
    Ok([
        authored_vector(a)?,
        authored_vector(b)?,
        authored_vector(c)?,
    ])
}

#[derive(Serialize)]
struct WorldPoint {
    x: f64,
    y: f64,
    z: f64,
}
fn point([x, y, z]: [f64; 3]) -> WorldPoint {
    WorldPoint { x, y: z, z: -y }
}

fn normalized(v: [f64; 3], sign: f64) -> Result<[f64; 3]> {
    let f = |v: f64| v as f32 as f64;
    let length = f(f(f(f(v[0] * v[0]) + f(v[1] * v[1])) + f(v[2] * v[2])).sqrt());
    if !length.is_finite() || length == 0. {
        return Err("Flag course degenerate grid basis".into());
    }
    Ok(v.map(|v| f(f(v / length) * sign)))
}
struct FlagMarker<'a> {
    name: &'a str,
    position: Result<[f64; 3]>,
    basis: Result<[[f64; 3]; 3]>,
}

impl<'a> FlagMarker<'a> {
    fn read(name: &'a str, position: &Value, basis: &Value) -> Self {
        Self {
            name,
            position: vector(position),
            basis: Self::read_basis(basis),
        }
    }

    fn from_placement(placement: &'a TrackPlacement) -> Option<Self> {
        if placement.kind != TrackObjectKind::Dummy {
            return None;
        }
        let PlacementTransform {
            position, basis, ..
        } = placement.transform().expect("parsed dummy transform");
        Some(Self {
            name: &placement.name,
            position: authored_vector(position),
            basis: authored_basis(basis),
        })
    }

    fn read_basis(basis: &Value) -> Result<[[f64; 3]; 3]> {
        let basis = basis.as_array().ok_or("Flag course basis")?;
        if basis.len() != 3 {
            return Err("Flag course basis width".into());
        }
        Ok([vector(&basis[0])?, vector(&basis[1])?, vector(&basis[2])?])
    }
}

#[derive(Serialize)]
struct FlagStart {
    slot: usize,
    position: WorldPoint,
    right: WorldPoint,
    forward: WorldPoint,
    up: WorldPoint,
}

#[derive(Serialize)]
pub(crate) struct FlagCourse {
    starts: Vec<FlagStart>,
    flag: [f64; 3],
    portals: [[f64; 3]; 2],
    golden: Vec<[f64; 3]>,
}

fn layout(markers: &[FlagMarker<'_>], team: bool) -> Result<FlagCourse> {
    let dummy = |name: &str| -> Result<&FlagMarker<'_>> {
        let mut matches = markers.iter().filter(|marker| marker.name == name);
        let row = matches
            .next()
            .ok_or_else(|| format!("flag course requires a unique marker: {name}"))?;
        if matches.next().is_some() {
            return Err(format!("flag course requires a unique marker: {name}"));
        }
        Ok(row)
    };
    let mut starts = Vec::with_capacity(8);
    for slot in 0..8 {
        let name = if team {
            format!("sp{}{}", 1 + slot / 4, slot % 4)
        } else {
            format!("sp0{slot}")
        };
        let row = dummy(&name)?;
        let b = row.basis.clone()?;
        let axis = |col, sign| normalized([b[0][col], b[1][col], b[2][col]], sign).map(point);
        starts.push(FlagStart {
            slot,
            position: point(row.position.clone()?),
            right: axis(0, 1.)?,
            forward: axis(1, -1.)?,
            up: axis(2, 1.)?,
        });
    }
    let golden = markers
        .iter()
        .filter(|marker| marker.name == "flag00")
        .map(|marker| marker.position.clone())
        .collect::<Result<Vec<_>>>()?;
    Ok(FlagCourse {
        starts,
        flag: dummy("flag0")?.position.clone()?,
        portals: [
            dummy("portal1")?.position.clone()?,
            dummy("portal2")?.position.clone()?,
        ],
        golden,
    })
}

pub(super) fn read(input: &Value) -> Result<FlagCourse> {
    let objects = input["objects"].as_array().ok_or("Flag course objects")?;
    let team = input["team"].as_bool().ok_or("Flag course team")?;
    let markers = objects
        .iter()
        .filter(|object| object["kind"] == "ToDummy")
        .filter_map(|object| {
            Some(FlagMarker::read(
                object["name"].as_str()?,
                &object["transform"]["position"],
                &object["transform"]["basis"],
            ))
        })
        .collect::<Vec<_>>();
    layout(&markers, team)
}

fn projected_marker<'a>(
    graph: &'a AssetGraph,
    object: &'a Value,
) -> Result<Option<FlagMarker<'a>>> {
    if object["kind"] != "ToDummy" {
        return Ok(None);
    }
    let Some(name) = object["name"].as_str() else {
        return Ok(None);
    };
    let transform = graph.resolve(&object["transform"])?;
    Ok(Some(FlagMarker::read(
        name,
        graph.resolve(&transform["position"])?,
        graph.resolve(&transform["basis"])?,
    )))
}

pub(crate) fn read_parsed(
    graph: &AssetGraph,
    course: &TrackContainer,
    team: bool,
) -> Result<FlagCourse> {
    let mut markers = Vec::new();
    for occurrence in &course.objects {
        let marker = if let Some(placement) = graph.track_placement(occurrence.id) {
            FlagMarker::from_placement(placement)
        } else {
            let object = graph
                .object(occurrence.id)
                .ok_or("Asset graph object reference is dangling")?;
            projected_marker(graph, object)?
        };
        markers.extend(marker);
    }
    layout(&markers, team)
}

pub(crate) fn read_graph(graph: &AssetGraph, root: &Value, team: bool) -> Result<FlagCourse> {
    let objects = graph
        .resolve(&root["trackObjects"])?
        .as_array()
        .ok_or("Flag course objects")?;
    let mut markers = Vec::new();
    for object in objects {
        markers.extend(projected_marker(graph, graph.resolve(object)?)?);
    }
    layout(&markers, team)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::track_config::run;
    use serde_json::json;
    fn objects(team: bool) -> Vec<Value> {
        (0..8).map(|slot|if team{format!("sp{}{}",1+slot/4,slot%4)}else{format!("sp0{slot}")}).chain(["flag0","portal1","portal2"].map(str::to_owned)).map(|name|json!({"kind":"ToDummy","name":name,"transform":{"position":[2.,3.,4.],"basis":[[2.,0.,0.],[0.,3.,0.],[0.,0.,4.]]}})).collect()
    }

    fn parsed_flag_course() -> AssetGraph {
        fn named(bytes: &mut Vec<u8>, stamp: u32, id: u16, name: &str) {
            bytes.extend(0x47aa_u16.to_le_bytes());
            bytes.extend(stamp.to_le_bytes());
            bytes.extend(id.to_le_bytes());
            bytes.extend((name.encode_utf16().count() as u32).to_le_bytes());
            for unit in name.encode_utf16() {
                bytes.extend(unit.to_le_bytes());
            }
        }

        let mut bytes = Vec::new();
        named(&mut bytes, 0x28f90598, 1, "flag course");
        named(&mut bytes, 0x0e07033c, 2, "scene");
        bytes.extend(0_u32.to_le_bytes()); // Children.
        bytes.extend([0; 15 * 4 + 6 * 4 + 1 + 4 + 6 * 4 + 4 + 1 + 11 + 1]);
        let names = (0..8)
            .map(|slot| format!("sp0{slot}"))
            .chain((0..8).map(|slot| format!("sp{}{}", 1 + slot / 4, slot % 4)))
            .chain(["flag0", "portal1", "portal2", "flag00", "flag00"].map(str::to_owned))
            .collect::<Vec<_>>();
        bytes.extend((names.len() as u32 + 1).to_le_bytes());
        for (index, name) in names.iter().enumerate() {
            named(&mut bytes, 0x0aa802cf, 10 + index as u16, name);
            bytes.push(0); // No XML property.
            let forward = if name == "flag00" { f32::NAN } else { 3. };
            let position_x = if index == 0 { -0. } else { index as f32 };
            for word in [
                2., 0., 0., 0., forward, 0., 0., 0., 4., position_x, 3., 4., 1., 1., 1.,
            ] {
                bytes.extend(word.to_le_bytes());
            }
        }
        bytes.extend(0x47bb_u16.to_le_bytes()); // Repeated golden-marker occurrence.
        bytes.extend(29_u16.to_le_bytes());
        crate::object_parser::parse_track(&bytes).unwrap()
    }

    #[test]
    fn binary_flag_layout_keeps_grid_words_golden_order_and_projected_errors() {
        use crate::track_summary::run as summarize;
        let graph = parsed_flag_course();
        let layouts = [false, true].map(|team| {
            let native = summarize(&graph, "flagCourse", None, team, false).unwrap();
            let explicit = summarize(&graph, "flagCourse", Some(1), team, false).unwrap();
            assert_eq!(
                serde_json::to_vec(&native).unwrap(),
                serde_json::to_vec(&explicit).unwrap()
            );
            native
        });
        assert!(!graph.objects.track_container_projection_cached(1));
        assert_eq!(
            layouts[0]["starts"][0]["position"]["x"]
                .as_f64()
                .unwrap()
                .to_bits(),
            (-0.0_f64).to_bits()
        );
        assert_eq!(layouts[1]["starts"][4]["position"]["x"], json!(12.));
        assert_eq!(
            layouts[0]["golden"],
            json!([[19., 3., 4.], [20., 3., 4.], [19., 3., 4.]])
        );

        let mut legacy = graph.clone();
        legacy.object_mut(1).unwrap();
        for (team, expected) in [false, true].into_iter().zip(&layouts) {
            let projected = summarize(&legacy, "flagCourse", None, team, false).unwrap();
            assert_eq!(
                serde_json::to_vec(&projected).unwrap(),
                serde_json::to_vec(expected).unwrap()
            );
        }

        let mut mixed = graph.clone();
        mixed.object_mut(10).unwrap()["transform"]["basis"] = json!([]);
        mixed.object_mut(10).unwrap()["transform"]["position"] = json!("malformed");
        assert_eq!(
            summarize(&mixed, "flagCourse", None, false, false).unwrap_err(),
            "Flag course basis width"
        );
        mixed.object_mut(30).unwrap()["name"] = json!("flag0");
        assert_eq!(
            summarize(&mixed, "flagCourse", None, true, false).unwrap_err(),
            "flag course requires a unique marker: flag0"
        );
        mixed.object_mut(30).unwrap()["transform"]["basis"] = json!({"$fieldValue":299});
        assert_eq!(
            summarize(&mixed, "flagCourse", None, true, false).unwrap_err(),
            "Asset graph field reference is dangling"
        );
    }

    #[test]
    fn authored_team_grid_converts_once_and_rejects_duplicate_markers() {
        let mut rows = objects(true);
        let v = run("flagCourse", &json!({"objects":rows,"team":true})).unwrap();
        assert_eq!(v["starts"][4]["slot"], 4);
        assert_eq!(v["starts"][0]["position"], json!({"x":2.,"y":4.,"z":-3.}));
        assert_eq!(v["starts"][0]["forward"], json!({"x":-0.,"y":-0.,"z":1.}));
        rows.push(rows[0].clone());
        assert!(run("flagCourse", &json!({"objects":rows,"team":true})).is_err());
    }
    #[test]
    fn degenerate_grid_basis_is_rejected_instead_of_fabricated() {
        let mut rows = objects(false);
        rows[0]["transform"]["basis"] = json!([[0., 0., 0.], [0., 0., 0.], [0., 0., 0.]]);
        assert!(run("flagCourse", &json!({"objects":rows,"team":false}))
            .unwrap_err()
            .contains("degenerate"));
    }
}
