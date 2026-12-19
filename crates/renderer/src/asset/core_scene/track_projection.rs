//! Resolve an admitted cross-era draw plan against the installed scene orders.
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Deserialize)]
pub(super) struct TrackProjectionPlan {
    mirror: Vec<[u16; 2]>,
    retain: Vec<u16>,
    exclude: Vec<u16>,
    roots: Vec<[u16; 2]>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    Authority,
    Visual,
}

pub(super) struct TrackScene {
    pub(super) role: Role,
    nodes: Vec<Node>,
    by_object: HashMap<u16, usize>,
}

struct Node {
    object: u16,
    parent: i32,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub(super) struct Roots<'a> {
    roots: Vec<u16>,
    exclude: &'a [u16],
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub(super) struct Bindings {
    mirror: Vec<[usize; 2]>,
    retain: Vec<usize>,
}

impl TrackScene {
    pub(super) fn new(role: Role, nodes: impl IntoIterator<Item = (u16, i32)>) -> Self {
        let nodes: Vec<_> = nodes
            .into_iter()
            .map(|(object, parent)| Node { object, parent })
            .collect();
        let by_object = nodes
            .iter()
            .enumerate()
            .map(|(index, node)| (node.object, index))
            .collect();
        Self {
            role,
            nodes,
            by_object,
        }
    }
}

impl TrackProjectionPlan {
    pub(super) fn roots(&self, authority: &TrackScene) -> Roots<'_> {
        let roots = self
            .roots
            .iter()
            .filter_map(|&[owner, target]| {
                let &index = authority.by_object.get(&owner)?;
                (authority.nodes[index].parent == -1).then_some(target)
            })
            .collect();
        Roots {
            roots,
            exclude: &self.exclude,
        }
    }

    pub(super) fn bindings(
        &self,
        authority: &TrackScene,
        visual: &TrackScene,
    ) -> Result<Bindings, &'static str> {
        // Compiled scenes enumerate every parent before its children. Index 0
        // is the main scene; roots installed beside it own detached subtrees.
        let mut detached = Vec::with_capacity(authority.nodes.len());
        for (index, node) in authority.nodes.iter().enumerate() {
            detached.push(if node.parent == -1 {
                index != 0
            } else {
                detached[node.parent as usize]
            });
        }

        let mut mirror = Vec::with_capacity(self.mirror.len());
        let mut replaced = vec![false; authority.nodes.len()];
        for [source, target] in &self.mirror {
            let owner = authority.by_object.get(source).copied();
            let draw = visual.by_object.get(target).copied();
            if draw.is_none() && owner.is_none_or(|index| detached[index]) {
                continue;
            }
            let (Some(owner), Some(draw)) = (owner, draw) else {
                return Err("Track projection is missing a gameplay draw node.");
            };
            mirror.push([owner, draw]);
            replaced[owner] = true;
        }
        let keep: HashSet<_> = self.retain.iter().copied().collect();
        let retain = authority
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| {
                (!replaced[index] && (detached[index] || keep.contains(&node.object)))
                    .then_some(index)
            })
            .collect();
        Ok(Bindings { mirror, retain })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> TrackScene {
        TrackScene::new(
            Role::Authority,
            [
                (100, -1),
                (80, 0),
                (40, 0),
                (30, -1),
                (21, 3),
                (20, 4),
                (12, -1),
                (10, 6),
            ],
        )
    }

    #[test]
    fn keeps_audited_root_order_and_uses_authority_manifest_order_for_retained_nodes() {
        let authority = fixture();
        let visual = TrackScene::new(Role::Visual, [(900, -1), (200, 0), (400, -1), (300, 2)]);
        let plan: TrackProjectionPlan = serde_json::from_value(json!({
            "roots": [[12,400],[21,600],[999,700],[30,800]],
            "exclude": [52,51],
            "retain": [10,40,80,100],
            "mirror": [[21,300],[999,999],[20,800],[80,200]]
        }))
        .unwrap();

        assert_eq!(
            plan.roots(&authority),
            Roots {
                roots: vec![400, 800],
                exclude: &[52, 51]
            }
        );
        assert_eq!(
            plan.bindings(&authority, &visual).unwrap(),
            Bindings {
                mirror: vec![[4, 3], [1, 1]],
                retain: vec![0, 2, 3, 5, 6, 7],
            }
        );
    }

    #[test]
    fn missing_main_draw_or_present_visual_without_owner_keep_the_original_error() {
        let authority = fixture();
        let visual = TrackScene::new(Role::Visual, [(900, -1), (200, 0)]);
        for mirror in [[[80, 300]], [[999, 200]]] {
            let plan: TrackProjectionPlan = serde_json::from_value(json!({
                "roots": [], "exclude": [], "retain": [], "mirror": mirror
            }))
            .unwrap();
            assert_eq!(
                plan.bindings(&authority, &visual).unwrap_err(),
                "Track projection is missing a gameplay draw node.",
            );
        }
    }
}
