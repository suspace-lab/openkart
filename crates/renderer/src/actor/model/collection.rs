//! Collection body/rigid/socket publication, matching CharacterSocket's f32 sites.
use crate::actor_math::{self as math, M};
use crate::{RuntimeError, RuntimeErrorExt};
use serde_json::Value;
#[derive(Clone)]
pub struct Collection {
    pub root: usize,
    pub body: usize,
    pub rigids: Vec<usize>,
    pub sockets: Vec<(usize, usize)>,
    pub frozen: std::collections::BTreeMap<usize, [f64; 16]>,
    pub pending: std::collections::BTreeMap<usize, [f64; 16]>,
}
impl Collection {
    pub fn read(value: &Value, nodes: usize, bones: usize) -> Result<Self, &'static str> {
        let index = |value: &Value, limit: usize| {
            value
                .as_u64()
                .filter(|n| *n < (limit as u64))
                .map(|n| n as usize)
                .ok_or("Collection node/bone index")
        };
        let root = index(&value["root"], nodes)?;
        let body = index(&value["body"], nodes)?;
        let rigids = value["rigids"]
            .as_array()
            .ok_or("Collection rigid bindings")?
            .iter()
            .map(|v| index(v, nodes))
            .collect::<Result<Vec<_>, _>>()?;
        let sockets = value["sockets"]
            .as_array()
            .ok_or("Collection socket bindings")?
            .iter()
            .map(|v| Ok((index(&v[0], nodes)?, index(&v[1], bones)?)))
            .collect::<Result<Vec<_>, &'static str>>()?;
        if root >= body
            || rigids.iter().any(|node| *node <= root)
            || sockets.len() != 3
            || bones <= 14
        {
            return Err("Collection attachment order");
        }
        Ok(Self {
            root,
            body,
            rigids,
            sockets,
            frozen: std::collections::BTreeMap::new(),
            pending: std::collections::BTreeMap::new(),
        })
    }
}
pub(crate) fn socket_matrix(matrix: M) -> [f64; 16] {
    let f = math::f;
    let scale = std::array::from_fn::<_, 3, _>(|column| {
        let a = matrix[column];
        let b = matrix[4 + column];
        let c = matrix[8 + column];
        f(f(f(f(a * a) + f(b * b)) + f(c * c)).sqrt())
    });
    let unit = scale.iter().all(|scale| *scale == 1.);
    let mut out = [0.; 12];
    for column in 0..3 {
        let inverse = if unit { 1. } else { f(1. / scale[column]) };
        for row in 0..3 {
            let value = matrix[row * 4 + column];
            let basis = f(if unit { value } else { f(value * inverse) });
            out[row * 4 + column] = if unit {
                basis
            } else {
                f(basis * scale[column])
            };
        }
    }
    for row in 0..3 {
        out[row * 4 + 3] = f(matrix[row * 4 + 3]);
    }
    math::wide(out)
}
pub fn resource_character_socket(values: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    let matrix: M = values
        .try_into()
        .map_err(|_| RuntimeError::message("CharacterSocket pose layout"))?;
    Ok(socket_matrix(matrix).to_vec())
}
// Optimization note (collection-socket-normalization): retain Float32Array write /
// publish normalization, unit fast path and f32 products exactly. A direct bone
// matrix copy changes rounding for non-unit scales; NOT_MEASURED. Require socket
// matrices, hidden/visible publication, rigid holder skips and image/CPU/GPU A/B.
