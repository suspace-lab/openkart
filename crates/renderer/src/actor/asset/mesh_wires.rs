//! Compile authored skin and outline columns into the resident actor buffers.
use super::{arr, num, numbers, resource_vec3, AssetGraph, Mesh, R};
use openkart_resources::{AssetField, ResourceFloat, SkinMesh};
use serde_json::Value;

pub(super) fn authored_mesh(graph: &AssetGraph, object: u16) -> Option<&AssetField> {
    let id = graph.model_node_view(object)?.geometry_field()?;
    graph.typed_field(id)
}

fn word(value: ResourceFloat) -> f64 {
    f32::from_bits(value.0) as f64
}

#[track_caller]
pub(super) fn finite_word(value: ResourceFloat) -> R<f64> {
    let number = word(value);
    if !number.is_finite() {
        return Err(super::number_error(
            "encoded value",
            std::panic::Location::caller(),
        ));
    }
    Ok(number)
}

#[track_caller]
fn matrix(wire: &mut Vec<f64>, matrix: &[ResourceFloat; 12]) -> R<()> {
    let at = std::panic::Location::caller();
    for value in matrix {
        wire.push(
            finite_word(*value)
                .map_err(|error| format!("{error}; vector at {}:{}", at.file(), at.line()))?,
        );
    }
    Ok(())
}

pub(super) fn pack_skin_source(
    wire: &mut Vec<f64>,
    geometry: usize,
    skin: &SkinMesh,
    pet: bool,
) -> R<()> {
    if pet {
        skin.bones.get(5).ok_or("Pet bone index out of range")?;
        for vertex in &skin.vertices {
            let has_second = vertex.bone1 != u16::MAX;
            for (index, active) in [
                (
                    vertex.bone0,
                    !has_second || finite_word(vertex.weight0)? != 0.,
                ),
                (
                    vertex.bone1,
                    has_second && finite_word(vertex.weight1)? != 0.,
                ),
            ] {
                if active {
                    let bone = skin
                        .bones
                        .get(usize::from(index))
                        .ok_or("Pet bone index out of range")?;
                    if bone.reserved == 0 {
                        return Err("Pet reserved skin matrix unsupported by original owner".into());
                    }
                }
            }
        }
    }

    wire.extend([geometry as f64, skin.bones.len() as f64]);
    for bone in &skin.bones {
        wire.extend([f64::from(bone.parent_index), f64::from(bone.enabled)]);
        matrix(wire, &bone.inverse_bind)?;
        matrix(wire, &bone.local_bind)?;
    }
    wire.push(skin.vertices.len() as f64);
    for vertex in &skin.vertices {
        wire.extend(vertex.position.map(word));
        wire.extend(vertex.normal.map(word));
        wire.extend([
            f64::from(vertex.bone0),
            f64::from(vertex.bone1),
            finite_word(vertex.weight0)?,
            finite_word(vertex.weight1)?,
        ]);
    }
    wire.push(skin.wedges.len() as f64);
    wire.extend(
        skin.wedges
            .iter()
            .map(|wedge| f64::from(wedge.skin_vertex_index)),
    );
    Ok(())
}

pub(super) fn pack_projected_skin(
    wire: &mut Vec<f64>,
    geometry: usize,
    data: &Value,
    pet: bool,
) -> R<()> {
    let bones = arr(&data["bones"])?;
    if pet {
        let used = |index: usize| -> R<()> {
            bones.get(index).ok_or("Pet bone index out of range")?;
            Ok(())
        };
        used(5)?;
        for vertex in arr(&data["vertices"])? {
            for (key, enabled) in [
                (
                    "bone0",
                    num(&vertex["bone1"])? == 65535. || num(&vertex["weight0"])? != 0.,
                ),
                (
                    "bone1",
                    num(&vertex["bone1"])? != 65535. && num(&vertex["weight1"])? != 0.,
                ),
            ] {
                if enabled {
                    let index = num(&vertex[key])? as usize;
                    used(index)?;
                    if num(&bones[index]["reserved"])? == 0. {
                        return Err("Pet reserved skin matrix unsupported by original owner".into());
                    }
                }
            }
        }
    }

    wire.extend([geometry as f64, bones.len() as f64]);
    for bone in bones {
        wire.extend([num(&bone["parentIndex"])?, num(&bone["enabled"])?]);
        wire.extend(numbers(&bone["inverseBind"])?);
        wire.extend(numbers(&bone["localBind"])?)
    }
    let vertices = arr(&data["vertices"])?;
    wire.push(vertices.len() as f64);
    for vertex in vertices {
        wire.extend(resource_vec3(&vertex["position"])?);
        wire.extend(resource_vec3(&vertex["normal"])?);
        wire.extend([
            num(&vertex["bone0"])?,
            num(&vertex["bone1"])?,
            num(&vertex["weight0"])?,
            num(&vertex["weight1"])?,
        ])
    }
    let wedges = arr(&data["wedges"])?;
    wire.push(wedges.len() as f64);
    for wedge in wedges {
        wire.push(num(&wedge["skinVertexIndex"])?)
    }
    Ok(())
}

fn outline_header(wire: &mut Vec<f64>, mesh: &Mesh, positions: usize) {
    wire.extend([
        mesh.geometry as f64,
        mesh.edge_geometry.map(|v| v as f64).unwrap_or(-1.),
        mesh.body as f64,
        positions as f64,
    ]);
}

fn outline_face(
    wire: &mut Vec<f64>,
    positions: [u16; 3],
    adjacent: [u16; 3],
    winding: u8,
    edge: u8,
) {
    wire.extend(positions.map(f64::from));
    wire.extend(adjacent.map(f64::from));
    wire.push(f64::from(winding != 0));
    wire.push(f64::from(edge));
}

pub(super) fn pack_outline_source(
    wire: &mut Vec<f64>,
    mesh: &Mesh,
    field: Option<&AssetField>,
) -> bool {
    match (mesh.skin, field) {
        (true, Some(AssetField::Skin(skin))) => {
            outline_header(wire, mesh, skin.vertices.len());
            for vertex in &skin.vertices {
                wire.extend(vertex.position.map(word));
            }
            wire.push(skin.triangles.len() as f64);
            for triangle in &skin.triangles {
                outline_face(
                    wire,
                    triangle.position_indices,
                    triangle.adjacent_triangle_indices,
                    triangle.winding,
                    triangle.unknown13,
                );
            }
        }
        (false, Some(AssetField::Rigid(rigid))) => {
            outline_header(wire, mesh, rigid.positions.len());
            for position in &rigid.positions {
                wire.extend(position.map(word));
            }
            wire.push(rigid.faces.len() as f64);
            for face in &rigid.faces {
                outline_face(
                    wire,
                    face.position_indices,
                    face.adjacent_face_indices,
                    face.winding,
                    face.outline_open_edge,
                );
            }
        }
        _ => return false,
    }
    true
}

pub(super) fn pack_projected_outline(wire: &mut Vec<f64>, mesh: &Mesh, data: &Value) -> R<()> {
    let skin = mesh.skin;
    let positions = if skin {
        arr(&data["vertices"])?
    } else {
        arr(&data["positions"])?
    };
    let faces = if skin {
        arr(&data["triangles"])?
    } else {
        arr(&data["faces"])?
    };
    outline_header(wire, mesh, positions.len());
    for p in positions {
        wire.extend(resource_vec3(if skin { &p["position"] } else { p })?)
    }
    wire.push(faces.len() as f64);
    for face in faces {
        wire.extend(numbers(&face["positionIndices"])?);
        wire.extend(numbers(
            &face[if skin {
                "adjacentTriangleIndices"
            } else {
                "adjacentFaceIndices"
            }],
        )?);
        wire.push(if num(&face["winding"])? != 0. { 1. } else { 0. });
        wire.push(num(
            &face[if skin { "unknown13" } else { "outlineOpenEdge" }]
        )?)
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mesh_fixture(skin: bool, reserved: u8) -> AssetGraph {
        let mut bytes = Vec::new();
        let stamp = if skin { 0x23330523_u32 } else { 0x192a0446 };
        bytes.extend(0x47aa_u16.to_le_bytes());
        bytes.extend(stamp.to_le_bytes());
        bytes.extend(1_u16.to_le_bytes());
        bytes.extend([0; 8 + 15 * 4 + 6 * 4 + 1 + 4 + 6 * 4 + 4 + 1 + 11 + 1 + 4]);
        bytes.extend(0x27aa_u16.to_le_bytes());
        bytes.extend(40_u16.to_le_bytes());
        bytes.extend(1_u32.to_le_bytes());
        for word in [0x80000000_u32, 0x7fc01234, 0xff800000] {
            bytes.extend(word.to_le_bytes());
        }
        if skin {
            bytes.extend([0; 12]); // Normal.
            bytes.extend(5_u16.to_le_bytes());
            bytes.extend(u16::MAX.to_le_bytes());
            bytes.extend(1_f32.to_le_bytes());
            bytes.extend((-0_f32).to_le_bytes());
        } else {
            bytes.extend(1_u32.to_le_bytes()); // Normal count.
            bytes.extend([0; 12]);
        }
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend([0; 12]); // Wedge or texture coordinate.
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend([0; 6]);
        bytes.extend([255; 6]); // Unlinked adjacent faces.
        bytes.extend([0, 0, 0, 0, 0, 0, 7, 9]);
        if skin {
            bytes.extend(6_u32.to_le_bytes());
            for index in 0..6 {
                bytes.extend((-0_f32).to_le_bytes());
                bytes.extend([0; 23 * 4]);
                bytes.extend(u16::MAX.to_le_bytes());
                bytes.push(1);
                bytes.push(if index == 5 { reserved } else { 1 });
            }
            bytes.push(0); // Optional secondary node.
        }
        openkart_resources::parse_model(&bytes, "model").unwrap()
    }

    fn bits(values: &[f64]) -> Vec<u64> {
        values.iter().map(|value| value.to_bits()).collect()
    }

    #[test]
    fn authored_skin_and_outline_wires_match_edited_geometry_bit_for_bit() {
        for skin in [false, true] {
            let native = mesh_fixture(skin, 1);
            let compatibility = mesh_fixture(skin, 1);
            let data = compatibility.field(40).unwrap();
            let mesh = Mesh {
                object: 1,
                body: 3,
                edge: 4,
                geometry: 5,
                material: 6,
                edge_geometry: Some(7),
                edge_material: Some(8),
                skin,
                appearance: Value::Null,
            };
            let field = authored_mesh(&native, mesh.object).unwrap();
            let mut actual = Vec::new();
            let mut expected = Vec::new();
            assert!(pack_outline_source(&mut actual, &mesh, Some(field)));
            pack_projected_outline(&mut expected, &mesh, data).unwrap();
            assert_eq!(bits(&actual), bits(&expected));
            assert_eq!(actual[4].to_bits(), (-0_f64).to_bits());
            assert!(actual[5].is_nan());
            assert_eq!(actual[6], f64::NEG_INFINITY);

            if let AssetField::Skin(field) = field {
                for pet in [false, true] {
                    actual.clear();
                    expected.clear();
                    pack_skin_source(&mut actual, mesh.geometry, field, pet).unwrap();
                    pack_projected_skin(&mut expected, mesh.geometry, data, pet).unwrap();
                    assert_eq!(bits(&actual), bits(&expected));
                }
            }
        }

        let broken = mesh_fixture(true, 0);
        let Some(AssetField::Skin(skin)) = authored_mesh(&broken, 1) else {
            unreachable!()
        };
        let expected = pack_projected_skin(&mut Vec::new(), 5, broken.field(40).unwrap(), true);
        assert_eq!(pack_skin_source(&mut Vec::new(), 5, skin, true), expected);
        assert_eq!(
            expected.unwrap_err(),
            "Pet reserved skin matrix unsupported by original owner"
        );
    }
}
