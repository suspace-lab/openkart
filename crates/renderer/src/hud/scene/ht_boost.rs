//! P1243 HT BGP presentation on the existing HUD and scene owners.
//! Source evidence is resources/native/p1243-boost-gauge.json (0x714c70,
//! 0x6a2ea0 and 0x6a2cd0). Only the two mutable quads leave the static pool.
use super::{camera, error, scene, with_scene, Config as HudConfig, Group};
use crate::RuntimeError;
use crate::world_scene;
use bevy::prelude::World;
use serde::Deserialize;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ChargeConfig {
    marker: usize,
    fill: usize,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Config {
    widgets: [u32; 2],
    durations: [u32; 2],
    charges: Vec<ChargeConfig>,
}

struct Charge {
    marker: usize,
    geometry: usize,
    basis: [f64; 9],
}

pub(super) struct Binding {
    charges: Vec<Charge>,
    // Published model selection, derived from ui_widgets after its update.
    // These booleans do not own or advance a second full-animation clock.
    full_draws: [bool; 2],
    // P1616's team HUD assigns each started animation to one overlay renderer.
    overlay_slot: usize,
    last_team_full: Option<u32>,
}

use openkart_race_hud::{ht_charge_pose as charge_pose, HtChargePose as Pose};

fn marker_matrix(basis: [f64; 9], pose: &Pose) -> [f64; 16] {
    let mut matrix = [0.; 16];
    for row in 0..3 {
        for column in 0..3 {
            matrix[column * 4 + row] =
                basis[row * 3 + column] * if column == 1 { pose.height } else { 1. };
        }
    }
    matrix[12..15].copy_from_slice(&pose.position);
    matrix[15] = 1.;
    matrix
}

fn private_quad(
    source: &world_scene::Geometry,
    draw: &world_scene::Draw,
) -> Result<world_scene::Geometry, &'static str> {
    if source.skin.is_some() || source.dynamic || draw.count != 6 {
        return Err("HT charge requires an authored static quad");
    }
    let end = (draw.first as usize)
        .checked_add(draw.count as usize)
        .ok_or("HT charge index range")?;
    let indices = source
        .indices
        .get(draw.first as usize..end)
        .ok_or("HT charge index range")?;
    let distinct: std::collections::BTreeSet<_> = indices.iter().copied().collect();
    let base = *distinct.first().ok_or("HT charge empty indices")? as usize;
    if distinct.len() != 4
        || distinct
            .iter()
            .enumerate()
            .any(|(i, value)| *value as usize != base + i)
    {
        return Err("HT charge requires four contiguous authored vertices");
    }
    let vertices = source
        .vertices
        .get(base * 9..(base + 4) * 9)
        .ok_or("HT charge vertex range")?;
    let normals = source
        .normals
        .get(base * 3..(base + 4) * 3)
        .ok_or("HT charge normal range")?;
    Ok(world_scene::Geometry {
        unculled_indices: None,
        skin: None,
        normals: normals.to_vec().into(),
        dynamic: true,
        vertex_capacity: 4,
        index_capacity: 6,
        vertices: vertices.to_vec().into(),
        indices: indices
            .iter()
            .map(|index| *index - base as u32)
            .collect::<Vec<_>>()
            .into(),
    })
}

fn contains(parents: &[i32], node: usize, ancestor: usize) -> bool {
    let mut current = node as i32;
    while current >= 0 {
        if current as usize == ancestor {
            return true;
        }
        current = parents[current as usize];
    }
    false
}

pub(super) fn bind(world: &mut World, c: &HudConfig) -> Result<Binding, RuntimeError> {
    let config =
        c.ht.as_ref()
            .ok_or_else(|| error("Missing HT HUD configuration"))?;
    if c.views.len() != 3
        || !(1..=2).contains(&config.charges.len())
        || config.widgets[0] == 0
        || config.widgets[1] == 0
        || config.widgets[0] == config.widgets[1]
        || config.durations != [1000, 1000]
    {
        return Err(error("Invalid HT HUD configuration"));
    }
    let nodes: std::collections::BTreeSet<_> = config
        .charges
        .iter()
        .flat_map(|charge| [charge.marker, charge.fill])
        .collect();
    let sources = c
        .views
        .iter()
        .map(|view| scene(world, *view))
        .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
    if nodes.len() != config.charges.len() * 2 || sources.len() != c.views.len() {
        return Err(error("HT HUD requires independent scene and charge owners"));
    }
    if let Some(groups) = world.get_resource::<super::Groups>() {
        for group in groups.0.values() {
            let shared_widget = config.widgets.contains(&group.config.widget)
                || group.config.ht.as_ref().is_some_and(|ht| {
                    ht.widgets
                        .iter()
                        .any(|widget| config.widgets.contains(widget))
                });
            let shared_source = group.config.views.iter().any(|view| {
                world_scene::get_model(world, *view).is_some_and(|model| {
                    model
                        .instance
                        .sources
                        .iter()
                        .any(|source| !source.retired && sources.contains(&source.scene))
                })
            });
            if shared_widget || shared_source {
                return Err(error("HT HUD scene or widget is already owned"));
            }
        }
    }
    // Validate both widgets before detaching any geometry or claiming a view.
    for widget in config.widgets {
        crate::ui_widgets::command(world, 18, &[widget as f64])?;
    }
    let source = scene(world, c.views[0])?;
    let model =
        world_scene::get_model(world, c.views[0]).ok_or_else(|| error("Stale HT HUD view"))?;
    let parents = &model.instance.sources[0].parents;
    let mut plans = vec![];
    for binding in &config.charges {
        if binding.marker >= parents.len()
            || binding.fill >= parents.len()
            || binding.marker == binding.fill
        {
            return Err(error("HT marker or fill binding"));
        }
        let draws = model
            .instance
            .draws
            .iter()
            .enumerate()
            .filter(|(_, draw)| {
                draw.source.scene() == Some(0) && contains(parents, draw.node, binding.fill)
            })
            .collect::<Vec<_>>();
        if draws.len() != 1 || plans.iter().any(|(draw, _, _)| *draw == draws[0].0) {
            return Err(error("HT fill must bind one independent draw"));
        }
        let (draw, value) = draws[0];
        let geometry = model
            .instance
            .geometries
            .get(value.geometry)
            .ok_or_else(|| error("HT charge geometry binding"))?;
        plans.push((
            draw,
            binding.marker,
            private_quad(geometry, value).map_err(error)?,
        ));
    }
    let count = parents.len();
    let bytes: usize = model
        .instance
        .geometries
        .iter()
        .map(|g| (g.vertices.len() + g.indices.len()) * 4)
        .sum();
    if model.instance.geometries.len() + plans.len() > 4096
        || bytes + plans.len() * 42 * 4 > 128 * 1024 * 1024
    {
        return Err(error("HT private geometry budget"));
    }
    let bases = with_scene(world, source, |scene| {
        plans
            .iter()
            .map(|(_, marker, _)| {
                if scene.meta(3 * count + marker, 1, None)?[0] >= 0. {
                    return Err("HT marker already has an authored PRS writer");
                }
                let input = scene.motion(marker * 32 + 3, 9, None)?;
                let basis: [f64; 9] = input.try_into().unwrap();
                if basis.iter().any(|value| !value.is_finite()) {
                    return Err("HT marker basis");
                }
                Ok(basis)
            })
            .collect::<Result<Vec<_>, _>>()
    })?;
    let mut model = world_scene::get_model_mut(world, c.views[0]).unwrap();
    let mut charges = vec![];
    for ((draw, marker, geometry), basis) in plans.into_iter().zip(bases) {
        let geometry = world_scene::geometry_columns(&mut model, geometry).map_err(error)? as usize;
        model.instance.draws[draw].geometry = geometry;
        model.instance.draws[draw].first = 0;
        charges.push(Charge {
            marker,
            geometry,
            basis,
        });
    }
    Ok(Binding {
        charges,
        full_draws: [false; 2],
        overlay_slot: 0,
        last_team_full: None,
    })
}

fn apply_charge(
    world: &mut World,
    view: u32,
    binding: &Binding,
    slot: usize,
    ratio: f64,
) -> Result<(), RuntimeError> {
    let pose = charge_pose(ratio, slot == 1).map_err(|e| error(&e))?;
    let charge = &binding.charges[slot];
    let model = world_scene::get_model(world, view).ok_or_else(|| error("Stale HT HUD view"))?;
    let source = model.instance.sources[0].scene;
    let count = model.instance.sources[0].parents.len();
    let matrix = marker_matrix(charge.basis, &pose);
    // Reuse the scene owner's checked static-pose mutation, including ancestor
    // dirty propagation; no host matrix, geometry mirror or callback is kept.
    let mut values = [0.; 20];
    values[..4].copy_from_slice(&[count as f64, charge.marker as f64, 0., 0.]);
    values[4..].copy_from_slice(&matrix);
    crate::asset_core_scene::access(world, model.session, source, 7, &values)?;
    let model = world_scene::get_model_mut(world, view).unwrap();
    let geometry = &mut model.instance.geometries[charge.geometry];
    for index in [2, 3] {
        geometry.vertices[index * 9] = pose.right as f32;
        geometry.vertices[index * 9 + 3] = pose.u as f32;
    }
    Ok(())
}

pub(super) fn validate_frame(
    time: f64,
    main: f64,
    team: f64,
    team_full_at_ms: f64,
) -> Result<(), &'static str> {
    if !time.is_finite()
        || time < 0.
        || !main.is_finite()
        || !(0. ..=1.).contains(&main)
        || !team.is_finite()
        || !(0. ..=1.).contains(&team)
        || team_full_at_ms != -1.
            && (!team_full_at_ms.is_finite()
                || team_full_at_ms < 0.
                || team_full_at_ms > u32::MAX as f64
                || team_full_at_ms.fract() != 0.)
    {
        return Err("Invalid HT HUD frame");
    }
    Ok(())
}

fn full_ratio(state: &[f64], time: u32, duration: u32, ratio: f64) -> f64 {
    if state[0] == 0. {
        return ratio;
    }
    let anchor = if state[2] < 0. { time } else { state[2] as u32 };
    (1. - time.wrapping_sub(anchor) as f64 / duration as f64).max(0.)
}

pub(super) fn frame(
    world: &mut World,
    g: &mut Group,
    time: f64,
    main: f64,
    team: f64,
    team_full_at_ms: f64,
) -> Result<(), RuntimeError> {
    validate_frame(time, main, team, team_full_at_ms).map_err(error)?;
    let config = g
        .config
        .ht
        .as_ref()
        .ok_or_else(|| error("Missing HT HUD configuration"))?;
    let binding =
        g.ht.as_mut()
            .ok_or_else(|| error("Missing HT HUD binding"))?;
    let tick = openkart_simulation::app_runtime::number_word(time);
    if !g.initialized {
        for view in &g.config.views {
            world_scene::command(world, *view, 0, tick, 0.)?;
        }
        g.initialized = true;
    }
    if binding.charges.len() == 2 && team_full_at_ms >= 0. {
        let event = team_full_at_ms as u32;
        if binding.last_team_full != Some(event) {
            crate::ui_widgets::command(world, 14, &[config.widgets[1] as f64])?;
            binding.last_team_full = Some(event);
        }
    }
    for (slot, ratio) in [main, team]
        .into_iter()
        .take(binding.charges.len())
        .enumerate()
    {
        let widget = config.widgets[slot];
        let before = crate::ui_widgets::command(world, 18, &[widget as f64])?;
        let full_view = g.config.views[slot + 1];
        if before[1] != 0. {
            world_scene::command(world, full_view, 1, tick, 0.)?;
            binding.overlay_slot = slot;
        }
        let ratio = full_ratio(&before, tick, config.durations[slot], ratio);
        let c = camera(
            world,
            full_view,
            time,
            &g.config.cameras[slot + 1],
            &g.projections[slot + 1],
        )?;
        world_scene::frame(world, full_view, time, &c)?;
        let after = crate::ui_widgets::command(world, 15, &[widget as f64, tick as f64])?;
        binding.full_draws[slot] = after[0] != 0.;
        apply_charge(world, g.config.views[0], binding, slot, ratio)?;
    }
    let c = camera(
        world,
        g.config.views[0],
        time,
        &g.config.cameras[0],
        &g.projections[0],
    )?;
    world_scene::frame(world, g.config.views[0], time, &c)?;
    g.snapshot.clear();
    g.snapshot.extend_from_slice(&c);
    g.has_frame = true;
    Ok(())
}

pub(super) fn request(world: &mut World, g: &mut Group, slot: f64) -> Result<(), RuntimeError> {
    let binding =
        g.ht.as_ref()
            .ok_or_else(|| error("Missing HT HUD binding"))?;
    if slot != 0. && slot != 1. || slot as usize >= binding.charges.len() {
        return Err(error("Invalid HT full channel"));
    }
    crate::ui_widgets::command(
        world,
        14,
        &[g.config.ht.as_ref().unwrap().widgets[slot as usize] as f64],
    )?;
    Ok(())
}

pub(super) fn reset(world: &mut World, g: &mut Group) -> Result<(), RuntimeError> {
    let binding =
        g.ht.as_mut()
            .ok_or_else(|| error("Missing HT HUD binding"))?;
    for widget in g.config.ht.as_ref().unwrap().widgets {
        crate::ui_widgets::command(world, 16, &[widget as f64])?;
    }
    for slot in 0..binding.charges.len() {
        apply_charge(world, g.config.views[0], binding, slot, 0.)?;
    }
    binding.full_draws = [false; 2];
    binding.overlay_slot = 0;
    binding.last_team_full = None;
    Ok(())
}

pub(super) fn draws(g: &Group) -> Vec<u32> {
    let binding = g.ht.as_ref().unwrap();
    let views = &g.config.views;
    if binding.charges.len() == 1 {
        return vec![views[usize::from(binding.full_draws[0])], 0];
    }
    let mut draws = vec![views[0], 0];
    let overlay = binding.overlay_slot;
    if binding.full_draws[overlay] {
        draws.extend([views[overlay + 1], 0]);
    }
    draws
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_charge_oracle_preserves_clipping_marker_and_strict_notch() {
        // Frozen pre-migration values from the independently retained P1243
        // instruction/constant evidence, not snapshots produced by this owner.
        for (ratio, team, right, u, position, height) in [
            (0., false, -96., 0.125, [-96., 0., 0.], 0.),
            (0.25, false, -48., 0.3125, [-48., 0., 0.], 1.),
            (0.5, false, 0., 0.5, [0., 0., 0.], 0.800000011920929),
            (1., false, 96., 0.875, [91., 0., 0.], 0.5),
            (0.5, true, 0., 0.5, [0., -2., 0.], 1.),
            (1., true, 96., 0.875, [91., 0., 0.], 0.),
        ] {
            assert_eq!(
                charge_pose(ratio, team).unwrap(),
                Pose {
                    right,
                    u,
                    position,
                    height
                }
            );
        }
        assert_eq!(
            charge_pose(0.3100000023841858, true).unwrap().position[1],
            0.
        );
        assert_eq!(charge_pose(0.32, true).unwrap().position[1], -2.);
        assert_eq!(
            charge_pose(0.6679999828338623, true).unwrap().position[1],
            0.
        );
        for invalid in [-1., 1.01, f64::NAN, f64::INFINITY] {
            assert!(charge_pose(invalid, false).is_err());
        }
    }

    #[test]
    fn marker_keeps_authored_nonidentity_basis_without_host_trs() {
        let pose = charge_pose(0.5, true).unwrap();
        assert_eq!(
            marker_matrix([0., 2., 0., -3., 0., 0., 0., 0., 4.], &pose),
            [0., -3., 0., 0., 2., 0., 0., 0., 0., 0., 4., 0., 0., -2., 0., 1.]
        );
        let pose = charge_pose(0.5, false).unwrap();
        assert_eq!(
            marker_matrix([0., 2., 0., -3., 0., 0., 0., 0., 4.], &pose)[4],
            1.600000023841858
        );
    }

    fn quad() -> (world_scene::Geometry, world_scene::Draw) {
        let mut vertices = vec![23.; 9];
        for position in [
            [-96., -2., 0.],
            [-96., 2., 0.],
            [96., 2., 0.],
            [96., -2., 0.],
        ] {
            vertices.extend(position);
            vertices.extend([0.875, 0.5, 1., 1., 1., 1.]);
        }
        vertices.extend([17.; 9]);
        (
            world_scene::Geometry {
                unculled_indices: None,
                skin: None,
                normals: vec![0.; 18].into(),
                dynamic: false,
                vertex_capacity: 6,
                index_capacity: 12,
                vertices: vertices.into(),
                indices: vec![0, 0, 0, 1, 2, 3, 1, 3, 4, 5, 5, 5].into(),
            },
            world_scene::Draw {
                source: crate::world_scene::DrawSource::Scene(0),
                node: 2,
                geometry: 0,
                material: 0,
                first: 3,
                count: 6,
                bias: 0.,
                key_offset: 0.,
                sort_node: 2,
                transparent: true,
                phase: 0,
                display_space_effect: false,
                hud_marker: None,
            },
        )
    }

    #[test]
    fn two_bars_and_another_instance_never_mutate_the_pooled_source_or_each_other() {
        let (source, draw) = quad();
        let mut main = private_quad(&source, &draw).unwrap();
        let mut team = private_quad(&source, &draw).unwrap();
        let other = private_quad(&source, &draw).unwrap();
        main.vertices[18] = -48.;
        main.vertices[27] = -48.;
        main.vertices[21] = 0.3125;
        team.vertices[18] = 0.;
        team.vertices[27] = 0.;
        team.vertices[21] = 0.5;
        assert_eq!(
            [
                main.vertices[18],
                team.vertices[18],
                other.vertices[18],
                source.vertices[27]
            ],
            [-48., 0., 96., 96.]
        );
        assert_eq!(main.indices.as_slice(), &[0, 1, 2, 0, 2, 3]);
        assert_eq!(main.vertex_capacity, 4);
        assert_eq!(main.index_capacity, 6);
        assert!(main.dynamic);
        assert_eq!(source.vertices[0], 23.);
        assert_eq!(source.vertices[45], 17.);
        drop(main);
        assert_eq!(team.vertices[18], 0.);
        drop(team);
        assert_eq!(other.vertices[18], 96.);
    }

    #[test]
    fn malformed_or_already_dynamic_fill_is_not_admitted() {
        let (mut source, mut draw) = quad();
        source.dynamic = true;
        assert!(private_quad(&source, &draw).is_err());
        source.dynamic = false;
        draw.count = 3;
        assert!(private_quad(&source, &draw).is_err());
        draw.count = 6;
        draw.first = u32::MAX;
        assert!(private_quad(&source, &draw).is_err());
        draw.first = 3;
        source.indices[8] = 5;
        assert!(private_quad(&source, &draw).is_err());
    }

    #[test]
    fn full_decay_preserves_first_tick_expiry_and_wrapping_u32_clock() {
        assert_eq!(full_ratio(&[0., 0., -1.], 100, 1000, 0.25), 0.25);
        assert_eq!(full_ratio(&[1., 1., -1.], 100, 1000, 0.25), 1.);
        assert_eq!(full_ratio(&[1., 0., 100.], 600, 1000, 0.25), 0.5);
        assert_eq!(full_ratio(&[1., 0., 100.], 1100, 1000, 0.25), 0.);
        assert_eq!(
            full_ratio(&[1., 0., (u32::MAX - 99) as f64], 400, 1000, 0.25),
            0.5
        );
    }

    #[test]
    fn a_bad_second_ratio_or_event_is_rejected_before_any_owner_write() {
        assert!(validate_frame(1., 0.5, 0.25, -1.).is_ok());
        assert!(validate_frame(1., 0.5, 0.25, 0.).is_ok());
        for invalid in [-1., 1.1, f64::NAN, f64::INFINITY] {
            assert!(validate_frame(1., invalid, 0.5, -1.).is_err());
            assert!(validate_frame(1., 0.5, invalid, -1.).is_err());
        }
        for invalid in [-2., 0.5, u32::MAX as f64 + 1., f64::NAN, f64::INFINITY] {
            assert!(validate_frame(1., 0.5, 0.25, invalid).is_err());
        }
    }
}
