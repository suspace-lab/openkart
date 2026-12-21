//! One actual Track component, shared ordered route kernels and generational jobs.
pub use super::storage::{root_count, TrackColumns};
use super::*;
use crate::app_runtime::Result;
use bevy_ecs::{entity::Entity, world::WorldId};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RouteJob {
    root: Entity,
    world: WorldId,
    epoch: u64,
    slot: u32,
    generation: u64,
}
pub struct TrackPhase<'a> {
    pub(super) identity: super::storage::Identity,
    pub(super) state: &'a mut World,
}
#[derive(Debug, PartialEq, Eq)]
pub enum RouteStep {
    Complete,
    Transition { section: u32 },
}
pub struct Transition {
    pub section: u32,
    pub next: bool,
    pub surface: usize,
    pub frame: [f64; 9],
}
#[repr(u32)]
pub(crate) enum MapCommand {
    CheckExpiry = 1,
    AdvancePhase = 2,
    EndEffectOnExit = 3,
    SetPhase = 4,
    SampleEffect = 5,
    ContactPolicy = 6,
    RegisterWaterContact = 7,
    ContactPhase = 8,
    StartEffect = 9,
    StopEffect = 10,
    PrepareTick = 14,
}

pub(crate) struct MapObservation {
    pub phase_start: Option<u32>,
    pub effect_start: u32,
    pub phase: f64,
    pub tick: f64,
    pub effect_active: bool,
}

pub(crate) struct MapEffectTiming {
    pub sample: f64,
    pub end: f64,
}

#[repr(u32)]
enum EventQuery {
    Register = 8,
    Refresh = 11,
}

pub(crate) struct EventProbe {
    pub time: u32,
    pub geometry_tick: u32,
    pub center: V,
    pub radius: f64,
    pub cached_position: Option<V>,
}

pub(crate) struct CheckpointPose {
    pub position: V,
    pub forward: V,
    pub up: V,
}

pub(crate) struct ResetTimeline {
    pub phase: f64,
    pub start: f64,
    count: usize,
    actions: [f64; 4],
}

impl ResetTimeline {
    pub(crate) fn actions(&self) -> &[f64] {
        &self.actions[..self.count]
    }
}

pub(crate) struct WarpRailFrames<'a> {
    pub source_section: u32,
    pub source_frame: [f64; 9],
    pub destination_section: u32,
    pub destination_frame: [f64; 9],
    pub destination_tag: &'a str,
}

#[derive(Clone, Copy)]
pub struct GuidanceGate {
    pub center: [f64; 3],
    pub forward: [f64; 3],
}

pub struct GuidanceRoute {
    pub section: usize,
    pub lap: u32,
    pub laps: u32,
    pub next: GuidanceGate,
    pub finish: GuidanceGate,
}

fn guidance_gate(w: &World, gate: usize) -> Result<GuidanceGate> {
    let gate = w.geometry.get_gate(gate).ok_or("Invalid guidance gate")?;
    let center =
        std::array::from_fn(|axis| gate.vertices().map(|vertex| vertex[axis]).sum::<f64>() / 6.);
    Ok(GuidanceGate {
        center,
        forward: gate.forward(),
    })
}

fn guidance_edge(w: &World, section: usize, finish: bool) -> Result<usize> {
    let geometry = &w.geometry;
    let section = geometry
        .get_section(section)
        .ok_or("Invalid guidance section")?;
    let mut edges = section.outgoing().map(|id| geometry.edge(id));
    let edge = if finish {
        edges
            .clone()
            .find(|edge| geometry.gate(edge.gate()).lap_trigger() != 0.)
            .or_else(|| {
                edges
                    .clone()
                    .find(|edge| edge.destination() == w.io[route_io::FINISH_SECTION] as usize)
            })
            .or_else(|| edges.next())
    } else {
        edges.next()
    };
    edge.map(|edge| edge.gate())
        .ok_or("Guidance section has no exit gate")
}

impl TrackPhase<'_> {
    /// Cold binding validation against the actual uploaded topology, before any
    /// Driver advances. Numeric IDs and rail bits must describe the same tags.
    pub fn validate_driver_bindings(&self, surfaces: &[String], events: usize) -> Result<()> {
        self.validate_surface_bindings(surfaces)?;
        if events != self.state.events.len() {
            return Err("Native event bindings do not cover uploaded owners");
        }
        Ok(())
    }
    pub fn validate_surface_bindings(&self, surfaces: &[String]) -> Result<()> {
        super::validate_surface_bindings(self.state, surfaces)
    }
    pub fn validate_section_surface_bindings(&self, sections: &[String]) -> Result<()> {
        super::validate_section_surface_bindings(self.state, sections)
    }
    pub fn has_rail_exit(&self, actor: u32) -> Result<bool> {
        let state = self
            .state
            .actors
            .get(actor as usize)
            .ok_or("Stale route actor")?;
        let geometry = &self.state.geometry;
        let section = geometry
            .get_section(state.section())
            .ok_or("Stale route section")?;
        for edge in section.outgoing() {
            let edge = geometry.get_edge(edge).ok_or("Invalid native route edge")?;
            let target = geometry
                .get_section(edge.destination())
                .ok_or("Invalid native route target")?;
            if target.encoded_surface() as u32 & 1 != 0 {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn warp_destination(&mut self, actor: u32) -> Result<[f64; 9]> {
        self.with_actor(actor, |world, id| {
            let geometry = &world.geometry;
            let current = world.actors.read(id).section();
            let section = geometry.get_section(current).ok_or("Stale route section")?;
            if section.raw_outgoing_count() == 0. {
                return Err("Native warp destination is unavailable");
            }
            let edge = geometry
                .get_edge(section.outgoing_start())
                .ok_or("Buffer range rejected")?;
            world.io[route_io::SECTION_OR_GATE] = edge.destination() as f64;
            if track_query_state(world, 17, actor) < 0 {
                return Err("Native warp frame rejected");
            }
            Ok(world.io.pose())
        })
    }

    pub(crate) fn land_on_rail(
        &mut self,
        actor: u32,
        radius: f64,
        position: V,
    ) -> Result<Option<[Transition; 2]>> {
        self.with_actor(actor, |world, id| {
            let current = world.actors.read(id).section();
            let section = world
                .geometry
                .get_section(current)
                .ok_or("Buffer range rejected")?;
            let outgoing_start = section.outgoing_start();
            let current_surface = section.encoded_surface() as usize / 2;
            let current_frame = section.frame_start();
            world.io[route_io::RAIL_CAPTURE_RADIUS] = radius;
            world.io.set_vector(route_io::POSITION, position);
            if track_query_state(world, 16, actor) < 0 {
                return Err("Native rail edge query rejected");
            }
            let selected = world.io[route_io::CAPTURED_RAIL_EXIT];
            if selected < 0. {
                return Ok(None);
            }
            let edge = world
                .geometry
                .get_edge(outgoing_start + selected as usize)
                .ok_or("Buffer range rejected")?;
            let next = edge.destination();
            let target = world
                .geometry
                .get_section(next)
                .ok_or("Buffer range rejected")?;
            let lap_trigger = world
                .geometry
                .get_gate(edge.gate())
                .ok_or("Buffer range rejected")?
                .lap_trigger();
            let flags = [current_surface, target.encoded_surface() as usize / 2];
            let frame_indices = [current_frame, target.frame_start()];
            world
                .io
                .write_rail_transfer(next, position, lap_trigger, false);
            if track_query_state(world, 8, actor) < 0 {
                return Err("Native rail landing commit rejected");
            }
            let transition = |at: usize, id: usize| -> Result<Transition> {
                // A surface with no listener needs no frame in the Driver.
                let frame = if flags[at] == 0 {
                    [0.; 9]
                } else {
                    world
                        .geometry
                        .get_frame(frame_indices[at])
                        .ok_or("Buffer range rejected")?
                        .wire()
                };
                Ok(Transition {
                    section: id as u32,
                    next: true,
                    surface: flags[at],
                    frame,
                })
            };
            Ok(Some([transition(0, current)?, transition(1, next)?]))
        })
    }

    pub(crate) fn complete_warp_rail<'a>(
        &mut self,
        actor: u32,
        surfaces: &'a [String],
    ) -> Result<Option<WarpRailFrames<'a>>> {
        self.with_actor(actor, |world, id| {
            let geometry = &world.geometry;
            let from = world.actors.read(id).section();
            let source = geometry.get_section(from).ok_or("Buffer range rejected")?;
            if source.raw_outgoing_count() == 0. {
                return Err("Native warp route lacks outgoing edge");
            }
            let edge = geometry
                .get_edge(source.outgoing_start())
                .ok_or("Buffer range rejected")?;
            let to = edge.destination();
            let target = geometry.get_section(to).ok_or("Buffer range rejected")?;
            let tag = surfaces
                .get(target.encoded_surface() as usize / 2)
                .ok_or("Native warp target surface missing")?;
            if !tag.contains("rail") {
                return Ok(None);
            }
            let source_frame = source.frame_start();
            let destination_frame = geometry
                .get_frame(target.frame_start())
                .ok_or("Buffer range rejected")?;
            let lap_trigger = geometry
                .get_gate(edge.gate())
                .ok_or("Buffer range rejected")?
                .lap_trigger();
            let position = destination_frame.position();
            let destination_frame = destination_frame.wire();
            world
                .io
                .write_rail_transfer(to, position, lap_trigger, true);
            if track_query_state(world, 8, actor) < 0 {
                return Err("Native warp landing rejected");
            }
            // The source frame is read after the original route commit.
            let source_frame = world
                .geometry
                .get_frame(source_frame)
                .ok_or("Buffer range rejected")?
                .wire();
            Ok(Some(WarpRailFrames {
                source_section: from as u32,
                source_frame,
                destination_section: to as u32,
                destination_frame,
                destination_tag: tag,
            }))
        })
    }

    pub(crate) fn reset_timeline(
        &mut self,
        phase: f64,
        start: f64,
        time: f64,
    ) -> Result<ResetTimeline> {
        let world = &mut *self.state;
        if world.io.words().len() < 3 {
            return Err("Buffer range rejected");
        }
        world.io[route_io::RESET_PHASE] = phase;
        world.io[route_io::RESET_START] = start;
        world.io[route_io::RESET_NOW] = time;
        if track_query_state(world, 7, 0) < 0 {
            return Err("Native reset timeline rejected");
        }
        Ok(ResetTimeline {
            phase: world.io[route_io::NEXT_RESET_PHASE],
            start: world.io[route_io::NEXT_RESET_START],
            count: world.io[route_io::RESET_ACTION_COUNT] as usize,
            actions: world.io.reset_actions(),
        })
    }

    pub(crate) fn checkpoint_pose(&mut self, actor: u32) -> Result<CheckpointPose> {
        let world = &mut *self.state;
        if track_query_state(world, 6, actor) < 0 {
            return Err("Native checkpoint pose rejected");
        }
        Ok(CheckpointPose {
            position: world.io.vector(route_io::POSE_POSITION),
            forward: world.io.vector(route_io::POSE_FORWARD),
            up: world.io.vector(route_io::POSE_UP),
        })
    }

    pub(crate) fn commit_checkpoint(&mut self, actor: u32) -> Result<()> {
        if track_query_state(self.state, 9, actor) < 0 {
            return Err("Native checkpoint commit rejected");
        }
        Ok(())
    }

    pub(crate) fn apply_map_command(
        &mut self,
        id: u32,
        command: MapCommand,
        time: f64,
        argument: f64,
    ) -> Result<i32> {
        let io = &mut self.state.io;
        if io.words().len() < 2 {
            return Err("Buffer range rejected");
        }
        io[map_io::TICK] = time;
        io[map_io::NEXT_PHASE] = argument;
        let result = track_map_state(self.state, command as u32, id);
        if result < 0 {
            Err("Native map-item rule rejected")
        } else {
            Ok(result)
        }
    }

    pub(crate) fn map_observation(&self, id: u32) -> Result<MapObservation> {
        let item = self.state.maps.get(id as usize).ok_or("Stale map item")?;
        Ok(MapObservation {
            phase_start: (item.state[MapField::HasPhaseStart] != 0.)
                .then_some(item.state[MapField::PhaseStart] as u32),
            effect_start: item.state[MapField::EffectStart] as u32,
            phase: item.state[MapField::Phase],
            tick: item.state[MapField::Tick],
            effect_active: item.state[MapField::EffectActive] != 0.,
        })
    }

    pub(crate) fn map_phase_end(&self) -> f64 {
        self.state.io[map_io::PHASE_END]
    }

    pub(crate) fn map_effect_timing(&self) -> MapEffectTiming {
        MapEffectTiming {
            sample: self.state.io[map_io::EFFECT_SAMPLE_TIME],
            end: self.state.io[map_io::EFFECT_END],
        }
    }

    pub(crate) fn map_lifetime(&self, id: u32, phase: usize) -> Result<f64> {
        self.state
            .maps
            .get(id as usize)
            .and_then(|item| item.life.get(phase))
            .copied()
            .ok_or("Invalid map phase")
    }

    pub(crate) fn map_contact_lifetime(&self, id: u32) -> Result<f64> {
        self.map_lifetime(id, MAP_CONTACT_PHASE)
    }

    pub(crate) fn reset_map(&mut self, id: u32) -> Result<()> {
        let item = self
            .state
            .maps
            .get_mut(id as usize)
            .ok_or("Stale map item")?;
        let kind = item.state[MapField::Kind];
        item.state = MapState::ready();
        item.state[MapField::Kind] = kind;
        Ok(())
    }

    pub(crate) fn validate_event(&self, id: u32) -> Result<()> {
        self.state
            .events
            .get(id as usize)
            .ok_or("Stale event")
            .map(|_| ())
    }

    fn probe_event(
        &mut self,
        id: u32,
        probe: EventProbe,
        operation: EventQuery,
        error: &'static str,
    ) -> Result<i32> {
        let io = &mut self.state.io;
        if io.words().len() < wire::EVENT_PROBE_WORDS {
            return Err("Buffer range rejected");
        }
        io[event_io::TICK] = probe.time as f64;
        io[event_io::GEOMETRY_TICK] = probe.geometry_tick as f64;
        io[event_io::HAS_CACHED_POSITION] =
            u8::from(matches!(operation, EventQuery::Refresh) && probe.cached_position.is_some())
                as f64;
        io.set_vector(event_io::CENTER, probe.center);
        io[event_io::RADIUS] = probe.radius;
        io.set_vector(
            event_io::CACHED_POSITION,
            probe.cached_position.unwrap_or([0.; 3]),
        );
        let status = track_event_state(self.state, operation as u32, id);
        if status < 0 {
            Err(error)
        } else {
            Ok(status)
        }
    }

    pub(crate) fn refresh_event(&mut self, id: u32, probe: EventProbe) -> Result<bool> {
        self.probe_event(
            id,
            probe,
            EventQuery::Refresh,
            "Native event slot21 rejected",
        )
        .map(|code| code != 13)
    }

    pub(crate) fn register_event(
        &mut self,
        id: u32,
        center: V,
        radius: f64,
        position: V,
    ) -> Result<bool> {
        let probe = EventProbe {
            time: 0,
            geometry_tick: 0,
            center,
            radius,
            cached_position: Some(position),
        };
        self.probe_event(
            id,
            probe,
            EventQuery::Register,
            "Native event registration rejected",
        )
        .map(|code| code != 0)
    }

    pub(crate) fn expire_event(&mut self, id: u32, time: u32, duration: f64) -> Result<usize> {
        let io = &mut self.state.io;
        if io.words().len() < 2 {
            return Err("Buffer range rejected");
        }
        io[event_io::TICK] = time as f64;
        io[event_io::EFFECT_DURATION] = duration;
        let status = track_event_state(self.state, 3, id);
        usize::try_from(status).map_err(|_| "Native event expiry rejected")
    }

    pub(crate) fn reset_event(&mut self, id: u32, initial_anchor: Option<u32>) -> Result<()> {
        let event = self
            .state
            .events
            .get_mut(id as usize)
            .ok_or("Stale event")?;
        event.state = EventState::armed();
        event.state[EventField::HasRearmAnchor] = u8::from(initial_anchor.is_some()) as f64;
        event.state[EventField::RearmAnchor] = initial_anchor.unwrap_or(0) as f64;
        event.active = 0;
        Ok(())
    }

    pub(crate) fn publish_event_geometry(
        &mut self,
        id: u32,
        geometry: &[f64],
        count: u32,
    ) -> Result<()> {
        let event = self
            .state
            .events
            .get_mut(id as usize)
            .ok_or("Stale event")?;
        crate::app_runtime::exchange(&mut event.geometry, 0, geometry.len(), Some(geometry))?;
        if track_event_geometry_count_state(self.state, id, count) < 0 {
            return Err("Native event geometry rejected");
        }
        Ok(())
    }

    pub fn camera_anchor(
        &mut self,
        position: [f64; 3],
        distance: f64,
    ) -> Option<([f64; 3], [f64; 3])> {
        super::camera_anchor_state(self.state, position, distance)
    }
    pub fn buffer(
        &mut self,
        kind: u32,
        id: u32,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> Result<Vec<f64>> {
        super::access_buffer_state(
            self.state,
            kind,
            id,
            &crate::app_runtime::BufferExchange {
                offset,
                count,
                input,
            },
        )
    }
    pub fn query(&mut self, operation: u32, owner: u32) -> i32 {
        super::track_query_state(self.state, operation, owner)
    }
    pub fn event(&mut self, operation: u32, owner: u32) -> i32 {
        super::track_event_state(self.state, operation, owner)
    }
    pub fn map(&mut self, operation: u32, owner: u32) -> i32 {
        super::track_map_state(self.state, operation, owner)
    }
    pub fn event_geometry_count(&mut self, owner: u32, count: u32) -> i32 {
        super::track_event_geometry_count_state(self.state, owner, count)
    }
    pub(crate) fn simulation_query(
        &mut self,
        operation: u32,
        owner: u32,
        input: &[f64],
    ) -> std::result::Result<[f64; 23], i32> {
        self.state.simulation_query(operation, owner, input)
    }
    pub(crate) fn simulation_rail(&self, section: usize) -> bool {
        self.state.simulation_rail(section)
    }
    pub(crate) fn simulation_event(
        &mut self,
        id: u32,
        values: &[f64],
        time: f64,
        duration: f64,
        present: f64,
    ) -> i32 {
        self.state
            .simulation_event(id, values, time, duration, present)
    }
    fn with_actor<R>(
        &mut self,
        actor: u32,
        action: impl FnOnce(&mut World, usize) -> Result<R>,
    ) -> Result<R> {
        {
            let w = &mut *self.state;
            let actor = actor as usize;
            if !w.configured {
                return Err("AI route owner is unconfigured");
            }
            if actor >= ACTORS {
                return Err("AI route actor is invalid");
            }
            action(w, actor)
        }
    }
    pub fn state(&mut self, actor: u32) -> Result<[f64; 9]> {
        self.with_actor(actor, |w, id| Ok(w.actors.read(id).into_wire()))
    }
    pub(crate) fn lap_progress(&mut self, actor: u32) -> Result<(f64, f64)> {
        self.with_actor(actor, |w, id| {
            Ok((w.actors.read(id).lap(), w.io[route_io::LAP_TARGET]))
        })
    }
    pub fn replace_state(&mut self, actor: u32, state: [f64; 9]) -> Result<()> {
        self.with_actor(actor, |w, id| {
            *w.actors.write(id) = ActorRouteState::from_wire(state);
            Ok(())
        })
    }
    pub fn initialize(&mut self, actor: u32, position: V) -> Result<()> {
        self.with_actor(actor, |w, id| {
            *w.actors.write(id) = ActorRouteState::default();
            w.io.set_vector(route_io::POSITION, position);
            seed_actor(w, id, position);
            Ok(())
        })
    }
    pub fn relocate(&mut self, actor: u32) -> Result<[f64; 9]> {
        self.with_actor(actor, |w, id| {
            if relocate_actor(w, id) < 0 {
                return Err("AI route relocation rejected");
            }
            let frame = w.io.pose();
            w.actors.write(id).clear_reset_auxiliaries();
            Ok(frame)
        })
    }
    pub fn sample_ahead(
        &mut self,
        actor: u32,
        distance: f64,
        branch: u32,
    ) -> Result<Option<[f64; 9]>> {
        self.with_actor(actor, |w, id| {
            w.io[route_io::SAMPLE_DISTANCE] = distance;
            w.io[route_io::SAMPLE_BRANCH] = branch as f64;
            let code = sample(w, id);
            if code < 0 {
                return Err(match code {
                    -3 => "AI route sample has a non-progressing cycle",
                    -4 => "AI route sample has no successor",
                    _ => "AI route sample rejected",
                });
            }
            Ok(if w.io[route_io::SAMPLE_FOUND] == 0. {
                None
            } else {
                Some(w.io.sample_frame())
            })
        })
    }
    pub fn sample_from_start(&mut self, position: V, distance: f64) -> Result<[f64; 9]> {
        let w = &mut *self.state;
        let section = w.io[route_io::START_SECTION] as usize;
        let local = project(w, section, position);
        if sample_from(w, section, local, distance, 0) != 0 || w.io[route_io::SAMPLE_FOUND] == 0. {
            return Err("Original stage launcher lacks a route sample");
        }
        Ok(w.io.sample_frame())
    }
    pub fn surface(&mut self, actor: u32) -> Result<usize> {
        self.with_actor(actor, |w, id| {
            let section = w.actors.read(id).section();
            Ok(w.geometry
                .get_section(section)
                .ok_or("AI road descriptor rejected")?
                .encoded_surface() as usize
                / 2)
        })
    }
    /// The guidance owner observes the same authored exit gates as progression.
    pub fn guidance(&mut self, actor: u32) -> Result<GuidanceRoute> {
        self.with_actor(actor, |w, id| {
            let state = w.actors.read(id);
            let section = state.section();
            Ok(GuidanceRoute {
                section,
                lap: state.lap() as u32,
                laps: w.io[route_io::LAP_TARGET] as u32,
                next: guidance_gate(w, guidance_edge(w, section, false)?)?,
                finish: guidance_gate(
                    w,
                    guidance_edge(w, w.io[route_io::START_SECTION] as usize, true)?,
                )?,
            })
        })
    }

    pub fn direction_frames(&mut self, actor: u32) -> Result<Vec<(V, V)>> {
        self.with_direction_frames(actor, <[_]>::to_vec)
    }

    pub(crate) fn with_direction_frames<R>(
        &mut self,
        actor: u32,
        read: impl FnOnce(&[(V, V)]) -> R,
    ) -> Result<R> {
        self.with_actor(actor, |w, id| w.with_direction_frames(id, read))
    }

    pub fn section_surface(&mut self, section: u32) -> Result<usize> {
        let section = self
            .state
            .geometry
            .get_section(section as usize)
            .ok_or("AI road descriptor rejected")?;
        Ok(section.encoded_surface() as usize / 2)
    }

    pub fn transition(&mut self) -> Result<Transition> {
        let world = &*self.state;
        let section = world.io[route_io::TRANSITION_SECTION] as u32;
        let row = world
            .geometry
            .get_section(section as usize)
            .ok_or("Buffer range rejected")?;
        let frame = world
            .geometry
            .get_frame(row.frame_start())
            .ok_or("Buffer range rejected")?
            .wire();
        Ok(Transition {
            section,
            next: world.io[route_io::TRANSITION_DIRECTION] > 0.,
            surface: row.encoded_surface() as u32 as usize / 2,
            frame,
        })
    }
    pub fn begin_segment(&mut self, actor: u32, previous: V, current: V) -> Result<RouteJob> {
        self.state.positions[..3].copy_from_slice(&previous);
        self.state.positions[3..6].copy_from_slice(&current);
        let slot = route_begin(self.state, actor, 2);
        if slot < 0 {
            return Err("AI route job admission rejected");
        }
        Ok(RouteJob {
            root: self.identity.entity,
            world: self.identity.world,
            epoch: self.state.epoch,
            slot: slot as u32,
            generation: self.state.jobs[slot as usize].generation,
        })
    }
    fn valid(&self, job: RouteJob) -> bool {
        job.root == self.identity.entity
            && job.world == self.identity.world
            && job.epoch == self.state.epoch
            && self
                .state
                .jobs
                .get(job.slot as usize)
                .is_some_and(|row| row.generation == job.generation)
    }
    pub(crate) fn step_with_gates(
        &mut self,
        job: RouteJob,
        accepted: impl FnMut(u32, f64, u32, bool),
    ) -> i32 {
        if !self.valid(job) {
            return -1;
        }
        route_step_with(self.state, job.slot as usize, accepted)
    }
    pub fn step_status(&mut self, job: RouteJob) -> i32 {
        if !self.valid(job) {
            return -1;
        }
        route_step(self.state, job.slot as usize)
    }
    pub fn step(&mut self, job: RouteJob) -> Result<RouteStep> {
        match self.step_status(job) {
            0 => Ok(RouteStep::Complete),
            n if n > 0 => Ok(RouteStep::Transition {
                section: self.state.io[route_io::TRANSITION_SECTION] as u32,
            }),
            _ => Err("AI route job step rejected"),
        }
    }
    pub fn cancel(&mut self, job: RouteJob) {
        if self.valid(job) {
            self.state.jobs[job.slot as usize].active = false;
        }
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn state(actor: u32) -> Result<[f64; 9]> {
    storage::with_phase(|phase| phase.state(actor))
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn replace_state(actor: u32, state: [f64; 9]) -> Result<()> {
    storage::with_phase(|phase| phase.replace_state(actor, state))
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn initialize(actor: u32, position: V) -> Result<()> {
    storage::with_phase(|phase| phase.initialize(actor, position))
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn relocate(actor: u32) -> Result<[f64; 9]> {
    storage::with_phase(|phase| phase.relocate(actor))
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn sample_ahead(actor: u32, distance: f64, branch: u32) -> Result<Option<[f64; 9]>> {
    storage::with_phase(|phase| phase.sample_ahead(actor, distance, branch))
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn surface(actor: u32) -> Result<usize> {
    storage::with_phase(|phase| phase.surface(actor))
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn section_surface(section: u32) -> Result<usize> {
    storage::with_phase(|phase| phase.section_surface(section))
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn transition() -> Result<Transition> {
    storage::with_phase(|phase| phase.transition())
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn direction_frames(actor: u32) -> Result<Vec<(V, V)>> {
    storage::with_phase(|phase| phase.direction_frames(actor))
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn begin_segment(actor: u32, previous: V, current: V) -> Result<RouteJob> {
    storage::with_phase(|phase| phase.begin_segment(actor, previous, current))
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn step(job: RouteJob) -> Result<RouteStep> {
    storage::with_phase(|phase| phase.step(job))
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn step_status(job: RouteJob) -> i32 {
    storage::with_phase(|phase| Ok(phase.step_status(job))).unwrap_or(-1)
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn cancel(job: RouteJob) {
    let _ = storage::with_phase(|phase| {
        phase.cancel(job);
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn exact(a: &[f64], b: &[f64]) {
        assert_eq!(
            a.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            b.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );
    }
    #[test]
    fn typed_route_access_matches_abi_inputs_outputs_and_continuation_state() {
        let mut world = bevy_ecs::world::World::new();
        crate::app_runtime::in_world(&mut world, || {
            assert_eq!(track_configure(1, 2, 1, 2, 0, 0), 0);
            WORLD.with(|cell| {
                let mut w = cell.borrow_mut();
                Arc::make_mut(&mut w.geometry)
                    .sections
                    .copy_from_slice(&[100., 0., 2., 0., 1., 1., 1., 2.]);
                Arc::make_mut(&mut w.geometry).frames.copy_from_slice(&[
                    0., 0., 0., 0., 0., 1., 0., 1., 0., 0., 0., 100., 0., 0., 1., 0., 1., 0.,
                ]);
                // Both authored self-loop edges reference gate zero. Allocate
                // that real gate at the section end; this bounded segment does
                // not cross it. A zero-gate fixture is invalid even for a miss.
                Arc::make_mut(&mut w.geometry).gates.copy_from_slice(&[
                    -10., -10., 100., 10., -10., 100., 10., 10., 100., -10., -10., 100., 10., 10.,
                    100., -10., 10., 100., 0., 0., 1., 0.,
                ]);
            });
            let position = [-0., 0., 25.];
            WORLD.with(|cell| {
                let mut w = cell.borrow_mut();
                *w.actors.write(1) = ActorRouteState::default();
                w.io.set_vector(route_io::POSITION, position);
            });
            assert_eq!(track_query(5, 1), 0);
            let old_state = state(1).unwrap();
            initialize(2, position).unwrap();
            exact(&state(2).unwrap(), &old_state);
            WORLD.with(|cell| {
                let mut w = cell.borrow_mut();
                w.io.words_mut()[0] = 20.;
                w.io.words_mut()[1] = 0.;
            });
            assert_eq!(track_query(1, 1), 0);
            let old_sample = WORLD.with(|cell| cell.borrow().io.words()[12..21].to_vec());
            exact(&sample_ahead(2, 20., 0).unwrap().unwrap(), &old_sample);
            assert_eq!(surface(2), Ok(1));
            assert_eq!(direction_frames(2).unwrap().len(), 1);
            assert_eq!(track_query(6, 1), 0);
            let old_frame = WORLD.with(|cell| cell.borrow().io.words()[10..19].to_vec());
            exact(&relocate(2).unwrap(), &old_frame);
            let previous = [0., 0., 25.];
            let current = [0., 0., 30.];
            WORLD.with(|cell| {
                let mut w = cell.borrow_mut();
                w.positions[..3].copy_from_slice(&previous);
                w.positions[3..6].copy_from_slice(&current);
            });
            let old_job = track_route_begin(1, 2);
            assert!(old_job >= 0);
            assert_eq!(track_route_step(old_job as u32), 0);
            let job = begin_segment(2, previous, current).unwrap();
            assert_eq!(step(job), Ok(RouteStep::Complete));
            exact(&state(1).unwrap(), &state(2).unwrap());
            assert!(state(128).is_err());
            track_dispose();
        });
    }
}

#[cfg(test)]
mod component_tests {
    use super::*;
    #[test]
    fn direct_track_phase_is_authoritative_and_job_tokens_cannot_resurrect() {
        let mut world = bevy_ecs::world::World::new();
        crate::app_runtime::in_world(&mut world, || {
            assert_eq!(track_configure(1, 2, 0, 0, 0, 1), 0);
            WORLD.with(|cell| {
                let mut state = cell.borrow_mut();
                Arc::make_mut(&mut state.geometry)
                    .sections
                    .copy_from_slice(&[100., 0., 2., 0., 0., 0., 0., 2.]);
                Arc::make_mut(&mut state.geometry).frames.copy_from_slice(&[
                    0., 0., 0., 0., 0., 1., 0., 1., 0., 0., 0., 100., 0., 0., 1., 0., 1., 0.,
                ]);
            });
        });
        assert!(!crate::ecs_storage::app_scope_active());
        let mut query = world.query::<&mut TrackColumns>();
        let pointer;
        let stale;
        {
            let mut owner = query.single_mut(&mut world).unwrap();
            let mut phase = owner.phase().unwrap();
            pointer = phase.state.actors.as_ptr();
            phase.initialize(2, [-0., 0., 25.]).unwrap();
            assert_eq!(phase.surface(2), Ok(1));
            stale = phase
                .begin_segment(2, [0., 0., 25.], [0., 0., 30.])
                .unwrap();
            phase.cancel(stale);
            let fresh = phase
                .begin_segment(2, [0., 0., 25.], [0., 0., 30.])
                .unwrap();
            assert_ne!(fresh, stale);
            assert_eq!(phase.step_status(stale), -1);
            phase.cancel(stale);
            assert_eq!(phase.step(fresh), Ok(RouteStep::Complete));
        }
        world.spawn_empty();
        assert_eq!(
            query
                .single_mut(&mut world)
                .unwrap()
                .phase()
                .unwrap()
                .state
                .actors
                .as_ptr(),
            pointer
        );
        let checkpoint = crate::app_runtime::in_world(&mut world, || {
            WORLD
                .with(|owner| crate::track::practice::capture(&owner.borrow(), 2))
                .unwrap()
        });
        crate::app_runtime::in_world(&mut world, || {
            track_dispose();
            assert_eq!(track_configure(1, 2, 0, 0, 0, 1), 0);
            assert!(WORLD
                .with(|owner| crate::track::practice::validate(&owner.borrow(), &checkpoint))
                .is_err());
        });
        assert_eq!(
            query
                .single_mut(&mut world)
                .unwrap()
                .phase()
                .unwrap()
                .step_status(stale),
            -1
        );
    }
}

#[cfg(test)]
mod warp_rail_tests {
    use super::*;
    use crate::app_runtime as core;
    use bevy_ecs::world::World as AppWorld;

    #[test]
    fn warp_landing_commits_before_a_late_source_frame_failure() {
        let mut world = AppWorld::new();
        core::prepare_world(&mut world);
        assert_eq!(
            core::batch_in_world(&mut world, &[51], &[2., 1., 1., 1., 0., 0.]).unwrap(),
            [0.]
        );
        for (kind, values) in [
            (
                0,
                &[
                    20., 3., 1., 0., 1., 0., 0., 2., 20., 0., 1., 0., 0., 0., 0., 5.,
                ][..],
            ),
            (1, &[0., -0., 20., 0., 0., 1., 0., 1., 0.][..]),
            (3, &[1., 0.][..]),
        ] {
            core::buffer_in_world(&mut world, 3, kind, 0, 0, values.len(), Some(values)).unwrap();
        }

        let surfaces = ["".to_owned(), "warpnext".to_owned(), "rail".to_owned()];
        storage::with_phase_in(&mut world, |phase| {
            assert!(matches!(
                phase.complete_warp_rail(0, &surfaces),
                Err("Buffer range rejected")
            ));
            let state = phase.state(0)?;
            assert_eq!(&state[..5], &[1., 0., 0., 20., 20.]);
            Ok(())
        })
        .unwrap();

        // A successful transfer uses the same destination frame words.
        core::buffer_in_world(&mut world, 3, 0, 0, 1, 1, Some(&[0.])).unwrap();
        storage::with_phase_in(&mut world, |phase| {
            phase.replace_state(0, [0.; 9])?;
            let frames = phase.complete_warp_rail(0, &surfaces)?.unwrap();
            assert_eq!(frames.destination_section, 1);
            assert_eq!(frames.destination_tag, "rail");
            assert_eq!(frames.destination_frame[1].to_bits(), (-0f64).to_bits());
            Ok(())
        })
        .unwrap();
    }
}
