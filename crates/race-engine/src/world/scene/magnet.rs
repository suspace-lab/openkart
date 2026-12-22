//! Same-App magnet placement and original crosshair overlay draw consumers.
use super::*;
pub(super) struct Magnet {
    owner: u32,
    models: Vec<(String, usize)>,
}
pub(super) struct Overlay {
    owner: u32,
    sprites: Vec<(usize, usize)>,
}
pub fn magnet_sources(
    world: &mut World,
    view: u32,
    owner: u32,
    text: &str,
) -> Result<(), RuntimeError> {
    if text.len() > 16384 {
        return Err(error("Magnet source binding budget"));
    }
    let rows: Vec<(String, usize)> =
        serde_json::from_str(text).map_err(|_| error("Magnet source bindings JSON"))?;
    if rows.is_empty()
        || rows.len() > 128
        || crate::race_modes::magnet_visual_placements(world, owner).is_none()
    {
        return Err(error("Magnet source owner/count"));
    }
    let model = crate::world_scene::get_model(world, view)
        .ok_or_else(|| error("Stale magnet source view"))?;
    simulation::validate(world, model.session)?;
    if model.view.sealed || model.instance.magnet.is_some() {
        return Err(error("Magnet sources sealed"));
    }
    let mut ids = std::collections::BTreeSet::new();
    let mut sources = std::collections::BTreeSet::new();
    for (id, source) in &rows {
        if id.is_empty()
            || id.len() > 256
            || *source >= model.instance.sources.len()
            || model.instance.sources[*source].sky
            || !ids.insert(id)
            || !sources.insert(*source)
        {
            return Err(error("Magnet source identity/topology"));
        }
    }
    let model = crate::world_scene::get_native_model_mut(world, view).unwrap();
    for (_, source) in &rows {
        model.instance.sources[*source].visible = false;
    }
    model.instance.magnet = Some(Magnet {
        owner,
        models: rows,
    });
    Ok(())
}
pub fn magnet_overlay(
    world: &mut World,
    view: u32,
    owner: u32,
    bindings: &[u32],
) -> Result<(), RuntimeError> {
    if bindings.len() != 15 || crate::race_modes::magnet_visual_placements(world, owner).is_none() {
        return Err(error("Magnet overlay owner/bindings"));
    }
    let model = crate::world_scene::get_model(world, view)
        .ok_or_else(|| error("Stale magnet overlay view"))?;
    simulation::validate(world, model.session)?;
    if model.view.sealed || model.instance.magnet_overlay.is_some() {
        return Err(error("Magnet overlay sealed"));
    }
    let mut sprites = vec![];
    let mut sources = std::collections::BTreeSet::new();
    let mut draws = std::collections::BTreeSet::new();
    for row in bindings.chunks_exact(5) {
        let (source, geometry) = (row[0] as usize, row[1] as usize);
        let draw = draw_binding(&model, row[2] as f64, geometry).map_err(error)?;
        if source >= model.instance.sources.len()
            || model.instance.draws[draw].source.scene() != Some(source)
            || model.instance.materials[model.instance.draws[draw].material].values[26] != 5.
            || row[3] == 0
            || row[4] == 0
            || row[3] > 4096
            || row[4] > 4096
            || !sources.insert(source)
            || !draws.insert(draw)
        {
            return Err(error("Magnet crosshair sprite identity"));
        }
        sprites.push((source, draw));
    }
    let model = crate::world_scene::get_native_model_mut(world, view).unwrap();
    model.instance.role = model.instance.role.as_hud_scene();
    for &(_, draw) in &sprites {
        model.instance.draws[draw].count = 0;
    }
    model.instance.magnet_overlay = Some(Overlay { owner, sprites });
    Ok(())
}
/// The scheduled magnet stage writes only the actual source instance. Its
/// model identity, immutable assets, mode placements and view packet are read.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct MagnetPreparation<'w, 's> {
    index: Res<'w, Handles>,
    models: Query<
        'w,
        's,
        (
            &'static Model,
            &'static SceneAssets,
            &'static mut SceneInstance,
            &'static ViewPacket,
        ),
    >,
    modes: crate::race_modes::ModeReadParams<'w>,
    publications: ResMut<'w, crate::gpu_publication::Queue>,
}
impl MagnetPreparation<'_, '_> {
    pub(crate) fn prepare(&mut self, view: u32) -> Result<(), RuntimeError> {
        self.prepare_kernel(view).map_err(error)
    }
    fn prepare_kernel(&mut self, view: u32) -> Result<(), &'static str> {
        let entity = *self.index.models.get(&view).ok_or("Stale map")?;
        let (identity, assets, mut instance, packet) =
            self.models.get_mut(entity).map_err(|_| "Stale map")?;
        let Some(magnet) = &instance.magnet else {
            return Ok(());
        };
        let rows = self
            .modes
            .magnet_visual_placements(magnet.owner)
            .ok_or("Stale magnet placement owner")?;
        // Preserve the source native_model_mut publication edge, including a
        // roster rejection after owner lookup but before any source writes.
        self.publications.mark(
            entity,
            ModelRef {
                session: identity.session,
                assets,
                instance: &instance,
                view: packet,
            }
            .preparation_domains(),
        );
        apply_sources(&mut instance, rows)
    }
}
fn apply_sources(
    instance: &mut SceneInstance,
    rows: Vec<(String, [f64; 16], bool)>,
) -> Result<(), &'static str> {
    let magnet = instance.magnet.as_ref().unwrap();
    if rows.len() != magnet.models.len()
        || !rows
            .iter()
            .zip(&magnet.models)
            .all(|((id, _, _), (bound, _))| id == bound)
    {
        return Err("Magnet model roster changed after binding");
    }
    for ((_, matrix, visible), (_, source)) in rows.into_iter().zip(&magnet.models) {
        instance.sources[*source].visible = visible && matrix.iter().all(|v| v.is_finite());
        if instance.sources[*source].visible {
            instance.sources[*source].parent = matrix;
        }
    }
    Ok(())
}
pub fn magnet_prepare(world: &mut World, view: u32, time: f64) -> Result<(), RuntimeError> {
    let model = crate::world_scene::get_model(world, view)
        .ok_or_else(|| error("Stale magnet overlay view"))?;
    simulation::validate(world, model.session)?;
    let overlay = model
        .instance
        .magnet_overlay
        .as_ref()
        .ok_or_else(|| error("Magnet overlay not bound"))?;
    let state = crate::race_modes::magnet_visual_overlay(world, overlay.owner);
    let model = crate::world_scene::get_native_model_mut(world, view).unwrap();
    clear_overlay(model.instance);
    let Some((projection, sprite)) = state else {
        return Ok(());
    };
    if let Some(sprite) = sprite {
        apply_sprite(model.instance, sprite);
    }
    let mut camera = [0.; 53];
    camera[..16].copy_from_slice(&projection);
    camera[16..32].copy_from_slice(&ident());
    camera[32..48].copy_from_slice(&ident());
    camera[48..52].copy_from_slice(&[1., 1., 0.1, 2000.]);
    super::frame(world, view, time, &camera)
}
fn clear_overlay(instance: &mut SceneInstance) {
    for &(_, draw) in &instance.magnet_overlay.as_ref().unwrap().sprites {
        instance.draws[draw].count = 0;
    }
}
fn apply_sprite(instance: &mut SceneInstance, sprite: crate::race_modes::CrosshairSprite) {
    if !sprite.position.iter().all(|v| v.is_finite()) {
        return;
    }
    let (source, draw) = instance.magnet_overlay.as_ref().unwrap().sprites[sprite.index];
    let mut matrix = ident();
    matrix[0] = sprite.size;
    matrix[5] = sprite.size;
    matrix[12..15].copy_from_slice(&sprite.position);
    instance.sources[source].sprite_world = Some(super::SpriteWorld::Fixed(matrix));
    instance.draws[draw].count = 6;
    let material = instance.draws[draw].material;
    instance.materials[material].values[28] = sprite.rotation;
}
// Optimization note (magnet-draw-batching): cold immutable source IDs and sprite image
// dimensions bind the existing visual owner directly. Model merging/indirect
// sprite batches are NOT_MEASURED; preserve clip boundaries, hidden/nonfinite
// projection, reset, placement, material identity and independent images/A/B.

#[cfg(test)]
mod typed_tests {
    use super::*;
    use bevy::ecs::system::SystemState;
    fn source() -> Source {
        Source {
            bank: None,
            track_projection: None,
            scene: 0,
            retired: false,
            visible: true,
            sample_hidden: false,
            sample_hidden_callbacks: false,
            placement_started_at: None,
            item_camera: None,
            frozen_publication: false,
            graphics_auto: true,
            parent: ident(),
            parent_inverse: Default::default(),
            parents: vec![-1],
            enabled: vec![1.],
            visibility: vec![-1],
            sky: false,
            ranges: vec![[0., 0.]],
            sprite_world: None,
        }
    }
    #[test]
    fn crosshair_frame_writes_sprite_scale_center_and_shader_rotation() {
        let mut instance = SceneInstance {
            sources: vec![source(), source(), source()],
            draws: (0..3)
                .map(|index| Draw {
                    source: crate::world_scene::DrawSource::Scene(index),
                    node: 0,
                    geometry: index,
                    material: index,
                    first: 0,
                    count: 6,
                    bias: 0.,
                    key_offset: 0.,
                    sort_node: 0,
                    transparent: true,
                    phase: 0,
                    display_space_effect: false,
                    hud_marker: None,
                })
                .collect::<Vec<_>>()
                .into(),
            materials: vec![
                Material {
                    values: [0.; 32],
                    coating: None
                };
                4
            ]
            .into(),
            magnet_overlay: Some(Overlay {
                owner: 1,
                sprites: vec![(0, 0), (1, 1), (2, 2)],
            }),
            ..Default::default()
        };
        for (index, size) in [256., 217.5, 96.].into_iter().enumerate() {
            clear_overlay(&mut instance);
            apply_sprite(
                &mut instance,
                crate::race_modes::CrosshairSprite {
                    index,
                    size,
                    position: [23., -45., 0.],
                    rotation: -0.125,
                },
            );
            assert_eq!(
                instance.draws.iter().filter(|draw| draw.count == 6).count(),
                1
            );
            assert_eq!(instance.draws[index].count, 6);
            let Some(SpriteWorld::Fixed(matrix)) = instance.sources[index].sprite_world else {
                panic!("missing crosshair world matrix");
            };
            assert_eq!([matrix[0], matrix[5]], [size, size]);
            assert_eq!(&matrix[12..15], &[23., -45., 0.]);
            assert_eq!(instance.materials[index].values[28], -0.125);
            assert_eq!(instance.materials[3].values[28], 0.);
        }
    }

    #[test]
    fn magnet_stage_uses_resident_sources_and_preserves_nonfinite_and_roster_error_order() {
        let mut app = World::new();
        let owner =
            crate::race_modes::create(&mut app, "magnet-presentation", r#"{"localId":"local"}"#)
                .unwrap();
        crate::race_modes::invoke(
            &mut app,
            owner,
            &serde_json::json!({"op":"models","ids":["a","b"]}),
        )
        .unwrap();
        crate::race_modes::invoke(&mut app,owner,&serde_json::json!({"op":"beam","id":"a","visible":true,"from":{"position":{"x":1.,"y":2.,"z":3.},"right":{"x":1.,"y":0.,"z":0.}},"to":{"position":{"x":1.,"y":5.,"z":3.}}})).unwrap();
        let matrix = crate::race_modes::magnet_visual_placements(&app, owner).unwrap()[0].1;
        let entity = app
            .spawn((
                Model { session: 1 },
                SceneAssets::default(),
                SceneInstance {
                    sources: vec![source(), source()],
                    magnet: Some(Magnet {
                        owner,
                        models: vec![("a".into(), 0), ("b".into(), 1)],
                    }),
                    ..Default::default()
                },
                ViewPacket::default(),
            ))
            .id();
        app.init_resource::<Handles>();
        app.resource_mut::<Handles>().models.insert(7, entity);
        app.init_resource::<crate::gpu_publication::Queue>();
        let pointer = app.get::<SceneInstance>(entity).unwrap().sources.as_ptr();
        let mut state = SystemState::<MagnetPreparation>::new(&mut app);
        state.get_mut(&mut app).prepare_kernel(7).unwrap();
        let instance = app.get::<SceneInstance>(entity).unwrap();
        assert_eq!(instance.sources.as_ptr(), pointer);
        assert!(instance.sources[0].visible);
        assert!(!instance.sources[1].visible);
        assert_eq!(
            instance.sources[0].parent.map(f64::to_bits),
            matrix.map(f64::to_bits)
        );
        crate::race_modes::invoke(&mut app,owner,&serde_json::json!({"op":"beam","id":"a","visible":true,"from":{"position":{"x":{"$number":"NaN"},"y":2.,"z":3.}},"to":{"position":{"x":1.,"y":5.,"z":3.}}})).unwrap();
        state.get_mut(&mut app).prepare_kernel(7).unwrap();
        let instance = app.get::<SceneInstance>(entity).unwrap();
        assert!(!instance.sources[0].visible);
        assert_eq!(
            instance.sources[0].parent.map(f64::to_bits),
            matrix.map(f64::to_bits)
        );
        crate::race_modes::invoke(
            &mut app,
            owner,
            &serde_json::json!({"op":"models","ids":["b","a"]}),
        )
        .unwrap();
        assert_eq!(
            state.get_mut(&mut app).prepare_kernel(7),
            Err("Magnet model roster changed after binding")
        );
        assert!(app
            .resource::<crate::gpu_publication::Queue>()
            .pending_publication(entity)
            .is_some());
        let instance = app.get::<SceneInstance>(entity).unwrap();
        assert!(!instance.sources[0].visible);
        assert_eq!(instance.sources.as_ptr(), pointer);
    }
}
