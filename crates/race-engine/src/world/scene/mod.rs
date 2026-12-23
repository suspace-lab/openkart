//! Resident M2 map/sky resources and original scene/material ordering.
pub(crate) mod asset;
mod parent_inverse;
pub use asset::{live_source, raw_source};
pub(crate) mod participants;
#[cfg(test)]
pub(crate) use openkart_rules::ghost_pose::plain_ghost_matrix;
pub(crate) use participants as participants_owner;
pub(crate) use participants_owner::ParticipantPreparation;
pub use participants_owner::{local_roster, participant_prepare, participants};
pub(crate) mod blur;
pub(crate) use blur as blur_owner;
pub(crate) mod drift_pbr;
pub(crate) use drift_pbr as drift_pbr_owner;
pub use drift_pbr_owner::drift_pbr;
mod charger;
use charger as charger_owner;
pub(crate) mod effects;
pub use blur_owner::blur;
pub(crate) use effects as effects_owner;
mod events;
use events as events_owner;
pub(crate) use events_owner::admit_growth as admit_event_growth;
pub use events_owner::event_sources;
pub(crate) use events_owner::{event_evidence, track_event_owner};
pub(crate) use events_owner::{EventPreparation, EventWork};
pub(crate) mod attached;
pub(crate) use attached as attached_owner;
mod flag;
use flag as flag_owner;
pub(crate) use flag_owner::FlagPreparation;
pub use flag_owner::{flag_snapshot, flag_sources};
mod magnet;
use magnet as magnet_owner;
pub(crate) use magnet_owner::MagnetPreparation;
pub use magnet_owner::{magnet_overlay, magnet_prepare, magnet_sources};
mod preview_fx;
use preview_fx as preview_fx_owner;
#[cfg(test)]
pub(crate) use preview_fx::resident_command_tests::source as test_source;
pub use preview_fx_owner::{preview_fx, preview_fx_command};
pub(crate) mod coating;
pub use attached_owner::attachments;
pub(crate) use attached_owner::AttachedPreparation;
pub(crate) use coating as coating_owner;
pub(crate) mod vehicle_fx;
pub use effects_owner::effects;
pub(crate) use vehicle_fx as vehicle_owner;
pub use vehicle_owner::vehicle_sources;
pub(crate) use vehicle_owner::VehiclePreparation;
pub(crate) mod preparation;
use crate::{RuntimeError, RuntimeErrorExt};
use crate::{simulation, view_frame::ViewCamera, views, world_animation::Controller};
use bevy::prelude::*;
use openkart_simulation::app_runtime as core;
use std::collections::BTreeMap;

mod asset_slots;
mod classic_camera;
mod commands_and_actors;
mod frame_stamps;
mod frame_update;
pub(crate) mod item;
#[cfg(test)]
mod tests;
pub(crate) mod view_prepare;

pub(crate) use asset_slots::source_internal;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use asset_slots::borrow_immutable_texture;
pub(crate) use vehicle_owner::{local_vehicle_evidence, local_wind_draw};
pub use asset_slots::{
    animation, controller, draw, draw_binding, geometry, live_sources, material, rebind_target,
    shared_texture, source, target_texture, texture, texture_data,
};
pub(crate) use asset_slots::{
    authored_coating_material, derive_textures, geometry_columns, reserve_balloon_geometry,
    reserve_clip_geometry, reserve_drift_geometry,
};
pub use classic_camera::classic_prepare;
pub(crate) use commands_and_actors::{
    activate_prepared_world, apply_scene_placements, resolve_camera, restart_source_columns,
    source_command_columns, with_model,
};
pub use commands_and_actors::{
    actor_balloon_item, actor_control, actor_kart_control, actor_linked_control, camera_owner,
    command, dispose, preview_setup, state, world_panel_setup,
};
pub(crate) use frame_update::{
    finish_publication, validate_view_frame, ShadowPreparation, ViewAdmission,
};
pub use frame_update::{frame, validate_frame};
use frame_update::{has_native_actors, update};

use crate::views::Handles;
pub use crate::asset::geometry::{Geometry,SkinGpu};
impl Geometry {
    pub fn gpu_capacity_bytes(&self, sun_shadows: bool) -> usize {
        let unculled = if sun_shadows {
            self.unculled_indices
                .as_ref()
                .map_or(0, |indices| indices.len())
        } else {
            0
        };
        self.vertex_capacity * 48 + (self.index_capacity + unculled) * 4
    }
}
#[derive(Clone)]
pub struct Texture {
    /// A Port target is borrowed on the same RenderWorld/device. It has no CPU
    /// pixels and must never enter image decoding, upload or a second cache.
    pub borrowed_target: Option<u32>,
    pub layout: Vec<u32>,
    pub data: Vec<u8>,
}
#[derive(Clone)]
pub struct Material {
    pub values: [f64; 32],
    pub coating: Option<[f64; 16]>,
}
/// Item placements share their start time with physics. Actor sockets
/// (for example a flying pet) start on the independent animation clock.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PlacementStart {
    Simulation(u32),
    Animation(u32),
}

#[derive(Clone)]
pub struct Source {
    pub(crate) bank: Option<crate::asset_core_scene::bank::Binding>,
    track_projection: Option<TrackDrawProjection>,
    pub scene: u32,
    pub retired: bool,
    pub visible: bool,
    pub sample_hidden: bool,
    pub sample_hidden_callbacks: bool,
    placement_started_at: Option<PlacementStart>,
    item_camera: Option<Box<item::ItemCamera>>,
    pub frozen_publication: bool,
    pub graphics_auto: bool,
    pub parent: [f64; 16],
    parent_inverse: parent_inverse::ParentInverse,
    pub parents: Vec<i32>,
    pub enabled: Vec<f64>,
    pub visibility: Vec<i32>,
    pub sky: bool,
    pub ranges: Vec<[f64; 2]>,
    pub sprite_world: Option<SpriteWorld>,
}
#[derive(Clone)]
struct TrackDrawProjection {
    authority: usize,
    retained: std::collections::BTreeSet<usize>,
    mirrored: Vec<Option<usize>>,
    suppressed: std::collections::BTreeSet<usize>,
}
#[derive(Clone, Copy)]
pub enum SpriteWorld {
    Fixed([f64; 16]),
    LampFlare([f64; 16]),
}
impl SpriteWorld {
    fn for_camera(self, camera_world: &[f64; 16]) -> [f64; 16] {
        match self {
            Self::Fixed(matrix) => matrix,
            Self::LampFlare(matrix) => crate::lamp_fx::draw_matrix(matrix, camera_world),
        }
    }
}
#[derive(Clone)]
pub struct Animation {
    pub source: usize,
    pub node: usize,
    pub material: usize,
    pub controllers: [i32; 10],
    pub colors: Option<[u32; 4]>,
}
#[derive(Clone)]
pub struct WorldEdge {
    pub source: usize,
    pub node: usize,
    pub body: usize,
    pub geometry: Option<usize>,
    pub outline: crate::actor_outline::Outline,
}
pub struct HudMarker {
    pub root: usize,
    pub matrix: [f64; 16],
    pub visible: bool,
    pub tint: Option<u32>,
}
#[derive(Clone)]
pub struct WorldMorph {
    source: usize,
    node: usize,
    morph: crate::actor_morph::Morph,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawSource {
    Scene(usize),
    Actor(usize),
    Event { scene: usize, actor: usize },
}
impl DrawSource {
    pub fn scene(self) -> Option<usize> {
        match self {
            Self::Scene(scene) | Self::Event { scene, .. } => Some(scene),
            Self::Actor(_) => None,
        }
    }
    pub fn ordinal(self, scenes: usize) -> usize {
        match self {
            Self::Scene(scene) | Self::Event { scene, .. } => scene,
            Self::Actor(actor) => scenes + actor,
        }
    }
}

#[derive(Clone)]
pub struct Draw {
    pub source: DrawSource,
    pub node: usize,
    pub geometry: usize,
    pub material: usize,
    pub first: u32,
    pub count: u32,
    pub bias: f32,
    pub key_offset: f32,
    pub sort_node: usize,
    pub transparent: bool,
    pub phase: u32,
    pub display_space_effect: bool,
    pub hud_marker: Option<usize>,
}
/// Scene-based effects can contain alpha-tested, depth-writing layers. Keep
/// their authored depth state and move the blended draws as a group.
pub(crate) fn mark_display_effect_sources(
    instance: &mut SceneInstance,
    sources: impl IntoIterator<Item = usize>,
) {
    if instance.drift_pbr.is_none() {
        return;
    }
    let sources = sources
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    if !sources.is_empty() {
        for draw in instance.draws.iter_mut() {
            if draw.transparent
                && draw
                    .source
                    .scene()
                    .is_some_and(|source| sources.contains(&source))
            {
                draw.display_space_effect = true;
            }
        }
    }
}
#[derive(Default)]
struct UpdateScratch {
    visibles: Vec<Vec<bool>>,
    events: Vec<u32>,
    enabled: Vec<Vec<f64>>,
}
mod ownership;
use ownership::ContentStamp;
pub use ownership::{
    AssetAccess, AssetColumns, Model, ModelFrame, ModelMut, ModelParts, ModelRead, ModelRef,
    P872Reflection, RenderScene, SceneAssets, SceneInstance, ViewPacket, ViewRole,
};

/// Borrow actor state and its output columns separately; neither actor indices
/// nor the dense bone/vertex arrays move during publication or error returns.
fn actor_rows(
    instance: &mut SceneInstance,
    viewport: [f64; 2],
    actor_rows: &mut Query<'_, '_, &'static mut crate::actor_model::Actor>,
    pose: &mut crate::actor_model::PoseCollector,
    animations: &mut crate::actor_animation_owner::QueryAnimations<'_, '_, '_>,
    time: u32,
    projection: [f64; 16],
    view: [f64; 16],
    pause_participants: bool,
) -> Result<(), &'static str> {
    let SceneInstance {
        actors,
        geometries,
        materials,
        draws,
        gpu_skin,
        race_outline_aa,
        outline_settings,
        participants,
        race_enabled,
        race_paused,
        race_sampled,
        race_rider_time,
        ..
    } = instance;
    let mut output = crate::actor_model::ActorUpdateContext {
        geometries,
        materials,
        draws,
        pose_collector: pose,
        animations,
        gpu_skin: *gpu_skin,
        race_outline_aa: *race_outline_aa,
        outline_settings: *outline_settings,
        viewport,
    };
    let paused = |index| {
        pause_participants
            && *race_enabled
            && *race_paused
            && !*race_sampled
            && participants.as_ref().is_some_and(|p| p.contains(index))
    };
    let mut repeat = false;
    for (index, entity) in actors.iter().enumerate() {
        let mut actor = actor_rows.get_mut(*entity).map_err(|_| "Stale actor")?;
        if !paused(index) {
            let local = index == 0 && pause_participants && *race_enabled && !*race_sampled;
            let time = if local {
                let time = local_rider_time(*race_rider_time, time);
                *race_rider_time = Some(time);
                time
            } else {
                time
            };
            actor.update(time, &mut output, projection, view)?;
        }
        repeat |= actor.has_pet();
    }
    if repeat {
        for (index, entity) in actors.iter().enumerate() {
            if !paused(index) {
                let time = if index == 0 && pause_participants && *race_enabled && !*race_sampled {
                    race_rider_time.unwrap_or(time)
                } else {
                    time
                };
                actor_rows
                    .get_mut(*entity)
                    .map_err(|_| "Stale actor")?
                    .publish_again(time, &mut output, projection, view)?;
            }
        }
    }
    Ok(())
}

fn local_rider_time(previous: Option<u32>, requested: u32) -> u32 {
    // The active frame may have interpolated one integer millisecond ahead
    // of the pause/resume observation. Treat it as a redraw, not a u32 wrap.
    previous.filter(|&last| last.wrapping_sub(requested) == 1).unwrap_or(requested)
}

#[cfg(test)]
#[test]
fn local_rider_clock_holds_on_pause_and_absorbs_one_millisecond_resume_overlap() {
    assert_eq!(local_rider_time(None, 0), 0);
    assert_eq!(local_rider_time(Some(4800), 5040), 5040);
    assert_eq!(local_rider_time(Some(5040), 5040), 5040);
    assert_eq!(local_rider_time(Some(501), 500), 501);
    assert_eq!(local_rider_time(Some(501), 502), 502);
    assert_eq!(local_rider_time(Some(500), 0), 0);
    assert_eq!(local_rider_time(Some(u32::MAX), 0), 0);
}
pub fn error(s: &str) -> RuntimeError {
    RuntimeError::message(s)
}
pub fn create(world: &mut World, view: u32, session: u32, rgba: bool) -> Result<(), RuntimeError> {
    simulation::validate(world, session)?;
    if !world.resource::<views::Handles>().views.contains_key(&view) {
        return Err(error("Stale view"));
    }
    if world.resource::<Handles>().models.contains_key(&view) {
        return Err(error("View already owns a map"));
    }
    world.init_resource::<crate::actor_model::PoseCollector>();
    let entity = world
        .spawn((
            Model { session },
            SceneAssets {
                textures: vec![],
                geometry_leases: vec![],
                force_rgba: rgba,
            },
            SceneInstance {
                role: ViewRole::World,
                scratch: UpdateScratch::default(),
                race_fx: None,
                recorded_fx: Vec::new(),
                flag: None,
                race_pose_revision: 0,
                race_paused: false,
                race_rider_time: None,
                simulation_time: None,
                race_sampled: false,
                race_camera_frame: Default::default(),
                race_head_effect: true,
                race_enabled: false,
                depth16: false,
                race_shadow: None,
                preview_shadow: None,
                race_outline_aa: false,
                outline_settings: Default::default(),
                presentation_materials: Default::default(),
                hud_markers: vec![],
                camera_owner: None,
                coating_clocks: Default::default(),
                p872_reflections: Default::default(),
                dynamic_textures: Default::default(),
                texture_overrides: Default::default(),
                gpu_skin: false,
                specialize_shaders: false,
                // Optimization note (fog-GPU backend): A/B reverses sign.
                specialize_fog: !cfg!(target_arch = "wasm32") || cfg!(feature = "webgl"),
                actors: vec![],
                participants: None,
                projection: None,
                effects: None,
                owned_scenes: vec![],
                owned_effects: vec![],
                blur: None,
                drift_pbr: None,
                events: None,
                vehicle_fx: None,
                attachments: vec![].into(),
                magnet: None,
                magnet_overlay: None,
                preview_fx: None,
                follow: Default::default(),
                race_camera: Default::default(),
                toon_texture: None,
                geometries: vec![],
                materials: vec![].into(),
                sources: vec![],
                live_sources: Default::default(),
                controllers: vec![],
                animations: vec![],
                morphs: vec![],
                edges: vec![],
                draws: vec![].into(),
                fog: [0.; 7],
                math_ports: 0,
            },
            ViewPacket {
                prepared_time: None,
                resource_generation: 0,
                output_shape: Default::default(),
                viewport: [256., 192.],
                camera_world: [0.; 16],
                classic_keys: vec![],
                draw_world: vec![].into(),
                draw_client: vec![].into(),
                coating_world: vec![].into(),
                public_draws: vec![],
                uniforms: vec![].into(),
                toon_tints: vec![].into(),
                order: vec![].into(),
                keys: vec![],
                flips: vec![].into(),
                revision: 0,
                sealed: false,
                sealed_content: None,
                retained_domains: crate::gpu_publication::Domains::NONE,
            },
        ))
        .id();
    crate::ecs_ownership::mark_session(world, entity, session);
    world.resource_mut::<Handles>().models.insert(view, entity);
    Ok(())
}
/// Handles identify the ECS owner; only creation/disposal mutate the index.
pub fn model_entity(world: &World, view: u32) -> Result<Entity, RuntimeError> {
    world
        .resource::<Handles>()
        .models
        .get(&view)
        .copied()
        .ok_or_else(|| error("Stale map"))
}
pub fn get_model(world: &World, view: u32) -> Option<ModelRef<'_>> {
    let entity = *world.resource::<Handles>().models.get(&view)?;
    Some(ModelRef {
        session: world.get::<Model>(entity)?.session,
        assets: world.get::<SceneAssets>(entity)?,
        instance: world.get::<SceneInstance>(entity)?,
        view: world.get::<ViewPacket>(entity)?,
    })
}
pub fn get_model_mut(world: &mut World, view: u32) -> Option<ModelMut<'_>> {
    let entity = *world.resource::<Handles>().models.get(&view)?;
    crate::gpu_publication::mark(world, entity);
    let mut query = world.query::<(
        &Model,
        &mut SceneAssets,
        &mut SceneInstance,
        &mut ViewPacket,
    )>();
    let (identity, assets, instance, view) = query.get_mut(world, entity).ok()?;
    Some(ModelParts {
        session: identity.session,
        assets: assets.into_inner(),
        instance: instance.into_inner(),
        view: view.into_inner(),
    })
}
/// Native frame writers never obtain mutable access to immutable scene assets.
pub(crate) fn get_native_model_mut(world: &mut World, view: u32) -> Option<ModelFrame<'_>> {
    let entity = *world.resource::<Handles>().models.get(&view)?;
    let domains = get_model(world, view)?.preparation_domains();
    crate::gpu_publication::mark_domains(world, entity, domains);
    let mut query = world.query::<(&Model, &SceneAssets, &mut SceneInstance, &mut ViewPacket)>();
    let (identity, assets, instance, view) = query.get_mut(world, entity).ok()?;
    Some(ModelParts {
        session: identity.session,
        assets,
        instance: instance.into_inner(),
        view: view.into_inner(),
    })
}
pub(crate) fn native_model_mut(
    world: &mut World,
    view: u32,
) -> Result<ModelFrame<'_>, RuntimeError> {
    get_native_model_mut(world, view).ok_or_else(|| error("Stale map"))
}
pub fn model(world: &World, view: u32) -> Result<ModelRef<'_>, RuntimeError> {
    get_model(world, view).ok_or_else(|| error("Stale map"))
}
pub fn model_mut(world: &mut World, view: u32) -> Result<ModelMut<'_>, RuntimeError> {
    get_model_mut(world, view).ok_or_else(|| error("Stale map"))
}

pub fn capacity_stats(world: &World) -> serde_json::Value {
    let rows=world.get_resource::<Handles>().into_iter().flat_map(|models|models.models.keys()).filter_map(|id|{
  let model=get_model(world,*id)?;if model.instance.draws.is_empty(){return None;}
  Some(serde_json::json!({"draws":model.instance.draws.len(),"sources":model.instance.sources.len(),"liveSources":model.instance.live_sources.iter().filter(|i|!model.instance.sources[**i].retired).count(),"visibleLiveSources":model.instance.live_sources.iter().filter(|i|!model.instance.sources[**i].retired&&model.instance.sources[**i].visible).count(),"liveDraws":model.view.order.iter().filter(|i|model.instance.draws[**i].source.scene().is_some_and(|source|model.instance.live_sources.contains(&source))).count(),"drawStorageBytes":model.instance.draws.len()*crate::scene_budget::DRAW_BYTES,"drawBudgetBytes":crate::scene_budget::DRAW_BYTES_LIMIT}))
 }).collect::<Vec<_>>();
    serde_json::Value::Array(rows)
}
pub fn follow_stats(world: &World) -> serde_json::Value {
    let entries = world
        .get_resource::<Handles>()
        .into_iter()
        .flat_map(|models| models.models.keys())
        .filter_map(|id| {
            let model = get_model(world, *id)?;
            if model.instance.follow.snapshot.is_empty() {
                return None;
            }
            Some(model.instance.follow.stats())
        })
        .collect::<Vec<_>>();
    serde_json::Value::Array(entries)
}
pub fn actor(
    world: &World,
    view: u32,
    index: usize,
) -> Result<&crate::actor_model::Actor, RuntimeError> {
    let entity = *model(world, view)?
        .instance
        .actors
        .get(index)
        .ok_or_else(|| error("Stale actor"))?;
    world
        .get::<crate::actor_model::Actor>(entity)
        .ok_or_else(|| error("Stale actor"))
}
pub fn actor_mut(
    world: &mut World,
    view: u32,
    index: usize,
) -> Result<&mut crate::actor_model::Actor, RuntimeError> {
    actor_mut_domains(world, view, index, crate::gpu_publication::Domains::ALL)
}
fn actor_mut_domains(
    world: &mut World,
    view: u32,
    index: usize,
    domains: crate::gpu_publication::Domains,
) -> Result<&mut crate::actor_model::Actor, RuntimeError> {
    let entity = *model(world, view)?
        .instance
        .actors
        .get(index)
        .ok_or_else(|| error("Stale actor"))?;
    let view_entity = model_entity(world, view)?;
    crate::gpu_publication::mark_domains(world, view_entity, domains);
    world
        .get_mut::<crate::actor_model::Actor>(entity)
        .map(|actor| actor.into_inner())
        .ok_or_else(|| error("Stale actor"))
}
pub fn append_actor(
    world: &mut World,
    view: u32,
    actor: crate::actor_model::Actor,
) -> Result<u32, RuntimeError> {
    let model = model(world, view)?;
    let session = model.session;
    let index = model.instance.actors.len() as u32;
    let parent = model_entity(world, view)?;
    let entity = world.spawn((actor, ChildOf(parent))).id();
    crate::ecs_ownership::mark_session(world, entity, session);
    model_mut(world, view)?.instance.actors.push(entity);
    Ok(index)
}
/// Validated host rows are applied in authored order through the cached ECS
/// query. No actor entity list or numerical columns are copied/reinserted.
pub fn set_actor_inputs(
    world: &mut World,
    view: u32,
    inputs: &[f64],
    viewport: &[f64],
) -> Result<(), RuntimeError> {
    preparation::set_inputs(world, view, inputs, viewport)
}
/// Only instance transforms and visibility change after resource sealing.
pub(crate) fn set_rigid_pose(
    world: &mut World,
    view: u32,
    roots: [u32; 2],
    [pose, rider]: [[f64; 16]; 2],
    visible: bool,
) -> Result<(), RuntimeError> {
    simulation::validate(world, model(world, view)?.session)?;
    let model = model_mut(world, view)?;

    if !roots
        .iter()
        .all(|id| model.instance.live_sources.contains(&(*id as usize)))
        || !pose.iter().chain(&rider).all(|x| x.is_finite())
    {
        return Err(error("Invalid rigid replay pose"));
    }
    for (id, parent) in roots.into_iter().zip([pose, rider]) {
        let source = &mut model.instance.sources[id as usize];
        source.parent = parent;
        source.visible = visible;
    }
    Ok(())
}
pub fn edit<T>(
    world: &mut World,
    view: u32,
    action: impl FnOnce(&mut ModelMut<'_>) -> Result<T, &'static str>,
) -> Result<T, RuntimeError> {
    simulation::validate(world, model(world, view)?.session)?;
    let mut model = model_mut(world, view)?;
    if model.view.sealed {
        return Err(error("Map resources are sealed"));
    }
    action(&mut model).map_err(error)
}
fn index(v: f64, len: usize) -> Result<usize, &'static str> {
    if !v.is_finite() || v < 0. || v.fract() != 0. || v >= len as f64 {
        Err("Invalid map resource index")
    } else {
        Ok(v as usize)
    }
}

use crate::number_math::{cos as angle_cos, sin as angle_sin};
fn ident() -> [f64; 16] {
    [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ]
}

mod gpu_preparation;
pub(crate) use gpu_preparation::{
    extract, finish_facilities as finish_gpu_facilities, prepare as prepare_gpu, rendered_view,
    stage_facilities as stage_gpu_facilities, sync_views, ExtractedViews, PreparedView,
};

#[cfg(test)]
mod classic_camera_tests;

// Authored IEEE poses may produce NaN depths. Treating NaN as equal to every
// finite depth is nontransitive and Rust sort can panic. Keep numerical order
// (including equal +/-0), with all NaNs one explicit stable equivalence class.
fn draw_depth_order(a: f64, b: f64) -> std::cmp::Ordering {
    a.is_nan()
        .cmp(&b.is_nan())
        .then_with(|| a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal))
}
