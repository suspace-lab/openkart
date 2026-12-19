use crate::{
    object_parser::{key_tracks::KeyTrack, track_auxiliary::MorphData},
    BinaryXml, Reader, ResourceFloat, Result,
};
use serde::Serialize;
use serde_json::Value;
use std::sync::{Arc, OnceLock};

pub type Position = [ResourceFloat; 3];

pub(crate) fn nonfinite(word: &ResourceFloat) -> bool {
    !f32::from_bits(word.0).is_finite()
}

pub(crate) fn vector_projection_height<const N: usize>(rows: &[[ResourceFloat; N]]) -> usize {
    if rows.is_empty() {
        1
    } else {
        3 + usize::from(rows.iter().flatten().any(nonfinite))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshUv {
    pub raw_word: u16,
    pub normal_index: u16,
    pub u: ResourceFloat,
    pub v: ResourceFloat,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshFace {
    pub texcoord_indices: [u16; 3],
    pub adjacent_face_indices: [u16; 3],
    pub position_indices: [u16; 3],
    pub winding: u8,
    pub outline_open_edge: u8,
}
#[derive(Serialize)]
pub struct RigidMesh {
    pub positions: Vec<Position>,
    pub normals: Vec<Position>,
    pub texcoords: Vec<MeshUv>,
    pub faces: Vec<MeshFace>,
    #[serde(skip)]
    json: OnceLock<Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinVertex {
    pub position: Position,
    pub normal: Position,
    pub bone0: u16,
    pub bone1: u16,
    pub weight0: ResourceFloat,
    pub weight1: ResourceFloat,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinWedge {
    pub skin_vertex_index: u32,
    pub u: ResourceFloat,
    pub v: ResourceFloat,
}
#[derive(Serialize)]
struct Bytes6 {
    #[serde(rename = "$bytes")]
    raw: [u8; 6],
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinTriangle {
    pub wedge_indices: [u16; 3],
    unknown06: Bytes6,
    pub adjacent_triangle_indices: [u16; 3],
    pub position_indices: [u16; 3],
    pub winding: u8,
    pub unknown13: u8,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinBone {
    pub inverse_bind: [ResourceFloat; 12],
    pub local_bind: [ResourceFloat; 12],
    pub parent_index: u16,
    pub enabled: u8,
    pub reserved: u8,
}
#[derive(Serialize)]
pub struct SkinMesh {
    pub vertices: Vec<SkinVertex>,
    pub wedges: Vec<SkinWedge>,
    pub triangles: Vec<SkinTriangle>,
    pub bones: Vec<SkinBone>,
    #[serde(skip)]
    json: OnceLock<Value>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum OccurrenceEncoding {
    New,
    Reference,
}

impl OccurrenceEncoding {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Reference => "reference",
        }
    }
}

#[derive(Clone, Copy, Serialize)]
pub(crate) struct ObjectOccurrence {
    #[serde(rename = "$object")]
    object: u16,
    pub(crate) encoding: OccurrenceEncoding,
    pub(crate) id: u16,
}

impl ObjectOccurrence {
    pub(crate) fn new(encoding: OccurrenceEncoding, id: u16) -> Self {
        Self {
            encoding,
            id,
            object: id,
        }
    }

    pub(crate) fn value(self) -> ObjectValue {
        ObjectValue { id: self.id }
    }
}

#[derive(Clone, Copy, Serialize)]
pub(crate) struct ObjectValue {
    #[serde(rename = "$objectValue")]
    pub(crate) id: u16,
}

pub(crate) struct ObjectValues<'a>(pub(crate) &'a [ObjectOccurrence]);

impl Serialize for ObjectValues<'_> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut values = serializer.serialize_seq(Some(self.0.len()))?;
        for occurrence in self.0 {
            values.serialize_element(&occurrence.value())?;
        }
        values.end()
    }
}

#[derive(Clone, Copy, Serialize)]
pub(crate) struct FieldOccurrence {
    #[serde(rename = "$field")]
    field: u16,
    encoding: OccurrenceEncoding,
    id: u16,
}

impl FieldOccurrence {
    pub(crate) fn new(encoding: OccurrenceEncoding, id: u16) -> Self {
        Self {
            field: id,
            encoding,
            id,
        }
    }

    pub(crate) fn value(self) -> FieldValue {
        FieldValue { id: self.id }
    }

    pub(crate) fn encoding(self) -> OccurrenceEncoding {
        self.encoding
    }

    pub(crate) fn id(self) -> u16 {
        self.id
    }
}

#[derive(Clone, Copy, Serialize)]
pub(crate) struct FieldValue {
    #[serde(rename = "$fieldValue")]
    pub(crate) id: u16,
}

pub struct VertexMesh {
    pub columns: Arc<VertexColumns>,
    property: Option<ObjectOccurrence>,
    model: bool,
    json: OnceLock<Value>,
}

pub struct VertexColumns {
    pub vertex_count: usize,
    pub positions: Option<Vec<Position>>,
    pub normals: Option<Vec<Position>>,
    pub colors: Option<Vec<u32>>,
    pub uv_sets: usize,
    uvs: Vec<[ResourceFloat; 2]>,
    pub indices: Vec<u16>,
}

impl VertexColumns {
    pub fn uvs(&self) -> &[[ResourceFloat; 2]] {
        &self.uvs
    }

    pub fn uv0(&self, vertex: usize) -> Option<[ResourceFloat; 2]> {
        (self.uv_sets != 0).then(|| self.uvs[vertex * self.uv_sets])
    }

    fn uvs_projection_height(&self) -> usize {
        // JSON nests UVs by vertex and by coordinate pair. Nonfinite
        // words have one additional object level for the IEEE marker.
        if self.uvs.is_empty() {
            1 + usize::from(self.vertex_count != 0)
        } else {
            4 + usize::from(self.uvs.iter().flatten().any(nonfinite))
        }
    }

    fn projection_heights(&self) -> (usize, usize) {
        let scalars = 1 + usize::from(
            !self.indices.is_empty()
                || self
                    .colors
                    .as_ref()
                    .is_some_and(|colors| !colors.is_empty()),
        );
        let before_property = scalars
            .max(vector_projection_height(
                self.positions.as_deref().unwrap_or_default(),
            ))
            .max(vector_projection_height(
                self.normals.as_deref().unwrap_or_default(),
            ));
        (before_property, self.uvs_projection_height())
    }
}

struct VertexUvs<'a>(&'a VertexColumns);
impl Serialize for VertexUvs<'_> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let columns = self.0;
        let mut rows = serializer.serialize_seq(Some(columns.vertex_count))?;
        for vertex in 0..columns.vertex_count {
            let start = vertex * columns.uv_sets;
            rows.serialize_element(&columns.uvs[start..start + columns.uv_sets])?;
        }
        rows.end()
    }
}

impl Serialize for VertexMesh {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let data = &self.columns;
        let mut out = serializer.serialize_struct("VertexMesh", if self.model { 8 } else { 9 })?;
        out.serialize_field("diffuseColors", &data.colors)?;
        out.serialize_field("indices", &data.indices)?;
        out.serialize_field("normals", &data.normals)?;
        out.serialize_field("positions", &data.positions)?;
        if self.model {
            out.serialize_field("property", &self.property)?;
        } else {
            out.serialize_field("property", &self.property_id().map(|id| ObjectValue { id }))?;
            out.serialize_field("propertyOccurrence", &self.property)?;
        }
        out.serialize_field("uvSetsPerVertex", &data.uv_sets)?;
        out.serialize_field("uvs", &VertexUvs(data))?;
        out.serialize_field("vertexCount", &data.vertex_count)?;
        out.end()
    }
}

impl VertexMesh {
    pub fn property_id(&self) -> Option<u16> {
        self.property.map(|property| property.id)
    }

    /// Height of the local columns, before following any property reference.
    pub(crate) fn local_projection_heights(&self) -> (usize, usize) {
        self.columns.projection_heights()
    }

    pub(crate) fn summary_heights(&self) -> (usize, usize) {
        let columns = &self.columns;
        let before = vector_projection_height(columns.positions.as_deref().unwrap_or_default())
            .max(1 + usize::from(!columns.indices.is_empty()));
        (before, columns.uvs_projection_height())
    }

    pub fn with_property_id(&self, id: u16) -> Self {
        Self {
            columns: Arc::clone(&self.columns),
            property: self
                .property
                .map(|property| ObjectOccurrence::new(property.encoding, id)),
            model: self.model,
            json: OnceLock::new(),
        }
    }

    pub(crate) fn read_columns(r: &mut Reader<'_>) -> Result<VertexColumns> {
        let vertex_count = r.u16()? as usize;
        let vertex_positions = (r.u8()? != 0)
            .then(|| positions(r, vertex_count))
            .transpose()?;
        let normals = (r.u8()? != 0)
            .then(|| positions(r, vertex_count))
            .transpose()?;
        let colors = (r.u8()? != 0)
            .then(|| {
                (0..vertex_count)
                    .map(|_| r.u32())
                    .collect::<Result<Vec<_>>>()
            })
            .transpose()?;
        let uv_sets = r.u16()? as usize;
        if uv_sets > 16 {
            return Err("UV set limit".into());
        }
        let uvs = (0..vertex_count * uv_sets)
            .map(|_| Ok([r.f32()?, r.f32()?]))
            .collect::<Result<_>>()?;
        Ok(VertexColumns {
            vertex_count,
            positions: vertex_positions,
            normals,
            colors,
            uv_sets,
            uvs,
            indices: Vec::new(),
        })
    }

    pub(crate) fn finish(
        r: &mut Reader<'_>,
        mut columns: VertexColumns,
        property: Option<ObjectOccurrence>,
        model: bool,
    ) -> Result<Self> {
        let count = r.u16()? as usize;
        columns.indices = (0..count).map(|_| r.u16()).collect::<Result<_>>()?;
        if model {
            for index in &columns.indices {
                check_index(*index as usize, columns.vertex_count, false)?;
            }
        }
        Ok(Self {
            columns: Arc::new(columns),
            property,
            model,
            json: OnceLock::new(),
        })
    }
}

pub struct AssetXml {
    pub source: BinaryXml,
    json: OnceLock<Value>,
}

#[derive(Clone)]
pub enum AssetField {
    Data(Value),
    Rigid(Arc<RigidMesh>),
    Skin(Arc<SkinMesh>),
    Vertex(Arc<VertexMesh>),
    Xml(Arc<AssetXml>),
    Keys(Arc<KeyTrack>),
    Morph(Arc<MorphData>),
    Text(Arc<AssetText>),
}

pub struct AssetText {
    source: String,
    json: OnceLock<Value>,
}
impl From<Value> for AssetField {
    fn from(value: Value) -> Self {
        Self::Data(value)
    }
}
impl Serialize for AssetField {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::Data(value) => value.serialize(serializer),
            Self::Rigid(mesh) => mesh.as_ref().serialize(serializer),
            Self::Skin(mesh) => mesh.as_ref().serialize(serializer),
            Self::Vertex(mesh) => mesh.as_ref().serialize(serializer),
            Self::Xml(xml) => xml.source.serialize(serializer),
            Self::Keys(keys) => keys.as_ref().serialize(serializer),
            Self::Morph(morph) => morph.as_ref().serialize(serializer),
            Self::Text(text) => text.source.serialize(serializer),
        }
    }
}
impl AssetField {
    pub(crate) fn authored_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(&text.source),
            Self::Data(value) => value.as_str(),
            _ => None,
        }
    }

    pub(crate) fn text(source: String) -> Self {
        Self::Text(Arc::new(AssetText {
            source,
            json: OnceLock::new(),
        }))
    }

    pub(crate) fn xml(source: BinaryXml) -> Self {
        Self::Xml(Arc::new(AssetXml {
            source,
            json: OnceLock::new(),
        }))
    }

    pub(crate) fn compatibility_value(&self) -> &Value {
        match self {
            Self::Data(value) => value,
            Self::Rigid(mesh) => mesh.json.get_or_init(|| {
                serde_json::to_value(mesh.as_ref()).expect("Rigid mesh serialization")
            }),
            Self::Skin(mesh) => mesh.json.get_or_init(|| {
                serde_json::to_value(mesh.as_ref()).expect("Skin mesh serialization")
            }),
            Self::Vertex(mesh) => mesh.json.get_or_init(|| {
                serde_json::to_value(mesh.as_ref()).expect("Vertex mesh serialization")
            }),
            Self::Xml(xml) => xml.json.get_or_init(|| {
                serde_json::to_value(&xml.source).expect("Binary XML serialization")
            }),
            Self::Keys(keys) => keys.json.get_or_init(|| {
                serde_json::to_value(keys.as_ref()).expect("Controller key serialization")
            }),
            Self::Morph(morph) => morph.json.get_or_init(|| {
                serde_json::to_value(morph.as_ref()).expect("Morph data serialization")
            }),
            Self::Text(text) => text.json.get_or_init(|| Value::String(text.source.clone())),
        }
    }
}

fn positions(reader: &mut Reader<'_>, count: usize) -> Result<Vec<Position>> {
    (0..count).map(|_| position(reader)).collect()
}
fn position(r: &mut Reader<'_>) -> Result<Position> {
    Ok([r.f32()?, r.f32()?, r.f32()?])
}
fn indices(r: &mut Reader<'_>) -> Result<[u16; 3]> {
    Ok([r.u16()?, r.u16()?, r.u16()?])
}
fn matrix(r: &mut Reader<'_>) -> Result<[ResourceFloat; 12]> {
    let mut values = [ResourceFloat(0); 12];
    for value in &mut values {
        *value = r.f32()?;
    }
    Ok(values)
}
pub(crate) fn check_index(i: usize, len: usize, sentinel: bool) -> Result<()> {
    if i < len || (sentinel && i == 65535) {
        Ok(())
    } else {
        Err(format!("geometry index {i} exceeds {len}"))
    }
}
impl RigidMesh {
    pub(crate) fn projection_height(&self) -> usize {
        if !self.faces.is_empty() {
            return 4;
        }
        let texcoords = if self.texcoords.is_empty() {
            1
        } else {
            3 + usize::from(
                self.texcoords
                    .iter()
                    .any(|uv| nonfinite(&uv.u) || nonfinite(&uv.v)),
            )
        };
        texcoords
            .max(vector_projection_height(&self.positions))
            .max(vector_projection_height(&self.normals))
    }

    /// Visit corners in serialized face order. Parse-time index validation
    /// covers the entire mesh, including unused normals and adjacency.
    pub fn corners(
        &self,
    ) -> impl Iterator<Item = ([ResourceFloat; 3], [ResourceFloat; 3], &MeshUv)> {
        self.faces.iter().flat_map(move |face| {
            (0..3).map(move |corner| {
                let uv = &self.texcoords[usize::from(face.texcoord_indices[corner])];
                (
                    self.positions[usize::from(face.position_indices[corner])],
                    self.normals[usize::from(uv.normal_index)],
                    uv,
                )
            })
        })
    }

    pub(crate) fn parse(r: &mut Reader<'_>, model: bool) -> Result<Self> {
        let maximum = if model { 2_000_000 } else { 1_000_000 };
        let count = r.count(maximum)?;
        let mesh_positions = positions(r, count)?;
        let count = r.count(maximum)?;
        let normals = positions(r, count)?;
        let count = r.count(if model { 6_000_000 } else { 1_000_000 })?;
        let texcoords = (0..count)
            .map(|_| {
                Ok(MeshUv {
                    raw_word: r.u16()?,
                    normal_index: r.u16()?,
                    u: r.f32()?,
                    v: r.f32()?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let count = r.count(if model { 4_000_000 } else { 1_000_000 })?;
        let faces = (0..count)
            .map(|_| {
                Ok(MeshFace {
                    texcoord_indices: indices(r)?,
                    adjacent_face_indices: indices(r)?,
                    position_indices: indices(r)?,
                    winding: r.u8()?,
                    outline_open_edge: r.u8()?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        for uv in &texcoords {
            check_index(usize::from(uv.normal_index), normals.len(), false)?;
        }
        for face in &faces {
            for index in face.texcoord_indices {
                check_index(usize::from(index), texcoords.len(), false)?;
            }
            for index in face.position_indices {
                check_index(usize::from(index), mesh_positions.len(), false)?;
            }
            for index in face.adjacent_face_indices {
                check_index(usize::from(index), faces.len(), true)?;
            }
        }
        Ok(Self {
            positions: mesh_positions,
            normals,
            texcoords,
            faces,
            json: OnceLock::new(),
        })
    }
}
impl SkinMesh {
    pub(crate) fn projection_height(&self) -> usize {
        // Packed triangle bytes, and nonfinite vector or matrix entries, use
        // an extra object level in the compatibility representation.
        if !self.triangles.is_empty()
            || self
                .vertices
                .iter()
                .any(|vertex| vertex.position.iter().chain(&vertex.normal).any(nonfinite))
            || self.bones.iter().any(|bone| {
                bone.inverse_bind
                    .iter()
                    .chain(&bone.local_bind)
                    .any(nonfinite)
            })
        {
            return 5;
        }
        if !self.vertices.is_empty()
            || !self.bones.is_empty()
            || self
                .wedges
                .iter()
                .any(|wedge| nonfinite(&wedge.u) || nonfinite(&wedge.v))
        {
            return 4;
        }
        if self.wedges.is_empty() {
            1
        } else {
            3
        }
    }

    pub(crate) fn parse(r: &mut Reader<'_>) -> Result<Self> {
        let count = r.count(65535)?;
        let vertices = (0..count)
            .map(|_| {
                Ok(SkinVertex {
                    position: position(r)?,
                    normal: position(r)?,
                    bone0: r.u16()?,
                    bone1: r.u16()?,
                    weight0: r.f32()?,
                    weight1: r.f32()?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let count = r.count(65535)?;
        let wedges = (0..count)
            .map(|_| {
                Ok(SkinWedge {
                    skin_vertex_index: r.u32()?,
                    u: r.f32()?,
                    v: r.f32()?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let count = r.count(65535)?;
        let triangles = (0..count)
            .map(|_| {
                let wedge_indices = indices(r)?;
                let raw: [u8; 6] = r.take(6)?.try_into().unwrap();
                Ok(SkinTriangle {
                    wedge_indices,
                    unknown06: Bytes6 { raw },
                    adjacent_triangle_indices: std::array::from_fn(|i| {
                        u16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]])
                    }),
                    position_indices: indices(r)?,
                    winding: r.u8()?,
                    unknown13: r.u8()?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let count = r.count(65535)?;
        let bones = (0..count)
            .map(|_| {
                Ok(SkinBone {
                    inverse_bind: matrix(r)?,
                    local_bind: matrix(r)?,
                    parent_index: r.u16()?,
                    enabled: r.u8()?,
                    reserved: r.u8()?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        for wedge in &wedges {
            check_index(wedge.skin_vertex_index as usize, vertices.len(), false)?;
        }
        for triangle in &triangles {
            for index in triangle.wedge_indices {
                check_index(usize::from(index), wedges.len(), false)?;
            }
            for index in triangle.position_indices {
                check_index(usize::from(index), vertices.len(), false)?;
            }
            for index in triangle.adjacent_triangle_indices {
                check_index(usize::from(index), triangles.len(), true)?;
            }
        }
        Ok(Self {
            vertices,
            wedges,
            triangles,
            bones,
            json: OnceLock::new(),
        })
    }
}

#[cfg(test)]
mod skin_mesh_tests {
    use super::*;
    use crate::{
        track_admission::{expand, run_graph},
        AssetGraph,
    };
    use serde_json::json;
    use std::collections::BTreeMap;

    #[test]
    fn skin_admission_checks_native_columns_at_the_compatibility_depth_limit() {
        let fixtures = [
            (None, false, None, 1),
            (Some(0x80000000_u32), false, None, 4),
            (Some(0xff800000), false, None, 5),
            (Some(0), true, None, 5),
            (None, false, Some(0_u32), 4),
            (None, false, Some(0x7fc00001), 5),
        ];
        for (position, triangle, bind, height) in fixtures {
            let mut bytes = Vec::new();
            bytes.extend(u32::from(position.is_some()).to_le_bytes());
            if let Some(word) = position {
                bytes.extend(word.to_le_bytes());
                bytes.extend([0; 32]);
            }
            bytes.extend(u32::from(triangle).to_le_bytes()); // Wedges.
            if triangle {
                bytes.extend([0; 12]);
            }
            bytes.extend(u32::from(triangle).to_le_bytes());
            if triangle {
                bytes.extend([0; 20]);
            }
            bytes.extend(u32::from(bind.is_some()).to_le_bytes());
            if let Some(word) = bind {
                bytes.extend(word.to_le_bytes());
                bytes.extend([0; 96]);
            }
            let mesh = Arc::new(SkinMesh::parse(&mut Reader::new(&bytes, 10)).unwrap());
            assert_eq!(mesh.projection_height(), height);
            let mut graph = AssetGraph {
                root: Value::Null,
                objects: Default::default(),
                fields: BTreeMap::from([(8, AssetField::Skin(Arc::clone(&mesh)))]),
                road_records: BTreeMap::new(),
                base: None,
            };
            let roots = [254 - height, 255 - height].map(|depth| {
                let mesh = (0..depth).fold(json!({"$fieldValue":8}), |entry, _| json!([entry]));
                json!({"kind":"track","geometry":mesh,"trackObjects":[],"trackObjectOccurrences":[]})
            });
            let actual = roots.each_ref().map(|root| {
                graph.root = json!({"root":root});
                run_graph(&graph, "admissionLedger", &json!({})).map(|_| ())
            });
            assert!(mesh.json.get().is_none());
            assert!(actual[0].is_ok());
            assert_eq!(
                actual[1].as_ref().err().map(String::as_str),
                Some("Native admission nesting exceeds limit")
            );
            for (root, actual) in roots.iter().zip(actual) {
                assert_eq!(actual, expand(&graph, root, 0).map(|_| ()));
            }
        }
    }
}
