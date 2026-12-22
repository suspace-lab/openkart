//! Semantic overlays shared by resident actors and authored scene banks.
//! Native animation remains the base; overlays never rewrite authored state.
use crate::actor_outline::OutlineOverride;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NodePresentation {
    pub outline: Option<OutlineOverride>,
    pub outline_visible: bool,
    pub ghost: bool,
    pub texture_alpha: f64,
    pub toon_tint: Option<[f64; 4]>,
}
impl Default for NodePresentation {
    fn default() -> Self {
        Self {
            outline: None,
            outline_visible: true,
            ghost: false,
            texture_alpha: 1.,
            toon_tint: None,
        }
    }
}
impl NodePresentation {
    pub fn read(values: &[f64]) -> Result<Self, &'static str> {
        if values.len() == 10 {
            let mut state = Self::read(&values[..6])?;
            if values[6..]
                .iter()
                .any(|v| !v.is_finite() || !(0. ..=1.).contains(v))
            {
                return Err("Invalid toon tint");
            }
            state.toon_tint = Some(std::array::from_fn(|i| values[6 + i] as f32 as f64));
            return Ok(state);
        }
        let word = |v: f64| v.is_finite() && v >= 0. && v <= u32::MAX as f64 && v.fract() == 0.;
        match values {
            [] => Ok(Self::default()),
            [selector, center, outer, visible, ghost, alpha]
                if [-1., 0., 1.].contains(selector)
                    && word(*center)
                    && (*outer == -1. || word(*outer))
                    && [0., 1.].contains(visible)
                    && [0., 1.].contains(ghost)
                    && alpha.is_finite()
                    && (*alpha as f32).is_finite() =>
            {
                Ok(Self {
                    outline: if *selector == -1. {
                        None
                    } else {
                        Some(OutlineOverride {
                            selector: *selector as u32,
                            center: *center as u32,
                            outer: if *outer == -1. {
                                None
                            } else {
                                Some(*outer as u32)
                            },
                        })
                    },
                    outline_visible: *visible != 0.,
                    ghost: *ghost != 0.,
                    texture_alpha: *alpha as f32 as f64,
                    toon_tint: None,
                })
            }
            _ => Err("Invalid node presentation state"),
        }
    }
    pub fn inherit(self, parent: Self) -> Self {
        Self {
            outline: self.outline.or(parent.outline),
            toon_tint: self.toon_tint.or(parent.toon_tint),
            outline_visible: self.outline_visible && parent.outline_visible,
            ghost: self.ghost || parent.ghost,
            texture_alpha: (self.texture_alpha * parent.texture_alpha) as f32 as f64,
        }
    }
}
#[derive(Clone, Default)]
pub struct PresentationTree {
    parents: Vec<i32>,
    states: Vec<NodePresentation>,
    local_overrides: usize,
    driver_nodes: Vec<bool>,
    driver_outline: Option<OutlineOverride>,
}
impl PresentationTree {
    pub fn new(parents: Vec<i32>) -> Self {
        Self {
            local_overrides: 0,
            driver_nodes: Vec::new(),
            driver_outline: None,
            states: vec![NodePresentation::default(); parents.len() + 1],
            parents,
        }
    }
    // The extra final slot is the external scene root, without a host graph.
    pub fn set(&mut self, node: usize, values: &[f64]) -> Result<(), &'static str> {
        let state = NodePresentation::read(values)?;
        let slot = self
            .states
            .get_mut(node)
            .ok_or("Presentation node outside owner")?;
        if node < self.parents.len() {
            self.local_overrides -= usize::from(*slot != NodePresentation::default());
            self.local_overrides += usize::from(state != NodePresentation::default());
        }
        *slot = state;
        Ok(())
    }
    // Resolve membership once at mount. A nested pet has its own scope.
    pub(crate) fn bind_driver(&mut self, roots: &[(usize, bool)]) {
        self.driver_nodes.clear();
        // Actor admission enforces parent-before-child order.
        for (node, &parent) in self.parents.iter().enumerate() {
            let enabled = roots.iter().find(|(root, _)| *root == node).map_or_else(
                || parent >= 0 && self.driver_nodes[parent as usize],
                |&(_, enabled)| enabled,
            );
            self.driver_nodes.push(enabled);
        }
    }
    pub(crate) fn driver_outline(&mut self, center: Option<u32>) {
        self.driver_outline = center.map(|center| OutlineOverride {
            selector: 1,
            center,
            outer: Some(center & 0x00ff_ffff),
        });
    }
    pub fn resolve(&self, node: usize) -> NodePresentation {
        let mut state = self.base(node);
        if self.driver_outline.is_some()
            && self.driver_nodes.get(node) == Some(&true)
            && state.outline_visible
            && !state.ghost
        {
            state.outline = self.driver_outline;
        }
        state
    }
    fn base(&self, mut node: usize) -> NodePresentation {
        // Identity ancestors leave the initial state unchanged. The external
        // root still applies, including its original f32 alpha rounding.
        if self.local_overrides == 0 && node <= self.parents.len() {
            return NodePresentation::default().inherit(self.states[self.parents.len()]);
        }
        let mut state = NodePresentation::default();
        loop {
            state = state.inherit(self.states[node]);
            if node == self.parents.len() {
                return state;
            }
            let parent = self.parents[node];
            node = if parent < 0 {
                self.parents.len()
            } else {
                parent as usize
            };
        }
    }
}
#[derive(Clone, Copy)]
pub struct OutlineSettings {
    pub enabled: bool,
    pub style: u32,
}
impl Default for OutlineSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            style: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transient_driver_outline_preserves_authored_state_and_masks() {
        // Kart, rider, pet and a hidden part, plus an independent attachment.
        let mut tree = PresentationTree::new(vec![-1, 0, 1, 0, -1, 0]);
        tree.bind_driver(&[(0, true), (1, true), (2, false), (4, true)]);
        tree.set(
            0,
            &[0., 0xff000000u32 as f64, -1., 1., 0., 0.5, 0.25, 1., 0., 1.],
        )
        .unwrap();
        tree.set(3, &[-1., 0., -1., 0., 0., 1.]).unwrap();
        tree.set(5, &[-1., 0., -1., 1., 1., 1.]).unwrap();
        let before: Vec<_> = (0..6).map(|i| tree.resolve(i)).collect();
        tree.driver_outline(Some(0x54aa00aa));
        for i in [0, 1, 4] {
            let mut expected = before[i];
            expected.outline = Some(OutlineOverride {
                selector: 1,
                center: 0x54aa00aa,
                outer: Some(0xaa00aa),
            });
            assert_eq!(tree.resolve(i), expected);
        }
        for i in [2, 3, 5] {
            assert_eq!(tree.resolve(i), before[i]);
        }
        tree.driver_outline(None);
        assert_eq!((0..6).map(|i| tree.resolve(i)).collect::<Vec<_>>(), before);
    }

    #[test]
    fn root_only_resolution_survives_local_edits_and_rejections() {
        let mut tree = PresentationTree::new(vec![-1, 0, 1]);
        let root = [-1., 0., -1., 0., 1., 0.7];
        let local = [-1., 0., -1., 1., 0., 0.3];
        tree.set(3, &root).unwrap();
        let inherited = tree.resolve(3);
        assert_eq!(tree.resolve(2), inherited);
        for i in [0, 0, 1] {
            tree.set(i, &local).unwrap();
        }
        assert!(tree.set(0, &[1.]).is_err());
        assert!(tree.set(4, &local).is_err());
        let state = NodePresentation::read(&local).unwrap();
        assert_eq!(tree.resolve(2), state.inherit(state).inherit(inherited));
        tree.set(1, &[]).unwrap();
        assert_eq!(tree.resolve(2), state.inherit(inherited));
        tree.set(0, &[]).unwrap();
        assert_eq!(tree.local_overrides, 0);
        assert_eq!(tree.resolve(2), inherited);
    }

    #[test]
    fn toon_tint_is_normalized_nearest_and_keeps_the_existing_wire_valid() {
        let mut tree = PresentationTree::new(vec![-1, 0]);
        let parent = [-1., 0., -1., 1., 0., 1., 1., 0.67, 0.08, 0.78];
        tree.set(0, &parent).unwrap();
        assert_eq!(tree.resolve(1).toon_tint.unwrap()[0], 1.);
        let mut child = parent;
        child[6] = 0.25;
        tree.set(1, &child).unwrap();
        assert_eq!(tree.resolve(1).toon_tint.unwrap()[0], 0.25);
        tree.set(1, &[-1., 0., -1., 1., 0., 1.]).unwrap();
        assert_eq!(tree.resolve(1).toon_tint.unwrap()[0], 1.);
        let before = tree.resolve(1);
        for invalid in [f64::NAN, -0.1, 1.1, f64::INFINITY] {
            let mut bad = parent;
            bad[9] = invalid;
            assert!(tree.set(0, &bad).is_err());
            assert_eq!(tree.resolve(1), before);
        }
        tree.set(0, &[]).unwrap();
        assert_eq!(tree.resolve(1).toon_tint, None);
    }
    #[test]
    fn presentation_inherits_nearest_profile_but_combines_masks_and_ghosts() {
        let mut tree = PresentationTree::new(vec![-1, 0, 1, 0]);
        tree.set(0, &[0., 0xff000000u32 as f64, -1., 1., 0., 1.])
            .unwrap();
        let normal = tree.resolve(2);
        tree.set(1, &[1., 0xffaa00aau32 as f64, 0xaa00aa as f64, 0., 1., 1.])
            .unwrap();
        assert_eq!(tree.resolve(2).outline.unwrap().center, 0xffaa00aa);
        assert!(!tree.resolve(2).outline_visible);
        assert!(tree.resolve(2).ghost);
        assert_eq!(tree.resolve(3), normal);
        tree.set(1, &[]).unwrap();
        assert_eq!(tree.resolve(2), normal);
        tree.set(4, &[-1., 0., -1., 0., 1., 1.]).unwrap();
        assert!(!tree.resolve(3).outline_visible);
        assert!(tree.resolve(3).ghost);
        let before = tree.resolve(2);
        for invalid in [
            vec![1., f64::NAN, -1., 1., 0., 1.],
            vec![2., 0., -1., 1., 0., 1.],
            vec![1., 0., -2., 1., 0., 1.],
            vec![1., 1.5, -1., 1., 0., 1.],
            vec![-1., 0., -1., 2., 0., 1.],
        ] {
            assert!(tree.set(1, &invalid).is_err());
            assert_eq!(tree.resolve(2), before);
        }
        assert!(tree.set(5, &[]).is_err());
        let mut alpha = PresentationTree::new(vec![-1, 0]);
        alpha.set(0, &[-1., 0., -1., 1., 0., 0.5]).unwrap();
        alpha.set(1, &[-1., 0., -1., 1., 0., 0.25]).unwrap();
        assert_eq!(alpha.resolve(1).texture_alpha, 0.125);
        assert!(alpha.set(1, &[-1., 0., -1., 1., 0., f64::NAN]).is_err());
    }
}
