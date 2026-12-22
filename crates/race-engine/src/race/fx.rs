//! Native attached booster timelines and bounded drift geometry consumers.
mod recorded;
use crate::world_animation::Controller;
use crate::world_scene::{Animation, Draw, Geometry, Material, SceneInstance, Source, WorldMorph};
use crate::world_scene::{AssetAccess, ModelParts, ModelRead};
use openkart_simulation::app_runtime as core;
pub(crate) use recorded::RecordedFx;
/// Disjoint columns borrowed beside the resident Fx. No ownership transfer or
/// replacement instance is needed for booster callbacks or partial failures.
pub(crate) struct BoosterColumns<'a> {
    pub(crate) actors: &'a [bevy::prelude::Entity],
    pub(crate) head_effect: bool,
    pub(crate) sources: &'a mut [Source],
    pub(crate) geometries: &'a mut [Geometry],
    pub(crate) materials: &'a mut [Material],
    pub(crate) animations: &'a [Animation],
    pub(crate) controllers: &'a mut [Controller],
    pub(crate) morphs: &'a mut [WorldMorph],
}
pub(crate) struct Booster {
    actor: usize,
    source: usize,
    kind: u32,
    node: usize,
    head: bool,
    dual_entry: bool,
    family_booster: bool,
    primary_port: bool,
    local: [f64; 16],
}
pub struct Fx {
    pub drift: core::Drift,
    meshes: [(usize, usize); 6],
    timeline: BoosterTimeline,
}
pub(crate) const MAX_BOOSTER_SOURCES: usize = 128;
pub(crate) struct BoosterTimeline {
    boosters: Vec<Booster>,
    state: u32,
    mode: u32,
    visual: u32,
    team: bool,
    exceed: bool,
    has_team: bool,
}
impl Fx {
    pub(crate) fn surface_draws(&self) -> [(usize, usize); 6] {
        self.meshes
    }

    pub(crate) fn booster_bindings(&self) -> impl Iterator<Item = (usize, usize, u32, bool)> + '_ {
        self.timeline
            .boosters
            .iter()
            .map(|b| (b.source, b.node, b.kind, b.head))
    }

    fn parse_drift(
        model: &mut ModelParts<'_, impl AssetAccess>,
        values: &[f64],
    ) -> Result<(core::Drift, [(usize, usize); 6], usize), &'static str> {
        if values.len() < 18
            || values.iter().any(|v| !v.is_finite())
            || ![1., 2.].contains(&values[4])
        {
            return Err("Native FX configuration");
        }
        let count = values[4] as usize;
        let mut at = 5;
        let mut sources = vec![];
        for _ in 0..count {
            sources.push(
                values
                    .get(at..at + 3)
                    .ok_or("Native skid source")?
                    .try_into()
                    .unwrap(),
            );
            at += 3;
        }
        let pairs = values.get(at..at + 12).ok_or("Native FX geometry")?;
        at += 12;
        let mut meshes = [(0, 0); 6];
        for (i, p) in pairs.chunks_exact(2).enumerate() {
            let g = p[0] as usize;
            let d = crate::world_scene::draw_binding(&model, p[1], g)?;
            if p[0] != g as f64
                || g >= model.instance.geometries.len()
                || d >= model.instance.draws.len()
            {
                return Err("Native FX resource reference");
            }
            meshes[i] = (g, d);
            model.instance.geometries[g].dynamic = true;
            model.instance.geometries[g].vertices.clear();
            model.instance.geometries[g].indices.clear();
            model.instance.draws[d].count = 0;
        }
        for &(_, draw) in &meshes {
            model.instance.draws[draw].display_space_effect = true;
        }
        let drift = core::Drift::new(
            core::number_word(values[0]),
            sources,
            values[3],
            [values[1], values[2]],
        );
        Ok((drift, meshes, at))
    }
    pub fn parse(
        model: &mut ModelParts<'_, impl AssetAccess>,
        values: &[f64],
        actor_nodes: usize,
    ) -> Result<Self, &'static str> {
        let (drift, meshes, mut at) = Self::parse_drift(model, values)?;
        let count = *values.get(at).ok_or("Native booster count")? as usize;
        at += 1;
        if count > MAX_BOOSTER_SOURCES || values.len() != at + count * 21 {
            return Err("Native booster layout");
        }
        let mut boosters = vec![];
        let mut has_team = false;
        for row in values[at..].chunks_exact(21) {
            let source = row[0] as usize;
            let kind = row[1] as u32;
            let node = row[2] as usize;
            let scene = row[3] as u32;
            if row[..4].iter().any(|v| *v < 0. || v.fract() != 0.)
                || source >= model.instance.sources.len()
                || model.instance.actors.len() != 1 && !crate::world_scene::local_roster(&model)
                || node >= actor_nodes
                || model.instance.sources[source].retired
                || model.instance.sources[source].scene != scene
                || kind < 1
                || kind > 12
                || row[4] < 0.
                || row[4] > 15.
                || row[4].fract() != 0.
            {
                return Err("Native booster reference");
            }
            has_team |= kind == 11;
            model.instance.sources[source].visible = false;
            boosters.push(Booster {
                actor: 0,
                source,
                kind,
                node,
                head: row[4] as u32 & 1 != 0,
                dual_entry: row[4] as u32 & 6 == 6,
                family_booster: row[4] as u32 & 2 != 0,
                primary_port: row[4] as u32 & 8 != 0,
                local: row[5..21].try_into().unwrap(),
            });
        }
        crate::world_scene::mark_display_effect_sources(
            model.instance,
            boosters.iter().map(|booster| booster.source),
        );
        Ok(Self {
            drift,
            meshes,
            timeline: BoosterTimeline {
                boosters,
                state: 0,
                mode: 0,
                visual: 0,
                team: false,
                exceed: false,
                has_team,
            },
        })
    }
    /// Scheduled path: Fx, source clocks and geometry all stay in their actual
    /// instance columns throughout timeline -> drift -> publication and errors.
    pub(crate) fn prepare_native(
        instance: &mut SceneInstance,
        scenes: &mut crate::world_scene::preparation::Scenes<'_, '_, '_>,
        physics: &mut core::DriftParams<'_, '_>,
        time: u32,
    ) -> Result<(), &'static str> {
        if instance.race_paused || instance.race_fx.is_none() {
            return Ok(());
        }
        let projected = instance
            .projection
            .as_ref()
            .map(|p| p.primary.projected_fx());
        let sample = match projected {
            Some((timeline, _)) => timeline,
            None => physics.timeline()?,
        };
        let SceneInstance {
            race_fx,
            actors,
            race_head_effect,
            race_pose_revision,
            sources,
            geometries,
            materials,
            animations,
            controllers,
            morphs,
            draws,
            ..
        } = instance;
        let fx = race_fx.as_mut().unwrap();
        let visible = scenes.actor(actors[0])?.input[41] != 0.;
        let mut columns = BoosterColumns {
            actors,
            head_effect: *race_head_effect,
            sources,
            geometries,
            materials,
            animations,
            controllers,
            morphs,
        };
        fx.timeline.prepare_columns(
            &mut columns,
            scenes,
            time,
            if visible { sample.state } else { 0 },
            if visible { sample.mode } else { 0 },
            visible && sample.exceed,
            sample.team,
            true,
        )?;
        physics.advance_view(
            &mut fx.drift,
            time,
            *race_pose_revision,
            visible,
            projected.map(|(_, pose)| pose),
        )?;
        Self::publish_columns(&fx.drift, fx.meshes, columns.geometries, draws)
    }
    pub fn reset(&mut self) {
        self.drift.reset();
        self.timeline.reset();
    }
    fn publish_columns(
        drift: &core::Drift,
        meshes: [(usize, usize); 6],
        geometries: &mut [Geometry],
        draws: &mut [Draw],
    ) -> Result<(), &'static str> {
        for (index, (geometry, draw)) in meshes.iter().copied().enumerate() {
            let data = if index == 0 {
                Some(&drift.skid)
            } else if index == drift.mode as usize + 1 {
                Some(&drift.trail)
            } else if drift.mode > 0 && index == drift.mode as usize + 3 {
                Some(&drift.second)
            } else {
                None
            };
            let g = &mut geometries[geometry];
            g.vertices.clear();
            g.indices.clear();
            if let Some(data) = data {
                if data.len() / 9 > g.vertex_capacity {
                    return Err("Native drift vertex budget");
                }
                g.vertices.extend(data);
                g.indices.extend(0..(data.len() / 9) as u32);
            }
            draws[draw].count = g.indices.len() as u32;
        }
        Ok(())
    }
}

impl BoosterTimeline {
    pub(crate) fn read(
        model: &impl ModelRead,
        actor: usize,
        rows: &[f64],
        actor_nodes: usize,
    ) -> Result<Self, &'static str> {
        let model = model.read();
        if rows.len() % 21 != 0
            || rows.len() / 21 > MAX_BOOSTER_SOURCES
            || actor >= model.instance.actors.len()
            || rows.iter().any(|v| !v.is_finite())
        {
            return Err("Participant booster layout");
        }
        let mut boosters = vec![];
        for row in rows.chunks_exact(21) {
            let source = row[0] as usize;
            let kind = row[1] as u32;
            let node = row[2] as usize;
            let scene = row[3] as u32;
            if row[..4].iter().any(|v| *v < 0. || v.fract() != 0.)
                || source >= model.instance.sources.len()
                || model.instance.sources[source].retired
                || model.instance.sources[source].scene != scene
                || node >= actor_nodes
                || !(1..=12).contains(&kind)
                || row[4] < 0.
                || row[4] > 15.
                || row[4].fract() != 0.
            {
                return Err("Participant booster reference");
            }
            boosters.push(Booster {
                actor,
                source,
                kind,
                node,
                head: row[4] as u32 & 1 != 0,
                dual_entry: row[4] as u32 & 6 == 6,
                family_booster: row[4] as u32 & 2 != 0,
                primary_port: row[4] as u32 & 8 != 0,
                local: row[5..21].try_into().unwrap(),
            });
        }
        let has_team = boosters.iter().any(|b| b.kind == 11);
        Ok(Self {
            boosters,
            state: 0,
            mode: 0,
            visual: 0,
            team: false,
            exceed: false,
            has_team,
        })
    }
    pub(crate) fn sources(&self) -> impl Iterator<Item = usize> + '_ {
        self.boosters.iter().map(|b| b.source)
    }
    pub(crate) fn reset(&mut self) {
        self.state = 0;
        self.mode = 0;
        self.visual = 0;
        self.team = false;
        self.exceed = false;
    }
    fn dual_kind(&self) -> u32 {
        match (self.visual, self.team) {
            (1, false) => 8,
            (1, true) => 10,
            (2, false) => 9,
            (2, true) => 11,
            _ => 0,
        }
    }
    pub(crate) fn active_kind(&self, kind: u32, driving: bool) -> bool {
        let wave = match self.state {
            1 | 13 | 14 | 19 => 4,
            2 => 6,
            3 | 4 | 5 | 6 | 8 | 9 | 12 | 17 => u32::from(crate::race_vehicle::BOOSTER_WAVE_KIND),
            _ => 0,
        };
        let booster = match self.state {
            1 | 2 | 3 | 8 => 1,
            4 | 9 | 13 | 14 => 2,
            18 => 3,
            _ => 0,
        };
        if kind == 12 {
            self.state == 16
        } else if kind == 7 {
            self.exceed
        } else if kind == wave || driving && kind == 4 && self.visual == 2 {
            true
        } else if self.visual != 0 {
            kind == self.dual_kind()
        } else {
            kind == booster
        }
    }
    pub(crate) fn preview_state_columns(
        &mut self,
        columns: &mut BoosterColumns<'_>,
        scenes: &mut crate::world_scene::preparation::Scenes<'_, '_, '_>,
        time: u32,
        state: u32,
        mode: u32,
        exceed: bool,
        team: bool,
        garage: bool,
    ) -> Result<bool, &'static str> {
        if state == self.state && mode == self.mode && exceed == self.exceed {
            return Ok(false);
        }
        let changed = state != self.state;
        self.prepare_columns(columns, scenes, time, state, mode, exceed, team, !garage)?;
        Ok(changed
            && self.visual == 2
            && self
                .boosters
                .iter()
                .any(|b| b.kind == self.dual_kind() && b.family_booster))
    }
    pub(crate) fn preview_columns(
        &mut self,
        columns: &mut BoosterColumns<'_>,
        scenes: &mut crate::world_scene::preparation::Scenes<'_, '_, '_>,
        time: u32,
        garage: bool,
    ) -> Result<(), &'static str> {
        self.prepare_columns(
            columns,
            scenes,
            time,
            self.state,
            self.mode,
            self.exceed,
            self.team,
            !garage,
        )
    }
    pub(crate) fn preview_reset_columns(
        &mut self,
        columns: &mut BoosterColumns<'_>,
        scenes: &mut crate::world_scene::preparation::Scenes<'_, '_, '_>,
        time: u32,
        garage_restart: bool,
    ) -> Result<(), &'static str> {
        for b in &self.boosters {
            if garage_restart {
                crate::world_scene::source_command_columns(
                    columns.sources,
                    columns.geometries,
                    columns.materials,
                    columns.animations,
                    columns.controllers,
                    columns.morphs,
                    scenes,
                    b.source,
                    3,
                    time,
                    0.,
                )?;
            } else {
                crate::world_scene::restart_source_columns(
                    columns.sources,
                    columns.geometries,
                    columns.materials,
                    columns.animations,
                    columns.controllers,
                    columns.morphs,
                    scenes,
                    b.source,
                    time,
                )?;
            }
            columns.sources[b.source].visible = false;
        }
        self.reset();
        Ok(())
    }
    pub(crate) fn preview_status(&self, garage: bool) -> Vec<f64> {
        let mut v = vec![
            self.state as f64,
            self.mode as f64,
            self.team as u8 as f64,
            self.exceed as u8 as f64,
            self.visual as f64,
        ];
        v.extend((1..=12).map(|kind| self.active_kind(kind, !garage) as u8 as f64));
        v
    }
    pub(crate) fn prepare_columns(
        &mut self,
        columns: &mut BoosterColumns<'_>,
        scenes: &mut crate::world_scene::preparation::Scenes<'_, '_, '_>,
        time: u32,
        state: u32,
        mode: u32,
        exceed: bool,
        team: bool,
        driving: bool,
    ) -> Result<(), &'static str> {
        self.prepare_at(
            columns,
            scenes,
            [time; 2],
            [false; 2],
            core::DriftTimeline {
                state,
                mode,
                exceed,
                team,
            },
            driving,
        )
    }

    fn prepare_at(
        &mut self,
        columns: &mut BoosterColumns<'_>,
        scenes: &mut crate::world_scene::preparation::Scenes<'_, '_, '_>,
        [boost_time, exceed_time]: [u32; 2],
        [boost_edge, exceed_edge]: [bool; 2],
        core::DriftTimeline {
            state,
            mode,
            exceed,
            team,
        }: core::DriftTimeline,
        driving: bool,
    ) -> Result<(), &'static str> {
        let changed = state != self.state;
        let old_exceed = self.exceed;
        let next_visual = if mode == 3 && state == 10 {
            2
        } else if mode == 1 && [3, 4, 5].contains(&state) {
            1
        } else {
            0
        };
        let entering_idle = next_visual == 1 && self.mode != 1;
        let restart = changed || entering_idle || boost_edge;
        if restart {
            self.visual = next_visual;
            self.team = team && self.has_team;
        }
        self.state = state;
        self.mode = mode;
        self.exceed = exceed;
        let dual = self.dual_kind();
        for b in &self.boosters {
            let actor = scenes.actor(columns.actors[b.actor])?;
            let active = self.active_kind(b.kind, driving)
                && (!b.head || columns.head_effect)
                && !(b.primary_port && actor.suppresses_primary_port(b.node));
            let source = &mut columns.sources[b.source];
            source.parent = core::matrix_multiply(actor.matrices[b.node], b.local);
            // PARITY-LOCK(booster-sampling): keep the original explicit Booster.update sampling
            // under hidden actor anchors; only drawing inherits their mask.
            // Candidate: cache a unified visibility/sampling plan. Risk: changed
            // first-visible epochs, material callbacks or Morph history. Verify
            // exact after-actor phase behavior and independent CPU/GPU A/B;
            // performance NOT_MEASURED.
            source.visible = active && actor.visible[b.node];
            source.sample_hidden = active;
            source.sample_hidden_callbacks = active;
            let reset = if b.kind == 7 {
                !old_exceed || exceed_edge
            } else {
                restart
            };
            if active && reset {
                crate::world_scene::restart_source_columns(
                    columns.sources,
                    columns.geometries,
                    columns.materials,
                    columns.animations,
                    columns.controllers,
                    columns.morphs,
                    scenes,
                    b.source,
                    if b.kind == 7 { exceed_time } else { boost_time },
                )?;
            }
        }
        // BoosterEffects.setState reports this actual family-specific edge
        // after actor/wheel sampling. The entered clip is sampled next frame.
        if changed && self.visual == 2 {
            if let Some(actor) = self
                .boosters
                .iter()
                .find(|b| b.kind == dual && b.dual_entry)
                .map(|b| b.actor)
            {
                let mut actor = scenes.actor_mut(columns.actors[actor])?;
                let animations = actor.kart_animation_count();
                for index in 0..animations {
                    actor.kart_command(index, 2, 0, 0, 0)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod primary_port_suppression_tests {
    use super::*;
    use crate::{
        actor_model::{
            actor_component_tests::actor_with_animation, kart_animation::Animation, Actor,
        },
        views::Handles,
        world_scene::{
            preparation, Model, ModelRef, SceneAssets, SceneInstance, Source, ViewPacket,
        },
    };
    use bevy::{ecs::system::SystemState, prelude::*};

    fn ident() -> [f64; 16] {
        [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ]
    }

    fn source(scene: u32) -> Source {
        let mut s = crate::world_scene::test_source();
        s.scene = scene;
        s.visible = false;
        s
    }

    fn booster_row(source: usize, kind: u32, node: usize, flags: u32) -> Vec<f64> {
        let mut row = vec![source as f64, kind as f64, node as f64, 0., flags as f64];
        row.extend(ident());
        row
    }

    fn setup_world(
        actor: Actor,
        source_count: usize,
        rows: &[f64],
        actor_nodes: usize,
    ) -> (World, Entity, Entity, BoosterTimeline) {
        let mut world = World::new();
        let scenes: Vec<u32> = core::in_world(&mut world, || {
            core::prepare();
            (0..source_count)
                .map(|_| {
                    let scene = core::batch(&[39], &[1., 0., 1., 0., 0., 1.]).unwrap()[0] as u32;
                    let mut metadata = vec![0.; 12];
                    metadata[0] = -1.;
                    core::buffer(4, 0, scene, 0, 12, Some(&metadata)).unwrap();
                    scene
                })
                .collect()
        });
        let actor_entity = world.spawn(actor).id();
        let assets = SceneAssets::default();
        let packet = ViewPacket::default();
        let mut instance = SceneInstance::default();
        instance.actors = vec![actor_entity];
        instance.sources = scenes.iter().copied().map(source).collect();
        let mut patched = rows.to_vec();
        for chunk in patched.chunks_exact_mut(21) {
            let src = chunk[0] as usize;
            chunk[3] = scenes[src] as f64;
        }
        let timeline = BoosterTimeline::read(
            &ModelRef {
                session: 1,
                assets: &assets,
                instance: &instance,
                view: &packet,
            },
            0,
            &patched,
            actor_nodes,
        )
        .unwrap();
        let model_entity = world
            .spawn((Model { session: 1 }, assets, instance, packet))
            .id();
        world.init_resource::<Handles>();
        world
            .resource_mut::<Handles>()
            .models
            .insert(7, model_entity);
        (world, actor_entity, model_entity, timeline)
    }

    fn sync_actor_and_timeline(
        world: &mut World,
        actor_entity: Entity,
        timeline: &mut BoosterTimeline,
        time: u32,
        boost_state: u32,
        team: bool,
    ) {
        let mut input = [0.; 64];
        input[43] = boost_state as f64;
        input[46] = 1.;
        {
            let mut actor = world.get_mut::<Actor>(actor_entity).unwrap();
            actor.prepare_kart_animations(time, &input).unwrap();
        }
        let mut state = SystemState::<(
            Query<&mut Actor>,
            Query<&mut crate::actor_animation_owner::TransitionState>,
            Query<&mut crate::actor_animation_owner::PetState>,
        )>::new(world);
        let id = world.id();
        let (mut actors_q, mut transitions, mut pets) = state.get_mut(world);
        {
            let mut anims =
                crate::actor_animation_owner::QueryAnimations::new(id, &mut transitions, &mut pets);
            let mut geometries = vec![];
            let mut materials = vec![];
            let mut draws = vec![];
            let mut collector = crate::actor_model::PoseCollector::default();
            let mut ctx = crate::actor_model::ActorUpdateContext {
                geometries: &mut geometries,
                materials: &mut materials,
                draws: &mut draws,
                pose_collector: &mut collector,
                animations: &mut anims,
                gpu_skin: false,
                race_outline_aa: false,
                outline_settings: crate::presentation_state::OutlineSettings::default(),
                viewport: [800., 600.],
            };
            let mut actor = actors_q.get_mut(actor_entity).unwrap();
            actor.update(time, &mut ctx, ident(), ident()).unwrap();
        }
        drop((transitions, pets));
        preparation::run(world, 7, |model, scenes| {
            let SceneInstance {
                actors,
                sources,
                geometries,
                materials,
                animations,
                controllers,
                morphs,
                ..
            } = model.instance;
            let mut columns = BoosterColumns {
                actors,
                head_effect: true,
                sources,
                geometries,
                materials,
                animations,
                controllers,
                morphs,
            };
            timeline.prepare_columns(
                &mut columns,
                scenes,
                time,
                boost_state,
                0,
                false,
                team,
                true,
            )
        })
        .unwrap();
    }

    #[test]
    fn sr_primary_port_suppressed_from_frame_zero_during_transform_while_miniboost_and_fireport_work(
    ) {
        // Nodes: 0=root, 1=mod2c1 (Port0 animated pipe), 2=Port0 child dummy, 3=mod2b1 (FirePort0)
        let anim = Animation::test_visibility_animation(
            &[Some(1), Some(3)],
            &[
                // f00: idle / drift mini-boost
                Some((0, vec![vec![(0, 1)], vec![(0, 0)]])),
                // f01: transform expand (Port0 stays visible 0..=33ms, FirePort lights at 666ms)
                Some((
                    666,
                    vec![
                        vec![(0, 1), (33, 0), (666, 0)],
                        vec![(0, 0), (633, 0), (666, 1)],
                    ],
                )),
                // f02: transform steady (Port0 hidden, FirePort visible)
                Some((0, vec![vec![(0, 0)], vec![(0, 1)]])),
                // f03: retract
                Some((666, vec![vec![(0, 0), (666, 1)], vec![(0, 1), (666, 0)]])),
            ],
            true,
        );
        let mut rows = Vec::new();
        // source 0: Port0 booster (primary_port=true, mounted on child dummy node 2 under node 1)
        rows.extend(booster_row(0, 1, 2, 2 | 8));
        // source 1: Port0 boosterTeam (primary_port=true, mounted directly on node 1)
        rows.extend(booster_row(1, 2, 1, 2 | 8));
        // source 2: FirePort0 booster (primary_port=false, mounted on node 3)
        rows.extend(booster_row(2, 1, 3, 2));
        // source 3: FirePort0 boosterTeam (primary_port=false, mounted on node 3)
        rows.extend(booster_row(3, 2, 3, 2));
        let (mut world, actor_entity, model_entity, mut timeline) = setup_world(
            actor_with_animation(&[-1, 0, 1, 0], Some(anim)),
            4,
            &rows,
            4,
        );

        // 1. Drift mini-boost (state = 1 and state = 2): animation stays in f00, Port0 fires!
        for (time, state) in [(1000, 1), (1050, 2)] {
            let projected = crate::RolloutFrame {
                booster_state: state,
                ..Default::default()
            }
            .projected_fx()
            .0;
            sync_actor_and_timeline(
                &mut world,
                actor_entity,
                &mut timeline,
                time,
                projected.state,
                projected.team,
            );
            let sources = &world.get::<SceneInstance>(model_entity).unwrap().sources;
            assert!(
                sources[0].visible,
                "mini-boost state={state} should show Port0"
            );
            assert!(sources[0].sample_hidden);
            assert!(!sources[2].visible, "FirePort0 stays hidden in f00");
        }

        // 2. Normal booster (state = 3): enters f01 at t=2000; during 0..=33ms Port0 node is still
        //    geometrically visible, yet primaryPort booster MUST be suppressed from frame 0.
        for time in [2000, 2016, 2033, 2400] {
            sync_actor_and_timeline(&mut world, actor_entity, &mut timeline, time, 3, false);
            if time <= 2033 {
                assert!(
                    world.get::<Actor>(actor_entity).unwrap().visible[1],
                    "kart_animation node visibility itself must stay untouched at t={time}"
                );
            }
            let sources = &world.get::<SceneInstance>(model_entity).unwrap().sources;
            assert!(
                !sources[0].visible,
                "Port0 booster must not flash at t={time}"
            );
            assert!(
                !sources[0].sample_hidden,
                "Port0 booster must not hidden-sample at t={time}"
            );
            assert!(!sources[0].sample_hidden_callbacks);
            assert!(
                !sources[2].visible,
                "FirePort0 hidden until 666ms at t={time}"
            );
            assert!(
                sources[2].sample_hidden,
                "FirePort0 enters hidden sampling at t={time}"
            );
        }
        // At t = 2667ms (> 2000 + 666ms): transitions to f02, FirePort0 lights up, Port0 stays suppressed.
        sync_actor_and_timeline(&mut world, actor_entity, &mut timeline, 2667, 3, false);
        let sources = &world.get::<SceneInstance>(model_entity).unwrap().sources;
        assert!(!sources[0].visible);
        assert!(!sources[0].sample_hidden);
        assert!(sources[2].visible, "FirePort0 lights up in f02");
        assert!(sources[2].sample_hidden);

        // 3. Team booster (state = 4, team = true) also suppresses Port0 boosterTeam from t=0.
        sync_actor_and_timeline(&mut world, actor_entity, &mut timeline, 3000, 0, false);
        sync_actor_and_timeline(&mut world, actor_entity, &mut timeline, 4000, 0, false);
        sync_actor_and_timeline(&mut world, actor_entity, &mut timeline, 5000, 4, true);
        let sources = &world.get::<SceneInstance>(model_entity).unwrap().sources;
        assert!(
            !sources[1].visible,
            "Port0 boosterTeam must not flash at f01 t=0"
        );
        assert!(!sources[1].sample_hidden);
        assert!(
            sources[3].sample_hidden,
            "FirePort0 boosterTeam samples while hidden"
        );
        sync_actor_and_timeline(&mut world, actor_entity, &mut timeline, 5667, 4, true);
        let sources = &world.get::<SceneInstance>(model_entity).unwrap().sources;
        assert!(!sources[1].visible);
        assert!(sources[3].visible, "FirePort0 boosterTeam lights up in f02");
    }

    #[test]
    fn z7_ht_primary_port_visible_in_f02_is_not_suppressed() {
        // Channel 0 = bumperRed/kaleido style (f00=0, f01=1, f02=1)
        // Channel 1 = xyy3 always-on style (f00=1, f01=1, f02=1)
        let anim = Animation::test_visibility_animation(
            &[Some(1), Some(2)],
            &[
                Some((0, vec![vec![(0, 0)], vec![(0, 1)]])),
                Some((1000, vec![vec![(0, 1), (1000, 1)], vec![(0, 1), (1000, 1)]])),
                Some((0, vec![vec![(0, 1)], vec![(0, 1)]])),
                Some((1000, vec![vec![(0, 1), (1000, 0)], vec![(0, 1), (1000, 1)]])),
            ],
            false,
        );
        let mut rows = Vec::new();
        rows.extend(booster_row(0, 1, 1, 2 | 8));
        rows.extend(booster_row(1, 1, 2, 2 | 8));
        let (mut world, actor_entity, model_entity, mut timeline) =
            setup_world(actor_with_animation(&[-1, 0, 0], Some(anim)), 2, &rows, 3);

        for time in [1000, 1016, 1700] {
            sync_actor_and_timeline(&mut world, actor_entity, &mut timeline, time, 3, false);
            let sources = &world.get::<SceneInstance>(model_entity).unwrap().sources;
            assert!(
                sources[0].visible,
                "bumperRed/kaleido Port0 must fire at t={time}"
            );
            assert!(sources[0].sample_hidden);
            assert!(
                sources[1].visible,
                "xyy3 always-on Port0 must fire at t={time}"
            );
            assert!(sources[1].sample_hidden);
        }
    }

    #[test]
    fn non_transforming_vehicle_primary_port_is_unaffected_and_wire_bounds_enforced() {
        let mut rows = Vec::new();
        rows.extend(booster_row(0, 1, 1, 2 | 4 | 8));
        rows.extend(booster_row(1, 2, 1, 15));
        let (mut world, actor_entity, model_entity, mut timeline) =
            setup_world(actor_with_animation(&[-1, 0], None), 2, &rows, 2);

        // Reject flags > 15
        let bad = booster_row(0, 1, 1, 16);
        let assets = SceneAssets::default();
        let packet = ViewPacket::default();
        let mut instance = SceneInstance::default();
        instance.actors = vec![actor_entity];
        instance.sources = vec![source(0)];
        assert!(BoosterTimeline::read(
            &ModelRef {
                session: 1,
                assets: &assets,
                instance: &instance,
                view: &packet,
            },
            0,
            &bad,
            2,
        )
        .is_err());

        sync_actor_and_timeline(&mut world, actor_entity, &mut timeline, 1000, 3, false);
        let sources = &world.get::<SceneInstance>(model_entity).unwrap().sources;
        assert!(sources[0].visible);
        assert!(sources[0].sample_hidden);
        sync_actor_and_timeline(&mut world, actor_entity, &mut timeline, 1100, 4, true);
        let sources = &world.get::<SceneInstance>(model_entity).unwrap().sources;
        assert!(sources[1].visible);
        assert!(sources[1].sample_hidden);
    }
}
