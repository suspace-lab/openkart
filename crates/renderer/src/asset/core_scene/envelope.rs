//! Conservative transfer envelopes over native raw authored geometry/PRS.
use crate::asset_core_scene::{compile, field, flt, vec3, word, SceneKeys, SceneNode};
use crate::asset_resources::AssetGraph;
use serde_json::{json, Value};
type Interval = [f64; 2];
type Bounds = [Interval; 3];
type Basis = [[Interval; 3]; 3];
fn pad(v: Interval) -> Interval {
    let margin = v[0].abs().max(v[1].abs()) * 9.5367431640625e-7 + 1e-6;
    [v[0] - margin, v[1] + margin]
}
fn multiply(a: Interval, b: Interval) -> Interval {
    let v = [a[0] * b[0], a[0] * b[1], a[1] * b[0], a[1] * b[1]];
    pad([
        v.into_iter().fold(f64::INFINITY, f64::min),
        v.into_iter().fold(f64::NEG_INFINITY, f64::max),
    ])
}
fn transform(bounds: Bounds, basis: Basis, position: Bounds) -> Bounds {
    std::array::from_fn(|axis| {
        let mut min = position[axis][0];
        let mut max = position[axis][1];
        for i in 0..3 {
            let v = multiply(basis[axis][i], bounds[i]);
            min += v[0];
            max += v[1];
        }
        pad([min, max])
    })
}
fn valid(b: Bounds) -> bool {
    b.iter().all(|v| {
        v[0] as f32 != f32::NEG_INFINITY
            && v[1] as f32 != f32::INFINITY
            && (v[0] as f32).is_finite()
            && (v[1] as f32).is_finite()
            && v[0] <= v[1]
    })
}
fn vector(g: &AssetGraph, c: SceneKeys<'_>, fallback: [f64; 3]) -> Option<Bounds> {
    if c.is_null() {
        return Some(fallback.map(|v| [v, v]));
    }
    let kind = c.kind().ok()?;
    if ![0., 1., 3.].contains(&kind) {
        return None;
    }
    let rows = c.rows(g).ok()?;
    if rows.is_empty() {
        return None;
    }
    let mut previous = None;
    let mut bounds = [[f64::INFINITY, f64::NEG_INFINITY]; 3];
    for row in rows {
        let time = word(&row, 0).ok()?;
        if previous.map_or(time != 0, |p| time <= p) {
            return None;
        }
        previous = Some(time);
        for i in 0..3 {
            let value = flt(&row, 4 + i * 4).ok()?;
            if !value.is_finite() {
                return None;
            }
            bounds[i][0] = bounds[i][0].min(value);
            bounds[i][1] = bounds[i][1].max(value);
        }
    }
    let b = bounds.map(pad);
    valid(b).then_some(b)
}
fn rotation(g: &AssetGraph, c: SceneKeys<'_>, fallback: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    if c.is_null() {
        return Some(fallback);
    }
    if match c {
        SceneKeys::Native(keys) => keys.kind != 1,
        SceneKeys::Projection(value) => value["type"] != 1,
    } {
        return None;
    }
    let rows = c.rows(g).ok()?;
    if rows.len() != 1 || word(&rows[0], 0).ok()? != 0 {
        return None;
    }
    let q = [
        flt(&rows[0], 4).ok()?,
        flt(&rows[0], 8).ok()?,
        flt(&rows[0], 12).ok()?,
        flt(&rows[0], 16).ok()?,
    ];
    if q.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let [w, x, y, z] = q;
    let f = |v: f64| v as f32 as f64;
    Some([
        [
            f(1. - f(2. * f(f(y * y) + f(z * z)))),
            f(2. * f(f(x * y) - f(w * z))),
            f(2. * f(f(x * z) + f(w * y))),
        ],
        [
            f(2. * f(f(x * y) + f(w * z))),
            f(1. - f(2. * f(f(x * x) + f(z * z)))),
            f(2. * f(f(y * z) - f(w * x))),
        ],
        [
            f(2. * f(f(x * z) - f(w * y))),
            f(2. * f(f(y * z) + f(w * x))),
            f(1. - f(2. * f(f(x * x) + f(y * y)))),
        ],
    ])
}
fn compute(g: &AssetGraph, id: u16) -> Option<Value> {
    let compiled = compile(g, &[]).ok()?;
    let root = compiled.objects.iter().position(|object| *object == id)?;
    let serialized = &compiled.buffers.iter().find(|(kind, _)| *kind == 4)?.1;
    let input = &compiled.buffers.iter().find(|(kind, _)| *kind == 3)?.1;
    let mut result: Option<Bounds> = None;
    for index in root..compiled.nodes.len() {
        let mut ancestor = index as i32;
        while ancestor >= 0 && ancestor != root as i32 {
            ancestor = compiled.nodes[ancestor as usize].parent;
        }
        if ancestor != root as i32 {
            break;
        }
        use openkart_resources::AssetField;
        let node = compiled.nodes[index].source;
        let mut bounds = [[f64::INFINITY, f64::NEG_INFINITY]; 3];
        let mut count = 0;
        let mut point = |point: [f64; 3]| -> Option<()> {
            if point.iter().any(|value| !value.is_finite()) {
                return None;
            }
            for axis in 0..3 {
                bounds[axis][0] = bounds[axis][0].min(point[axis]);
                bounds[axis][1] = bounds[axis][1].max(point[axis]);
            }
            count += 1;
            Some(())
        };
        let key = if node.class() == Some("ReToonRigid") {
            "rigidGeometry"
        } else {
            "vertexData"
        };
        let typed = matches!(node, SceneNode::Native { .. });
        match typed.then(|| node.geometry_field(g, key)).flatten() {
            Some(AssetField::Vertex(mesh)) => {
                if let Some(positions) = &mesh.columns.positions {
                    for p in positions {
                        point(p.map(|word| f32::from_bits(word.0) as f64))?;
                    }
                }
            }
            Some(AssetField::Rigid(mesh)) => {
                for p in &mesh.positions {
                    point(p.map(|word| f32::from_bits(word.0) as f64))?;
                }
            }
            None if matches!(node, SceneNode::Native { node, .. } if node.geometry_field().is_none()) =>
                {}
            _ => {
                let raw = node.compatibility(g).ok()?;
                let positions = field(g, field(g, raw, "vertexData").ok()?, "positions").ok()?;
                let points = if positions.is_null() {
                    field(g, field(g, raw, "rigidGeometry").ok()?, "positions").ok()?
                } else {
                    positions
                };
                if let Some(points) = points.as_array() {
                    for p in points {
                        point(vec3(p).ok()?)?;
                    }
                }
            }
        }
        if count == 0 {
            continue;
        }
        if !valid(bounds) {
            return None;
        }
        let mut parent = index as i32;
        while parent >= 0 {
            let index_parent = parent as usize;
            let node = compiled.nodes[index_parent].source;
            if node.class() == Some("ReBillboard") {
                return None;
            }
            let prs = node.controller(g, 1).ok()?.prs();
            let matrix = &serialized[index_parent * 16..index_parent * 16 + 16];
            let initial_basis =
                std::array::from_fn(|r| std::array::from_fn(|c| [matrix[c * 4 + r]; 2]));
            let initial_position = std::array::from_fn(|r| [matrix[12 + r]; 2]);
            if let Some((_, prs)) = prs {
                let fallback = &input[index_parent * 32..index_parent * 32 + 15];
                let position = vector(
                    g,
                    prs.keys(g, "position").ok()?,
                    fallback[..3].try_into().ok()?,
                )?;
                let scale = vector(
                    g,
                    prs.keys(g, "scale").ok()?,
                    fallback[12..15].try_into().ok()?,
                )?;
                let basis = rotation(
                    g,
                    prs.keys(g, "rotation").ok()?,
                    std::array::from_fn(|r| std::array::from_fn(|c| fallback[3 + r * 3 + c])),
                )?;
                let animated = transform(
                    bounds,
                    std::array::from_fn(|r| {
                        std::array::from_fn(|c| multiply([basis[r][c]; 2], scale[c]))
                    }),
                    position,
                );
                let initial = transform(bounds, initial_basis, initial_position);
                bounds = std::array::from_fn(|axis| {
                    [
                        animated[axis][0].min(initial[axis][0]),
                        animated[axis][1].max(initial[axis][1]),
                    ]
                });
            } else {
                bounds = transform(bounds, initial_basis, initial_position);
            }
            if !valid(bounds) {
                return None;
            }
            parent = compiled.nodes[index_parent].parent;
        }
        result = Some(if let Some(previous) = result {
            std::array::from_fn(|axis| {
                [
                    bounds[axis][0].min(previous[axis][0]),
                    bounds[axis][1].max(previous[axis][1]),
                ]
            })
        } else {
            bounds
        });
    }
    result.map(|r| json!({"min":[r[0][0],r[2][0],-r[1][1]],"max":[r[0][1],r[2][1],-r[1][0]]}))
}
pub(crate) fn run(graph: &AssetGraph, id: u16) -> Value {
    compute(graph, id).unwrap_or(Value::Null)
}
// Optimization note (raw-transfer-intervals): preserve original Number interval order,
// padding and f32 quaternion sites. AABB/SIMD alternatives gain NOT_MEASURED;
// require static/PRS/unsupported/billboard and transfer rejection A/B first.
