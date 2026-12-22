//! Original ChargerEffect activation and authored source clock/attachment owner.
use super::{AssetAccess, ModelParts};
use openkart_simulation::app_runtime as core;
#[derive(Clone)]
pub(super) struct Charger {
    pub actor: usize,
    pub pose: u32,
    pub source: usize,
    pub parent: usize,
    pub duration: f64,
    pub local: [f64; 16],
    pub mirror: bool,
    pub active: bool,
    pub next: bool,
    pub next_duration: f64,
}
pub(super) fn parse(
    model: &mut ModelParts<'_, impl AssetAccess>,
    values: &[f64],
    actor_nodes: &[usize],
) -> Result<Vec<Charger>, &'static str> {
    let (raw, values) = if values.first() == Some(&-23.) {
        (true, &values[1..])
    } else {
        (false, values)
    };
    let stride = if raw { 23 } else { 22 };
    if values.len() % stride != 0
        || values.len() / stride > 9
        || values.iter().any(|v| !v.is_finite())
    {
        return Err("Charger source layout");
    }
    let mut result = vec![];
    let mut seen = std::collections::BTreeSet::new();
    for row in values.chunks_exact(stride) {
        if row[..5]
            .iter()
            .any(|v| *v < 0. || *v > u32::MAX as f64 || v.fract() != 0.)
            || row[5] < 1.
            || (raw && ![0., 1.].contains(&row[22]))
        {
            return Err("Charger source binding");
        }
        let actor = row[0] as usize;
        let source = row[2] as usize;
        let parent = row[3] as usize;
        let scene = row[4] as u32;
        if actor >= model.instance.actors.len()
            || source >= model.instance.sources.len()
            || parent >= actor_nodes[actor]
            || model.instance.sources[source].retired
            || model.instance.sources[source].scene != scene
            || !seen.insert(source)
        {
            return Err("Charger attachment/resource");
        }
        result.push(Charger {
            actor,
            pose: row[1] as u32,
            source,
            parent,
            duration: row[5],
            local: row[6..22].try_into().unwrap(),
            mirror: raw && row[22] != 0.,
            active: false,
            next: false,
            next_duration: row[5],
        });
    }
    Ok(result)
}
pub(super) fn update_columns(
    columns: &mut crate::race_fx::BoosterColumns<'_>,
    scenes: &mut super::preparation::Scenes<'_, '_, '_>,
    chargers: &mut [Charger],
    time: u32,
) -> Result<(), &'static str> {
    for binding in chargers {
        let actor = scenes.actor(columns.actors[binding.actor])?;
        let active = binding.next && actor.input[41] != 0.;
        columns.sources[binding.source].parent =
            core::matrix_multiply(actor.matrices[binding.parent], binding.local);
        if active != binding.active {
            binding.active = active;
            super::source_command_columns(
                columns.sources,
                columns.geometries,
                columns.materials,
                columns.animations,
                columns.controllers,
                columns.morphs,
                scenes,
                binding.source,
                if active { 1 } else { 3 },
                time,
                if active {
                    core::number_word(binding.next_duration) as f64
                } else {
                    0.
                },
            )?;
        }
        columns.sources[binding.source].visible = active;
    }
    Ok(())
}
// Optimization note (charger-scene-activation): use original per-source clock policy,
// exact configured duration and actor attachment affine order. Clock fusion and
// GPU procedural PRS are NOT_MEASURED; require edge/pause/reset/wrap and images.

pub(super) fn configure_resources(
    model: &mut super::ModelMut<'_>,
    chargers: &[Charger],
) -> Result<(), &'static str> {
    let mut ids = std::collections::BTreeSet::new();
    for charger in chargers.iter().filter(|c| c.mirror) {
        for draw in model
            .instance
            .draws
            .iter()
            .filter(|draw| draw.source.scene() == Some(charger.source))
        {
            let texture = model.instance.materials[draw.material].values[0];
            if texture >= 0. {
                ids.insert(texture as usize);
            }
        }
    }
    let variants = super::derive_textures(model, &ids, |texture| {
        if texture.borrowed_target.is_some()
            || texture.layout.len() < 4
            || texture.layout[0] != 0
            || texture.layout[3] != 1
            || texture.data.len() != texture.layout[1] as usize * texture.layout[2] as usize * 4
        {
            return Err("Charger mirror requires authored RGBA PNG");
        }
        let width = texture.layout[1] as usize;
        let height = texture.layout[2] as usize;
        for row in 0..height {
            for left in 0..width / 2 {
                let a = (row * width + left) * 4;
                let b = (row * width + (width - 1 - left)) * 4;
                for channel in 0..4 {
                    texture.data.swap(a + channel, b + channel);
                }
            }
        }
        Ok(())
    })?;
    for charger in chargers {
        for (index, draw) in model
            .instance
            .draws
            .iter_mut()
            .enumerate()
            .filter(|(_, d)| d.source.scene() == Some(charger.source))
        {
            let texture = model.instance.materials[draw.material].values[0];
            model.instance.presentation_materials.set_override(
                index,
                crate::presentation_materials::MaterialOverride {
                    texture: if charger.mirror && texture >= 0. {
                        variants.get(&(texture as usize)).copied()
                    } else {
                        None
                    },
                    depth_write: draw.transparent.then_some(false),
                    ..Default::default()
                },
            );
            draw.bias = -1000.;
            draw.key_offset = -0.01;
        }
        model.instance.sources[charger.source].visible = false;
    }
    Ok(())
}
// Optimization note (charger-cold-mirror): mirror authored PNGs once before GPU
// resource creation into draw-local variants; shared immutable views avoid a host byte loop. UV remap
// would affect filter/repeat boundaries; NOT_MEASURED, retain independent pixels.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_scene::{
        Draw, Material, SceneAssets, SceneInstance, Source, Texture, ViewPacket,
    };
    fn source() -> Source {
        Source {
            bank: None,
            track_projection: None,
            scene: 1,
            retired: false,
            visible: true,
            sample_hidden: false,
            sample_hidden_callbacks: false,
            placement_started_at: None,
            item_camera: None,
            frozen_publication: false,
            graphics_auto: true,
            parent: super::super::ident(),
            parent_inverse: Default::default(),
            parents: vec![-1],
            enabled: vec![1.],
            visibility: vec![-1],
            sky: false,
            ranges: vec![[0., 0.]],
            sprite_world: None,
        }
    }
    fn draw(source: usize) -> Draw {
        Draw {
            source: crate::world_scene::DrawSource::Scene(source),
            node: 0,
            geometry: 0,
            material: 0,
            first: 0,
            count: 3,
            bias: 7.,
            key_offset: 0.,
            sort_node: 0,
            transparent: true,
            phase: 0,
            display_space_effect: false,
            hud_marker: None,
        }
    }
    fn charger(source: usize, mirror: bool) -> Charger {
        Charger {
            actor: 0,
            pose: 0,
            source,
            parent: 0,
            duration: 500.,
            local: super::super::ident(),
            mirror,
            active: false,
            next: false,
            next_duration: 500.,
        }
    }
    #[test]
    fn shared_resources_fork_per_consumer_and_survive_authored_updates() {
        let pixels = vec![1, 2, 3, 255, 9, 8, 7, 255, 4, 5, 6, 255];
        let canonical = std::sync::Arc::new(Texture {
            borrowed_target: None,
            layout: vec![0, 3, 1, 1, 1001, 1001, 1003, 1003, 1, 0, 3, 1, 12],
            data: pixels.clone(),
        });
        let mut assets = SceneAssets::default();
        assets.textures.push(canonical.clone());
        let mut instance = SceneInstance::default();
        instance.sources = vec![source(), source(), source()];
        instance.draws = vec![draw(0), draw(1), draw(2)].into();
        let mut values = [0.; 32];
        values[0] = 0.;
        values[24] = 1.;
        values[26] = 1.;
        values[7] = 1.;
        values[8] = 1.;
        instance.materials = vec![Material {
            values,
            coating: None,
        }]
        .into();
        let mut view = ViewPacket::default();
        let mut model = super::super::ModelParts {
            session: 1,
            assets: &mut assets,
            instance: &mut instance,
            view: &mut view,
        };
        configure_resources(&mut model, &[charger(0, true), charger(1, false)]).unwrap();
        assert_eq!(
            model.assets.textures.len(),
            2,
            "one variant per source identity, not per draw"
        );
        assert_eq!(canonical.data, pixels);
        assert_eq!(
            model.texture(0).unwrap().data,
            pixels,
            "unrelated source retains pixels"
        );
        assert_eq!(
            model.texture(1).unwrap().data,
            vec![4, 5, 6, 255, 9, 8, 7, 255, 1, 2, 3, 255]
        );
        assert_eq!(
            model.view.resource_generation, 1,
            "new GPU resource topology is published"
        );
        let state = crate::presentation_state::NodePresentation {
            ghost: true,
            texture_alpha: 0.5,
            ..Default::default()
        };
        for alpha in [0.3, 0.7, 1.] {
            model
                .instance
                .presentation_materials
                .restore(&mut model.instance.draws);
            // A shared authored controller rewrites the base on every update.
            model.instance.materials[0].values[7] = alpha;
            model.instance.materials[0].values[24] = 1.;
            for i in 0..3 {
                model.instance.presentation_materials.apply(
                    &mut model.instance.materials,
                    &mut model.instance.draws,
                    i,
                    if i == 0 { state } else { Default::default() },
                );
            }
            let materials = &model.instance.materials;
            let a = &materials[model.instance.draws[0].material].values;
            let b = &materials[model.instance.draws[1].material].values;
            let c = &materials[model.instance.draws[2].material].values;
            assert_eq!((a[0], b[0], c[0]), (1., 0., 0.));
            assert_eq!((a[24], b[24], c[24]), (0., 0., 1.));
            assert_eq!(a[7], crate::actor_math::f(alpha * 0.5));
            assert_eq!(b[7], alpha);
            assert_eq!(c[7], alpha);
            assert_eq!(a[29], 0.6796875);
            assert_eq!(c[29], 0.);
            assert_eq!(
                model.instance.materials.len(),
                3,
                "lease count stays bounded across animation"
            );
        }
    }
    #[test]
    fn rejected_variant_batch_leaves_resources_and_draws_untouched() {
        let mut assets = SceneAssets::default();
        assets.textures.push(std::sync::Arc::new(Texture {
            borrowed_target: None,
            layout: vec![0, 1, 1, 1, 1001, 1001, 1003, 1003, 1, 0, 1, 1, 4],
            data: vec![1, 2, 3, 255],
        }));
        let mut instance = SceneInstance::default();
        let mut view = ViewPacket::default();
        let mut model = super::super::ModelParts {
            session: 1,
            assets: &mut assets,
            instance: &mut instance,
            view: &mut view,
        };
        let ids = [0, 99].into_iter().collect();
        assert!(super::super::derive_textures(&mut model, &ids, |t| {
            t.data[0] = 9;
            Ok(())
        })
        .is_err());
        assert_eq!(model.assets.textures.len(), 1);
        assert_eq!(model.texture(0).unwrap().data[0], 1);
        assert_eq!(model.view.resource_generation, 0);
    }
}
