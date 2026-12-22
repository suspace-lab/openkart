//! Preview bindings borrow the existing booster timeline and ProcessFX tail.
//! Explicit API calls own activation; a frame never manufactures a preview use.
use super::*;
use serde::Deserialize;
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    node: usize,
    geometry: usize,
    draw: usize,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tail {
    owner: u32,
    root: usize,
    records: Vec<Record>,
    #[serde(skip)]
    queue: Vec<f64>,
    #[serde(skip)]
    binding: Option<crate::process_fx::SharedTail>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    actor: usize,
    booster: Vec<f64>,
    garage: bool,
    tail: Option<Tail>,
}
pub(super) struct PreviewFx {
    actor: usize,
    timeline: crate::race_fx::BoosterTimeline,
    garage: bool,
    tail: Option<Tail>,
}
pub fn preview_fx(world: &mut World, view: u32, text: &str) -> Result<(), RuntimeError> {
    if text.len() > 262144 {
        return Err(error("Preview FX binding budget"));
    }
    let mut cfg: Config =
        serde_json::from_str(text).map_err(|_| error("Preview FX bindings JSON"))?;

    let model =
        crate::world_scene::get_model(world, view).ok_or_else(|| error("Stale preview FX view"))?;
    simulation::validate(world, model.session)?;
    if model.view.sealed
        || model.instance.preview_fx.is_some()
        || model.instance.race_enabled
        || model.instance.participants.is_some()
        || cfg.actor >= model.instance.actors.len()
    {
        return Err(error("Preview FX actor/phase binding"));
    }
    let timeline = crate::race_fx::BoosterTimeline::read(
        &model,
        cfg.actor,
        &cfg.booster,
        super::actor(world, view, cfg.actor)?.matrices.len(),
    )
    .map_err(error)?;
    let mut sources = std::collections::BTreeSet::new();
    for row in cfg.booster.chunks_exact(21) {
        if !sources.insert(row[0] as usize)
            || row[4] as u32 & 4 != 0
            || model.instance.sources[row[0] as usize].sky
        {
            return Err(error("Preview booster source/family binding"));
        }
    }
    if let Some(tail) = &mut cfg.tail {
        crate::process_fx::validate_kind(world, tail.owner, "tail-lamp")?;
        tail.binding = Some(crate::process_fx::tail_owner(world, tail.owner)?);
        if tail.root >= super::actor(world, view, cfg.actor)?.matrices.len()
            || tail.records.is_empty()
            || tail.records.len() > 32
            || crate::process_fx::tail_stats(world, tail.owner)?[0] != tail.records.len() as f64
        {
            return Err(error("Preview tail topology"));
        }
        let mut draws = std::collections::BTreeSet::new();
        for record in &mut tail.records {
            if record.node >= super::actor(world, view, cfg.actor)?.matrices.len()
                || record.geometry >= model.instance.geometries.len()
            {
                return Err(error("Preview tail attachment/geometry"));
            }
            record.draw =
                draw_binding(&model, record.draw as f64, record.geometry).map_err(error)?;
            if !draws.insert(record.draw)
                || model.instance.materials[model.instance.draws[record.draw].material].values[26]
                    != 6.
            {
                return Err(error("Preview tail draw/material"));
            }
        }
    }

    let model = crate::world_scene::get_native_model_mut(world, view).unwrap();
    for source in timeline.sources() {
        model.instance.sources[source].visible = false;
    }
    if let Some(tail) = &cfg.tail {
        for record in &tail.records {
            model.instance.geometries[record.geometry].dynamic = true;
            model.instance.draws[record.draw].count = 0;
        }
    }
    model.instance.preview_fx = Some(PreviewFx {
        actor: cfg.actor,
        timeline,
        garage: cfg.garage,
        tail: cfg.tail,
    });
    Ok(())
}
fn clock(values: &[f64], len: usize) -> Result<u32, &'static str> {
    if values.len() != len
        || values.iter().any(|v| !v.is_finite())
        || values[len - 1] < 0.
        || values[len - 1] > u32::MAX as f64
    {
        return Err("Preview FX command layout/time");
    }
    Ok(core::number_word(values[len - 1]))
}
pub fn preview_fx_command(
    world: &mut World,
    view: u32,
    op: u32,
    values: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    let session = crate::world_scene::get_model(world, view)
        .ok_or_else(|| error("Stale preview FX view"))?
        .session;
    simulation::validate(world, session)?;
    super::preparation::run(world, view, |model, scenes| {
        command_columns(model.instance, scenes, op, values)
    })
    .map_err(error)
}
// Borrow the preview and effect columns side by side. Errors preserve the
// original partially advanced timeline and never unbind its authoritative Fx.
fn command_columns(
    instance: &mut SceneInstance,
    scenes: &mut super::preparation::Scenes<'_, '_, '_>,
    op: u32,
    values: &[f64],
) -> Result<Vec<f64>, &'static str> {
    let SceneInstance {
        preview_fx,
        actors,
        race_head_effect,
        sources,
        geometries,
        materials,
        animations,
        controllers,
        morphs,
        draws,
        ..
    } = instance;
    let fx = preview_fx.as_mut().ok_or("Preview FX not bound")?;
    let mut columns = crate::race_fx::BoosterColumns {
        actors,
        head_effect: *race_head_effect,
        sources,
        geometries,
        materials,
        animations,
        controllers,
        morphs,
    };
    match op {
        0 => {
            let time = clock(values, 5)?;
            if values[..2]
                .iter()
                .any(|v| *v < 0. || v.fract() != 0. || *v > u32::MAX as f64)
                || values[2..4].iter().any(|v| ![0., 1.].contains(v))
            {
                return Err("Preview booster state/mode");
            }
            let entered = fx.timeline.preview_state_columns(
                &mut columns,
                scenes,
                time,
                values[0] as u32,
                values[1] as u32,
                values[3] != 0.,
                values[2] != 0.,
                fx.garage,
            )?;
            Ok(vec![entered as u8 as f64])
        }
        1 => {
            let time = clock(values, 1)?;
            fx.timeline
                .preview_reset_columns(&mut columns, scenes, time, false)?;
            Ok(vec![])
        }
        2 => {
            let time = clock(values, 1)?;
            if fx.garage {
                fx.timeline
                    .preview_reset_columns(&mut columns, scenes, time, true)?;
            }
            Ok(vec![])
        }
        3 => {
            let time = clock(values, 1)?;
            fx.timeline
                .preview_columns(&mut columns, scenes, time, fx.garage)?;
            Ok(vec![])
        }
        4 => {
            clock(values, 1)?;
            let tail = fx.tail.as_mut().ok_or("Preview tail not bound")?;
            if tail.queue.len() >= 256 {
                return Err("Preview tail update queue budget");
            }
            tail.queue.push(values[0]);
            Ok(vec![])
        }
        5 => {
            if !values.is_empty() {
                return Err("Preview booster status layout");
            }
            Ok(fx.timeline.preview_status(fx.garage))
        }
        6 => {
            if !values.is_empty() {
                return Err("Preview tail cache reset layout");
            }
            if let Some(tail) = &mut fx.tail {
                tail.queue.clear();
                for record in &tail.records {
                    draws[record.draw].count = 0;
                }
            }
            Ok(vec![])
        }
        _ => Err("Unknown preview FX command"),
    }
}
pub(super) fn after_actors(
    model: &mut ModelParts<'_, impl AssetAccess>,
    scenes: &mut super::preparation::Scenes<'_, '_, '_>,
    time: u32,
) -> Result<(), &'static str> {
    let SceneInstance {
        preview_fx,
        actors,
        race_head_effect,
        sources,
        geometries,
        materials,
        animations,
        controllers,
        morphs,
        ..
    } = model.instance;
    let Some(fx) = preview_fx.as_mut() else {
        return Ok(());
    };
    let mut columns = crate::race_fx::BoosterColumns {
        actors,
        head_effect: *race_head_effect,
        sources,
        geometries,
        materials,
        animations,
        controllers,
        morphs,
    };
    fx.timeline
        .preview_columns(&mut columns, scenes, time, fx.garage)
}
pub(super) fn prepare(
    model: &mut ModelFrame<'_>,
    scenes: &mut super::preparation::Scenes<'_, '_, '_>,
    camera: &ViewCamera,
) -> Result<(), RuntimeError> {
    let SceneInstance {
        preview_fx,
        actors,
        geometries,
        draws: draw_rows,
        ..
    } = model.instance;
    let Some(fx) = preview_fx.as_mut() else {
        return Ok(());
    };
    let result = (|| {
        let Some(tail) = fx.tail.as_mut() else {
            return Ok(());
        };
        let actor = scenes.actor(actors[fx.actor]).map_err(error)?;
        let attachments = tail
            .records
            .iter()
            .map(|record| actor.matrices[record.node])
            .collect::<Vec<_>>();
        let mut draws = vec![];
        for time in std::mem::take(&mut tail.queue) {
            draws = tail
                .binding
                .as_ref()
                .ok_or_else(|| error("Preview tail lease missing"))?
                .lock()
                .map_err(|_| error("Tail owner poisoned"))?
                .frame(
                    time,
                    1.,
                    &actor.matrices[tail.root],
                    &attachments,
                    camera.world[12..15].try_into().unwrap(),
                )?;
        }
        if draws.is_empty() {
            draws = tail
                .binding
                .as_ref()
                .ok_or_else(|| error("Preview tail lease missing"))?
                .lock()
                .map_err(|_| error("Tail owner poisoned"))?
                .snapshot();
        }
        if draws.len() != tail.records.len() {
            return Err(error("Preview tail strip count"));
        }
        for (record, draw) in tail.records.iter().zip(draws) {
            super::effects_owner::publish_columns(
                geometries,
                draw_rows,
                (record.geometry, record.draw),
                draw,
            )?;
        }
        Ok(())
    })();
    result
}
// Optimization note (preview-fx-consumer): explicit semantic updates retain the shared
// Timeline and Tail owners and original reset/activation clocks. Batched queues
// and cached parent bindings are NOT_MEASURED; require inactive/explicit API,
// dual-family edges, garage, errors, release and independent CPU/GPU A/B.

pub(super) fn sources(model: &impl ModelRead) -> std::collections::BTreeSet<usize> {
    let model = model.read();
    let mut sources = std::collections::BTreeSet::new();
    if let Some(fx) = &model.instance.preview_fx {
        sources.extend(fx.timeline.sources());
        if let Some(tail) = &fx.tail {
            sources.extend(tail.records.iter().map(|record| {
                model.instance.draws[record.draw]
                    .source
                    .ordinal(model.instance.sources.len())
            }));
        }
    }
    sources
}

#[cfg(test)]
pub(crate) mod resident_command_tests {
    use super::*;
    pub(crate) fn source() -> Source {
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
    fn command(app: &mut World, op: u32, values: &[f64]) -> Result<Vec<f64>, &'static str> {
        super::super::preparation::run(app, 7, |model, scenes| {
            command_columns(model.instance, scenes, op, values)
        })
    }
    #[test]
    fn resident_preview_commands_preserve_partial_state_tail_queue_and_reset_order() {
        let mut app = World::new();
        core::in_world(&mut app, core::prepare);
        let assets = SceneAssets::default();
        let packet = ViewPacket::default();
        let mut instance = SceneInstance {
            actors: vec![Entity::PLACEHOLDER],
            sources: vec![source()],
            draws: vec![Draw {
                source: crate::world_scene::DrawSource::Scene(0),
                node: 0,
                geometry: 0,
                material: 0,
                first: 0,
                count: 6,
                bias: 0.,
                key_offset: 0.,
                sort_node: 0,
                transparent: false,
                phase: 0,
                display_space_effect: false,
                hud_marker: None,
            }]
            .into(),
            ..Default::default()
        };
        let mut rows = vec![0., 1., 0., 0., 0.];
        rows.extend(ident());
        let timeline = crate::race_fx::BoosterTimeline::read(
            &ModelRef {
                session: 1,
                assets: &assets,
                instance: &instance,
                view: &packet,
            },
            0,
            &rows,
            1,
        )
        .unwrap();
        instance.preview_fx = Some(PreviewFx {
            actor: 0,
            timeline,
            garage: false,
            tail: Some(Tail {
                owner: 0,
                root: 0,
                records: vec![Record {
                    node: 0,
                    geometry: 0,
                    draw: 0,
                }],
                queue: vec![],
                binding: None,
            }),
        });
        let entity = app
            .spawn((Model { session: 1 }, assets, instance, packet))
            .id();
        app.init_resource::<Handles>();
        app.resource_mut::<Handles>().models.insert(7, entity);
        let pointer = app.get::<SceneInstance>(entity).unwrap().sources.as_ptr();
        assert_eq!(
            command(&mut app, 0, &[10., 3., 0., 0., 100.]),
            Err("Stale actor")
        );
        let status = command(&mut app, 5, &[]).unwrap();
        assert_eq!(&status[..5], &[10., 3., 0., 0., 2.]);
        assert!(app
            .get::<SceneInstance>(entity)
            .unwrap()
            .preview_fx
            .is_some());
        assert_eq!(command(&mut app, 3, &[101.]), Err("Stale actor"));
        assert_eq!(command(&mut app, 5, &[]).unwrap(), status);
        assert!(command(&mut app, 1, &[102.]).is_err());
        assert_eq!(command(&mut app, 5, &[]).unwrap(), status);
        // A non-garage restart retains the prior state, as in the source API.
        command(&mut app, 2, &[103.]).unwrap();
        assert_eq!(command(&mut app, 5, &[]).unwrap(), status);
        command(&mut app, 4, &[104.]).unwrap();
        command(&mut app, 4, &[103.]).unwrap();
        assert_eq!(
            app.get::<SceneInstance>(entity)
                .unwrap()
                .preview_fx
                .as_ref()
                .unwrap()
                .tail
                .as_ref()
                .unwrap()
                .queue,
            vec![104., 103.]
        );
        assert_eq!(
            command(&mut app, 6, &[1.]),
            Err("Preview tail cache reset layout")
        );
        command(&mut app, 6, &[]).unwrap();
        let instance = app.get::<SceneInstance>(entity).unwrap();
        assert!(instance
            .preview_fx
            .as_ref()
            .unwrap()
            .tail
            .as_ref()
            .unwrap()
            .queue
            .is_empty());
        assert_eq!(instance.draws[0].count, 0);
        assert_eq!(instance.sources.as_ptr(), pointer);
    }
}
