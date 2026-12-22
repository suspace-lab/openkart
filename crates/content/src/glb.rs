use super::{course::*, *};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
const BAD: &str = "invalid_glb";
const ROAD_MIN_NORMAL_Y: f32 = 0.65;
fn bad() -> Error {
    err(BAD, "Invalid GLB structure or reference")
}
fn require(ok: bool) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(bad())
    }
}
fn keys(v: &Value, allowed: &str) -> Result<()> {
    let obj = v.as_object().ok_or_else(bad)?;
    require(obj.iter().all(|(k, x)| {
        k == "extras"
            || (!x.is_null()
                && allowed.split_whitespace().any(|s| s == k)
                && (k != "name" || x.is_string()))
    }))
}
fn num(v: &Value) -> Result<usize> {
    let x = v.as_f64().ok_or_else(bad)?;
    require(x >= 0. && x.fract() == 0.)?;
    Ok(x as usize)
}
fn opt(v: &Value, k: &str, default: usize) -> Result<usize> {
    v.get(k).map_or(Ok(default), num)
}
fn array(v: &Value) -> Result<&[Value]> {
    v.as_array()
        .filter(|a| !a.is_empty())
        .map(Vec::as_slice)
        .ok_or_else(bad)
}
fn word(b: &[u8]) -> Result<usize> {
    Ok(u32::from_le_bytes(b.get(..4).ok_or_else(bad)?.try_into().unwrap()) as usize)
}
fn chunk<'a>(b: &mut &'a [u8], kind: &[u8]) -> Result<&'a [u8]> {
    let len = word(b)?;
    require(len > 0 && len % 4 == 0 && b.get(4..8) == Some(kind) && len <= b.len() - 8)?;
    let (body, tail) = b[8..].split_at(len);
    *b = tail;
    Ok(body)
}
struct Model<'a> {
    root: &'a Value,
    bin: &'a [u8],
    seen: BTreeMap<&'static str, BTreeSet<usize>>,
    pixels: u64,
    images: Option<BTreeMap<usize, Image>>,
}
impl<'a> Model<'a> {
    fn get(&mut self, key: &'static str, i: usize) -> Result<&'a Value> {
        let v = self.root[key].get(i).ok_or_else(bad)?;
        self.seen.entry(key).or_default().insert(i);
        Ok(v)
    }
    fn view(&mut self, id: usize, target: usize) -> Result<(usize, &'a [u8])> {
        let v = self.get("bufferViews", id)?;
        keys(v, "buffer byteOffset byteLength target name")?;
        require(
            num(&v["buffer"])? == 0
                && opt(v, "target", target)? == target
                && (target != 0 || v.get("target").is_none()),
        )?;
        let off = opt(v, "byteOffset", 0)?;
        let len = num(&v["byteLength"])?;
        require(len > 0)?;
        Ok((
            off,
            self.bin
                .get(off..off.checked_add(len).ok_or_else(bad)?)
                .ok_or_else(bad)?,
        ))
    }
    fn accessor(&mut self, id: usize, kind: &str, max: usize) -> Result<(&'a [u8], usize)> {
        let a = self.get("accessors", id)?;
        keys(
            a,
            "bufferView byteOffset componentType normalized count type min max name",
        )?;
        let count = num(&a["count"])?;
        check(count <= max, LIMIT, "Accessor count exceeds budget")?;
        require(count > 0 && a["type"] == kind && a.get("normalized").is_none_or(|x| x == false))?;
        let indices = kind == "SCALAR";
        let size = match (num(&a["componentType"])?, kind) {
            (5123, "SCALAR") => 2,
            (5125, "SCALAR") => 4,
            (5126, "VEC3") => 12,
            (5126, "VEC2") => 8,
            _ => return Err(bad()),
        };
        let (start, view) =
            self.view(num(&a["bufferView"])?, if indices { 34963 } else { 34962 })?;
        let off = opt(a, "byteOffset", 0)?;
        let align = size.min(4);
        require(off % align == 0 && start % align == 0)?;
        let bytes = view
            .get(off..off.checked_add(count * size).ok_or_else(bad)?)
            .ok_or_else(bad)?;
        Ok((bytes, size))
    }
    fn material(&mut self, id: usize, uv: bool) -> Result<Material> {
        let m = self.get("materials", id)?;
        keys(
            m,
            "name pbrMetallicRoughness alphaMode doubleSided emissiveFactor",
        )?;
        require(
            m.get("alphaMode").is_none_or(|v| v == "OPAQUE")
                && m.get("doubleSided").is_none_or(Value::is_boolean),
        )?;
        if let Some(e) = m.get("emissiveFactor") {
            require(array(e)?.len() == 3 && array(e)?.iter().all(|x| x.as_f64() == Some(0.)))?
        }
        let mut material = Material {
            double_sided: m["doubleSided"].as_bool().unwrap_or(false),
            ..Material::default()
        };
        let Some(p) = m.get("pbrMetallicRoughness") else {
            return Ok(material);
        };
        keys(
            p,
            "baseColorFactor baseColorTexture metallicFactor roughnessFactor",
        )?;
        let unit = |x: &Value| x.as_f64().is_some_and(|f| (0.0..=1.).contains(&f));
        require(
            p.get("metallicFactor").is_none_or(unit) && p.get("roughnessFactor").is_none_or(unit),
        )?;
        if let Some(color) = p.get("baseColorFactor") {
            require(
                array(color)?.len() == 4
                    && array(color)?.iter().all(unit)
                    && color[3].as_f64() == Some(1.),
            )?;
            material.base_color = std::array::from_fn(|i| color[i].as_f64().unwrap() as f32);
        }
        if let Some(info) = p.get("baseColorTexture") {
            keys(info, "index texCoord")?;
            require(uv && opt(info, "texCoord", 0)? == 0)?;
            let tex = self.get("textures", num(&info["index"])?)?;
            keys(tex, "name source")?;
            let idx = num(&tex["source"])?;
            material.image = Some(idx);
            if self.seen.get("images").is_some_and(|s| s.contains(&idx)) {
                return Ok(material);
            }
            let image = self.get("images", idx)?;
            keys(image, "name mimeType bufferView")?;
            require(image["mimeType"] == "image/png")?;
            let (_, bytes) = self.view(num(&image["bufferView"])?, 0)?;
            let image = media::png(bytes, 4096, false, 256 * MIB - self.pixels)?;
            self.pixels += image.rgba.len() as u64;
            if let Some(images) = &mut self.images {
                images.insert(idx, image);
            }
        }
        Ok(material)
    }
}
fn float(b: &[u8]) -> f32 {
    f32::from_le_bytes(b[..4].try_into().unwrap())
}
fn position(bytes: &[u8], i: usize) -> [f32; 3] {
    std::array::from_fn(|j| float(&bytes[12 * i + j * 4..]))
}
#[derive(Default)]
pub(crate) struct Budget {
    nodes: usize,
    images: usize,
    primitives: usize,
    vertices: usize,
    indices: usize,
    pixels: u64,
}
pub fn validate(bytes: &[u8], collision: bool) -> Result<CollisionFaces> {
    parse(bytes, collision, &mut Budget::default(), None)
}
pub(crate) fn visual(bytes: &[u8], budget: &mut Budget) -> Result<ModelData> {
    let mut model = ModelData::default();
    parse(bytes, false, budget, Some(&mut model))?;
    Ok(model)
}
fn parse(
    bytes: &[u8],
    collision: bool,
    budget: &mut Budget,
    mut output: Option<&mut ModelData>,
) -> Result<CollisionFaces> {
    require(
        bytes.len() >= 12
            && &bytes[..4] == b"glTF"
            && word(&bytes[4..])? == 2
            && word(&bytes[8..])? == bytes.len(),
    )?;
    let mut rest = &bytes[12..];
    let text = chunk(&mut rest, b"JSON")?;
    check(
        text.len() <= 8 * 1024 * 1024,
        LIMIT,
        "GLB JSON exceeds 8 MiB",
    )?;
    let root = document::json(text).map_err(|e| if e.code == LIMIT { e } else { bad() })?;
    let bin = chunk(&mut rest, b"BIN\0")?;
    require(rest.is_empty())?;
    keys(
        &root,
        "asset scene scenes nodes meshes accessors buffers bufferViews materials textures images",
    )?;
    keys(&root["asset"], "version generator copyright minVersion")?;
    require(
        root["asset"]["version"] == "2.0"
            && ["generator", "copyright"]
                .iter()
                .all(|k| root["asset"].get(k).is_none_or(Value::is_string))
            && root["asset"].get("minVersion").is_none_or(|v| v == "2.0")
            && num(&root["scene"])? == 0
            && array(&root["scenes"])?.len() == 1
            && array(&root["buffers"])?.len() == 1,
    )?;
    let buffer = &root["buffers"][0];
    keys(buffer, "name byteLength")?;
    let n = num(&buffer["byteLength"])?;
    require(n > 0 && n <= bin.len() && bin.len() - n <= 3 && bin[n..].iter().all(|b| *b == 0))?;
    let scene = &root["scenes"][0];
    keys(scene, "name nodes")?;
    let nodes = array(&scene["nodes"])?;
    budget.nodes += nodes.len();
    budget.images += root["images"].as_array().map_or(0, Vec::len);
    check(
        budget.nodes <= 4096 && budget.images <= 1024,
        LIMIT,
        "Node or image count exceeded",
    )?;
    let mut m = Model {
        root: &root,
        bin: &bin[..n],
        seen: BTreeMap::new(),
        pixels: budget.pixels,
        images: output.is_some().then(BTreeMap::new),
    };
    let mut names = BTreeSet::new();
    let mut roads = Vec::new();
    let mut walls = Vec::new();
    let (mut vertices, mut indices, mut primitives) =
        (budget.vertices, budget.indices, budget.primitives);
    let (vmax, imax) = if collision {
        (300000, 300000)
    } else {
        (2000000, 6000000)
    };
    for id in nodes {
        let node = m.get("nodes", num(id)?)?;
        keys(node, "name mesh")?;
        let name = node["name"].as_str().ok_or_else(bad)?;
        require(
            !name.trim().is_empty()
                && names.insert(name)
                && (!collision || matches!(name, "road" | "wall")),
        )?;
        let mesh = m.get("meshes", num(&node["mesh"])?)?;
        keys(mesh, "name primitives")?;
        let parts = array(&mesh["primitives"])?;
        require(!collision || parts.len() == 1)?;
        primitives += parts.len();
        check(primitives <= 8192, LIMIT, "Too many primitives")?;
        let mut primitives_out = Vec::new();
        for p in parts {
            keys(p, "attributes mode indices material")?;
            require(opt(p, "mode", 4)? == 4)?;
            let attrs = &p["attributes"];
            keys(
                attrs,
                if collision {
                    "POSITION"
                } else {
                    "POSITION NORMAL TEXCOORD_0"
                },
            )?;
            require(attrs.get("extras").is_none())?;
            let pid = num(&attrs["POSITION"])?;
            let (pos, _) = m.accessor(pid, "VEC3", vmax - vertices)?;
            let count = pos.len() / 12;
            let (idx, width) = m.accessor(num(&p["indices"])?, "SCALAR", imax - indices)?;
            let ni = idx.len() / width;
            require(ni % 3 == 0)?;
            indices += ni;
            vertices += if collision || attrs.get("NORMAL").is_some() {
                count
            } else {
                ni.max(count)
            };
            check(vertices <= vmax, LIMIT, "Vertex budget exceeded")?;
            for axis in 0..3 {
                let mut lo = f32::INFINITY;
                let mut hi = f32::NEG_INFINITY;
                for b in pos.as_chunks::<12>().0 {
                    let x = float(&b[4 * axis..]);
                    require(x.is_finite() && x.abs() <= 8192.)?;
                    lo = lo.min(x);
                    hi = hi.max(x);
                }
                for (k, want) in [("min", lo), ("max", hi)] {
                    let bounds = array(&root["accessors"][pid][k])?;
                    require(
                        bounds.len() == 3 && bounds[axis].as_f64().ok_or_else(bad)? as f32 == want,
                    )?;
                }
            }
            let (mut normals, mut texcoords) = (None, None);
            for (k, ty) in [("NORMAL", "VEC3"), ("TEXCOORD_0", "VEC2")] {
                if let Some(a) = attrs.get(k) {
                    let (data, size) = m.accessor(num(a)?, ty, vmax)?;
                    require(
                        data.len() / size == count
                            && data.as_chunks::<4>().0.iter().all(|b| float(b).is_finite()),
                    )?;
                    if k == "NORMAL" {
                        require((0..count).all(|i| {
                            let n = length(position(data, i));
                            n.is_finite() && n > 0.
                        }))?;
                        normals = Some(data);
                    } else {
                        texcoords = Some(data);
                    }
                }
            }
            let material = if let Some(mat) = p.get("material") {
                require(!collision)?;
                m.material(num(mat)?, attrs.get("TEXCOORD_0").is_some())?
            } else {
                Material::default()
            };
            let mut primitive = Primitive {
                material,
                uv: texcoords.map(|_| Vec::new()),
                ..Primitive::default()
            };
            let uv = |i: usize| {
                let b = texcoords.unwrap();
                [float(&b[i * 8..]), float(&b[i * 8 + 4..])]
            };
            if output.is_some() {
                primitive.indices.reserve_exact(ni);
                if let Some(data) = normals {
                    primitive.positions = (0..count).map(|i| position(pos, i)).collect();
                    primitive.normals = (0..count)
                        .map(|i| {
                            let n = position(data, i);
                            let l = length(n);
                            n.map(|v| v / l)
                        })
                        .collect();
                    if let Some(out) = &mut primitive.uv {
                        out.extend((0..count).map(uv));
                    }
                }
            }
            for tri in idx.chunks_exact(3 * width) {
                let mut t = [[0.; 3]; 3];
                for (dst, b) in t.iter_mut().zip(tri.chunks_exact(width)) {
                    let i = if width == 2 {
                        u16::from_le_bytes(b.try_into().unwrap()) as usize
                    } else {
                        word(b)?
                    };
                    require(i < count)?;
                    *dst = position(pos, i);
                    if output.is_some() {
                        if normals.is_some() {
                            primitive.indices.push(i as u32);
                        } else {
                            primitive.indices.push(primitive.positions.len() as u32);
                            primitive.positions.push(*dst);
                            if let Some(out) = &mut primitive.uv {
                                out.push(uv(i));
                            }
                        }
                    }
                }
                let cross = normal(t);
                let l = length(cross);
                require(l > 0. && l.is_finite())?;
                if output.is_some() && normals.is_none() {
                    primitive.normals.extend([cross.map(|v| v / l); 3]);
                }
                if collision {
                    let y = cross[1] / l;
                    require(
                        l >= 1e-6
                            && if name == "road" {
                                y >= ROAD_MIN_NORMAL_Y
                            } else {
                                y.abs() < ROAD_MIN_NORMAL_Y
                            },
                    )?;
                    if name == "road" {
                        roads.push(t)
                    } else {
                        walls.push(t)
                    }
                }
            }
            if output.is_some() {
                primitives_out.push(primitive);
            }
        }
        if let Some(out) = output.as_deref_mut() {
            out.nodes.push(MeshNode {
                name: name.to_owned(),
                primitives: primitives_out,
            });
        }
    }
    require(!collision || !roads.is_empty())?;
    for key in [
        "nodes",
        "meshes",
        "accessors",
        "bufferViews",
        "materials",
        "textures",
        "images",
    ] {
        if let Some(v) = root.get(key) {
            require(array(v)?.len() == m.seen.get(key).map_or(0, BTreeSet::len))?
        }
    }
    if let Some(out) = output {
        out.images = m.images.unwrap_or_default();
        budget.pixels = m.pixels;
        budget.primitives = primitives;
        budget.vertices = vertices;
        budget.indices = indices;
    }
    Ok(CollisionFaces { roads, walls })
}
