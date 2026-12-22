//! Draw-scoped appearance leases. Never mutate shared/animated base materials.
use crate::world_scene::{Draw, Material};
use std::collections::BTreeMap;
/// Persistent, draw-local resource policy, composed after authored animation.
/// A texture here is a separately owned variant, never a mutation of its source.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct MaterialOverride {
    pub alpha: Option<f32>,
    pub texture: Option<usize>,
    pub depth_write: Option<bool>,
}
#[derive(Clone, Copy, PartialEq)]
struct MaterialBinding {
    draw: usize,
    material: usize,
    ghost: bool,
    policy: Option<MaterialOverride>,
}

#[derive(Default, Clone)]
pub struct MaterialOverlays {
    material_leases: BTreeMap<usize, usize>,
    toon_tints: BTreeMap<usize, [f64; 4]>,
    draws: Vec<(usize, usize, bool)>,
    overrides: BTreeMap<usize, MaterialOverride>,
    staged_bindings: Vec<MaterialBinding>,
    published_bindings: Vec<MaterialBinding>,
}
impl MaterialOverlays {
    pub(crate) fn toon_tint(&self, material: usize) -> Option<[f64; 4]> {
        self.toon_tints.get(&material).copied()
    }
    pub(crate) fn set_override(&mut self, draw: usize, policy: MaterialOverride) {
        if policy == MaterialOverride::default() {
            self.overrides.remove(&draw);
        } else {
            self.overrides.insert(draw, policy);
        }
    }
    pub fn restore(&mut self, draws: &mut [Draw]) {
        self.toon_tints.clear();
        self.staged_bindings.clear();
        for (index, material, transparent) in self.draws.drain(..) {
            draws[index].material = material;
            draws[index].transparent = transparent;
        }
    }
    /// The GPU caches draw-to-material leases and their raster/shadow state.
    /// Per-frame tint and alpha values travel through the uniform publication.
    pub(crate) fn publish_bindings(&mut self) -> bool {
        if self.staged_bindings == self.published_bindings {
            return false;
        }
        std::mem::swap(&mut self.staged_bindings, &mut self.published_bindings);
        true
    }

    pub fn apply(
        &mut self,
        materials: &mut Vec<Material>,
        draws: &mut [Draw],
        index: usize,
        state: crate::presentation_state::NodePresentation,
    ) {
        let draw = &mut draws[index];
        let mode = materials[draw.material].values[26];
        let ghost = state.ghost && [1., 7.].contains(&mode);
        let tint = state.toon_tint.filter(|_| [1., 7.].contains(&mode));
        let alpha = if mode == 2. { 1. } else { state.texture_alpha };
        let policy = self.overrides.get(&index).copied();
        if !ghost && alpha == 1. && policy.is_none() && tint.is_none() {
            return;
        }
        let base = draw.material;
        let lease = *self.material_leases.entry(index).or_insert_with(|| {
            materials.push(materials[base].clone());
            materials.len() - 1
        });
        if let Some(tint) = tint {
            self.toon_tints.insert(lease, tint);
        }
        let mut material = materials[base].clone();
        let v = &mut material.values;
        if ghost {
            v[4] = 1.;
            v[5] = 5.;
            v[6] = 0.;
            v[20] = 1.;
            v[21] = 5.;
            v[22] = 6.;
            v[29] = 0.6796875;
        }
        let scalar = policy.and_then(|p| p.alpha);
        if alpha != 1. || scalar.is_some() {
            v[7] = crate::actor_math::f(scalar.map_or(v[7], f64::from) * alpha);
            v[8] = if v[7] == 1. {
                1.
            } else {
                (openkart_simulation::app_runtime::number_word(crate::actor_math::f(v[7] * 255.))
                    & 255) as f64
                    / 255.
            };
        }
        if let Some(policy) = policy {
            if let Some(texture) = policy.texture {
                v[0] = texture as f64;
            }
            if let Some(depth_write) = policy.depth_write {
                v[24] = f64::from(depth_write);
            }
        }
        materials[lease] = material;
        self.draws.push((index, base, draw.transparent));
        draw.material = lease;
        draw.transparent |= ghost;
        self.staged_bindings.push(MaterialBinding {
            draw: index,
            material: base,
            ghost,
            policy,
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn draw() -> Draw {
        Draw {
            source: crate::world_scene::DrawSource::Scene(0),
            node: 0,
            geometry: 0,
            material: 0,
            first: 0,
            count: 3,
            bias: 0.,
            key_offset: 0.,
            sort_node: 0,
            transparent: false,
            phase: 0,
            display_space_effect: false,
            hud_marker: None,
        }
    }
    #[test]
    fn item_alpha_replaces_the_sampled_scalar_only_on_its_own_draw() {
        let mut materials = vec![Material {
            values: [0.; 32],
            coating: None,
        }];
        let mut draws = vec![draw(), draw()];
        let mut overlays = MaterialOverlays::default();
        overlays.set_override(
            1,
            MaterialOverride {
                alpha: Some(0.7),
                ..Default::default()
            },
        );
        for initial in [0.2, 0.9] {
            overlays.restore(&mut draws);
            materials[0].values[7] = initial;
            overlays.apply(&mut materials, &mut draws, 1, Default::default());
            assert_eq!(materials[draws[0].material].values[7], initial);
            assert_eq!(materials[draws[1].material].values[7], f64::from(0.7f32));
            assert_eq!(materials.len(), 2);
        }
    }

    #[test]
    fn sampled_tints_use_independent_leases_and_do_not_modify_authored_materials() {
        let mut base = Material {
            values: [0.; 32],
            coating: None,
        };
        base.values[26] = 1.;
        let mut materials = vec![base];
        let mut draws = vec![draw(), draw()];
        let mut overlays = MaterialOverlays::default();
        overlays.apply(
            &mut materials,
            &mut draws,
            0,
            crate::presentation_state::NodePresentation {
                toon_tint: Some([1., 0.67, 0.08, 0.78]),
                ..Default::default()
            },
        );
        assert_ne!(draws[0].material, draws[1].material);
        assert_eq!(
            overlays.toon_tint(draws[0].material),
            Some([1., 0.67, 0.08, 0.78])
        );
        assert_eq!(overlays.toon_tint(draws[1].material), None);
        assert_eq!(materials[0].values[10], 0.);
        overlays.restore(&mut draws);
        assert_eq!(draws[0].material, 0);
        assert_eq!(overlays.toon_tint(1), None);
        overlays.apply(
            &mut materials,
            &mut draws,
            1,
            crate::presentation_state::NodePresentation {
                toon_tint: Some([0., 0., 1., 0.5]),
                ..Default::default()
            },
        );
        assert_eq!(
            overlays.toon_tint(draws[1].material),
            Some([0., 0., 1., 0.5])
        );
        assert_eq!(draws[0].material, 0);
    }
    #[test]
    fn appearance_is_draw_scoped_reuses_lease_and_preserves_animated_base() {
        let mut material = Material {
            values: [0.; 32],
            coating: None,
        };
        material.values[26] = 1.;
        let mut materials = vec![material];
        let mut draws = vec![draw(), draw()];
        let mut overlays = MaterialOverlays::default();
        overlays.apply(
            &mut materials,
            &mut draws,
            0,
            crate::presentation_state::NodePresentation {
                ghost: true,
                ..Default::default()
            },
        );
        assert_eq!(draws[1].material, 0);
        assert!(!draws[1].transparent);
        assert_eq!(materials[0].values[29], 0.);
        assert_eq!(materials[draws[0].material].values[29], 0.6796875);
        overlays.restore(&mut draws);
        materials[0].values[7] = 0.37;
        overlays.apply(
            &mut materials,
            &mut draws,
            0,
            crate::presentation_state::NodePresentation {
                ghost: true,
                ..Default::default()
            },
        );
        assert_eq!(materials.len(), 2);
        assert_eq!(materials[draws[0].material].values[7], 0.37);
        overlays.restore(&mut draws);
        assert_eq!(draws[0].material, 0);
        assert!(!draws[0].transparent);
        for alpha in [0.5, 0.25, 1.5, 0.] {
            overlays.apply(
                &mut materials,
                &mut draws,
                0,
                crate::presentation_state::NodePresentation {
                    texture_alpha: alpha,
                    ..Default::default()
                },
            );
            let value = materials[draws[0].material].values[7];
            assert_eq!(value, crate::actor_math::f(0.37 * alpha));
            assert_eq!(
                materials[0].values[7], 0.37,
                "base animation remains independently owned"
            );
            overlays.restore(&mut draws);
        }
        assert_eq!(
            materials.len(),
            2,
            "dynamic alpha reuses the same draw lease"
        );
    }
}
