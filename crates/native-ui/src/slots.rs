//! Pure slot frame data and geometry helpers.

use crate::tree::{number, Node, Rect, Result, Tree};
use std::collections::BTreeMap;

#[derive(Clone, Default)]
pub struct SlotFrames(pub BTreeMap<u32, Vec<f64>>, pub BTreeMap<u32, bool>);

impl SlotFrames {
    pub fn apply(&mut self, nodes: &mut BTreeMap<u32, Node>) {
        self.0
            .retain(|id, _| nodes.get(id).is_some_and(|n| n.slot_binding.is_some()));
        self.1.retain(|id, _| self.0.contains_key(id));
        for (id, values) in &self.0 {
            let mut bounds = [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ];
            for row in values.chunks_exact(15) {
                bounds[0] = bounds[0].min(row[3]);
                bounds[1] = bounds[1].min(row[4]);
                bounds[2] = bounds[2].max(row[5]);
                bounds[3] = bounds[3].max(row[6]);
            }
            if values.is_empty() {
                bounds = [0.; 4];
            }
            nodes.get_mut(id).unwrap().attrs.insert(
                "windowRect".into(),
                format!("{} {} {} {}", bounds[0], bounds[1], bounds[2], bounds[3]),
            );
        }
    }
}

pub fn panel_rect(tree: &Tree, parent: Rect, edges: &[f64]) -> Result<Rect> {
    let mut node = Node {
        id: 0,
        kind: "Panel".into(),
        attrs: Default::default(),
        dialect: Default::default(),
        children: vec![],
        metadata: None,
        presentation: Default::default(),
        motion: None,
        animation: Default::default(),
        animation_inputs: Default::default(),
        choice_binding: None,
        slot_binding: None,
        hud_binding: None,
    };
    node.attrs.insert(
        "windowRect".into(),
        format!("{} {} {} {}", edges[0], edges[1], edges[2], edges[3]),
    );
    tree.window(&node, parent, [None, None])
}

pub fn origin(n: &Node) -> [f64; 2] {
    let values = n
        .a("windowRect")
        .unwrap_or("0 0 0 0")
        .split_whitespace()
        .map(|s| number(&serde_json::Value::String(s.into())))
        .collect::<Vec<_>>();
    [values[0], values[1]]
}
