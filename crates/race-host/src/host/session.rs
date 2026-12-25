//! Thin shared race session driving `crates/race-engine`'s real
//! `race/lifecycle/orchestrator` and binary hot-frame protocol over any
//! `RaceEngine` (`BevyRenderer` or `HeadlessRaceHost`).
pub mod inputs;
use crate::host::engine::RaceEngine;
use crate::host::AudioFrame;

pub(crate) use openkart_rules::race_items::ItemParameters;

/// Input action codes matching `crates/race-engine/src/race/input.rs`.
pub mod action {
    pub const LEFT: u32 = 0;
    pub const RIGHT: u32 = 1;
    pub const FORWARD: u32 = 2;
    pub const BRAKE: u32 = 3;
    pub const DRIFT: u32 = 4;
    pub const BOOST: u32 = 5;
    pub const SWAP_SLOT: u32 = 6;
    pub const INSTANT_BOOST: u32 = 8;
    pub const RESET: u32 = 11;
    // Preserve existing direct bindings as well as the story use button.
    pub(crate) fn uses_item(key: u32) -> bool {
        matches!(key, BOOST | SWAP_SLOT)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputEdge {
    pub action: u32,
    pub down: bool,
}

/// Desktop input edge carrying its occurrence time on the simulation clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimedInputEdge {
    pub action: u32,
    pub down: bool,
    pub event_at_ms: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FrameRevision {
    pub generation: u32,
    pub simulation: u32,
    pub presentation: u32,
}

#[derive(Clone, Debug)]
pub struct FrameObservation {
    pub time_ms: f64,
    pub elapsed_ms: f64,
    pub phase: u32,
    pub countdown_step: u32,
    pub countdown_start_ms: Option<f64>,
    pub countdown_seconds: u32,
    pub best_lap_ms: f64,
    pub results: Option<openkart_race_hud::orchestrator::RaceResults>,
    pub results_complete: bool,
    pub section: u32,
    /// Route counter before the display clamps the grid to lap one.
    pub route_lap: i32,
    pub lap: u32,
    pub local_distance: f64,
    pub completed_distance: f64,
    pub continuous_distance: f64,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub forward: [f64; 3],
    pub right: [f64; 3],
    pub up: [f64; 3],
    pub booster_state: u32,
    pub dashboard: openkart_race_hud::tachometer::Input,
    pub speed_kmh: f64,
    pub gauge_ratio: f64,
    pub wheel_contact: bool,
    pub slots: [f64; 3],
    pub small_boost_ready: Option<bool>,
    pub gauge_full: bool,
    /// Simulation revision that produced the full-gauge receipt.
    pub gauge_full_revision: Option<u32>,
    pub slot_reordered: bool,
    pub slot_window_start_ms: f64,
    pub slot_count: u32,
    pub slot_disabled: [bool; 3],
    pub finished: bool,
    pub finish_outcome: Option<openkart_race_hud::finish::FinishOutcome>,
    pub lap_action: Option<(&'static str, f64)>,
    pub wrong_way_since: Option<f64>,
    /// Engine action 17: a successful reset, including automatic recovery.
    pub reset_kart_action: bool,
    /// Pending map audio edges. A zero phase denotes the start of a fired effect.
    pub map_audio_cues: Vec<(u32, u32)>,
    pub revision: FrameRevision,
}

impl FrameObservation {
    pub(crate) fn driving_frame(
        &self,
        drifting: bool,
        crashes: u32,
    ) -> openkart_race_engine::RolloutFrame {
        openkart_race_engine::RolloutFrame {
            position: self.position,
            velocity: self.velocity,
            right: self.right,
            forward: self.forward,
            up: self.up,
            slots: self.slots,
            speed_kmh: self.speed_kmh,
            gauge_ratio: self.gauge_ratio,
            booster_state: self.booster_state,
            wheel_contact: self.wheel_contact,
            drifting,
            crashes,
            lap: self.lap,
            section: self.section,
            continuous_distance: self.continuous_distance,
            time_ms: self.time_ms,
            countdown_step: self.countdown_step,
            countdown_start_ms: self.countdown_start_ms,
            phase: self.phase,
            elapsed_ms: self.elapsed_ms,
            finish_ms: self
                .finished
                .then(|| self.results.map_or(self.elapsed_ms, |r| r.finish_ms)),
            wrong_way: self.wrong_way_since.is_some(),
            reset_kart_action: self.reset_kart_action,
            best_lap_ms: self.best_lap_ms,
            local_distance: self.local_distance,
            completed_distance: self.completed_distance,
            slot_count: self.slot_count,
            slot_disabled: self.slot_disabled,
            slot_window_start_ms: self.slot_window_start_ms,
            // This telemetry adapter supplies driving observations only. The
            // scene takes camera inputs directly from the authoritative field.
            ..Default::default()
        }
    }
}

impl Default for FrameObservation {
    fn default() -> Self {
        Self {
            time_ms: 0.0,
            elapsed_ms: 0.0,
            phase: 0,
            countdown_step: 0,
            countdown_start_ms: None,
            countdown_seconds: 3,
            best_lap_ms: 0.0,
            results: None,
            results_complete: false,
            section: 0,
            route_lap: 0,
            lap: 1,
            local_distance: 0.0,
            completed_distance: 0.0,
            continuous_distance: 0.0,
            position: [0.0; 3],
            velocity: [0.0; 3],
            forward: [0.0, 0.0, 1.0],
            right: [1.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            booster_state: 0,
            dashboard: Default::default(),
            speed_kmh: 0.0,
            gauge_ratio: 0.0,
            wheel_contact: false,
            slots: [-1.0; 3],
            small_boost_ready: None,
            gauge_full: false,
            gauge_full_revision: None,
            slot_reordered: false,
            slot_window_start_ms: -1.,
            slot_count: 2,
            slot_disabled: [false; 3],
            finished: false,
            finish_outcome: None,
            lap_action: None,
            wrong_way_since: None,
            reset_kart_action: false,
            map_audio_cues: Vec::new(),
            revision: FrameRevision::default(),
        }
    }
}

impl FrameObservation {
    pub(super) fn gauge_full_after(&self, played: Option<u32>) -> Option<u32> {
        self.gauge_full_revision
            .filter(|&revision| Some(revision) > played)
    }
}

/// Bounded wall-clock accumulator driving the race engine at its native 2 ms
/// substep granularity without silently discarding catch-up time.
#[derive(Clone, Copy, Debug)]
pub struct SimulationClock {
    sim_ms: f64,
    accumulator_ms: f64,
    max_frame_advance_ms: f64,
}

impl SimulationClock {
    pub const SUBSTEP_MS: f64 = 2.0;
    pub const MAX_FRAME_ADVANCE_MS: f64 = 500.0;

    pub fn new() -> Self {
        Self::with_max_frame_advance(Self::MAX_FRAME_ADVANCE_MS)
    }

    pub fn with_max_frame_advance(max_frame_advance_ms: f64) -> Self {
        Self {
            sim_ms: 0.0,
            accumulator_ms: 0.0,
            max_frame_advance_ms: if max_frame_advance_ms.is_finite()
                && max_frame_advance_ms >= Self::SUBSTEP_MS
            {
                max_frame_advance_ms
            } else {
                Self::MAX_FRAME_ADVANCE_MS
            },
        }
    }

    pub fn sim_ms(&self) -> f64 {
        self.sim_ms
    }

    pub fn accumulator_ms(&self) -> f64 {
        self.accumulator_ms
    }

    pub fn max_frame_advance_ms(&self) -> f64 {
        self.max_frame_advance_ms
    }

    /// Map an input event since the last host frame onto the simulation clock.
    /// Paused/recovery frames keep the effective race time frozen.
    pub fn event_time_ms(&self, since_last_frame_ms: f64, advancing: bool) -> f64 {
        if advancing {
            self.sim_ms + self.accumulator_ms + since_last_frame_ms.max(0.0)
        } else {
            self.sim_ms
        }
    }

    /// Bounded device-time input for interpolation. Backlog remains in the
    /// accumulator until it can be submitted to the simulation.
    pub fn render_remainder_ms(&self) -> f64 {
        self.accumulator_ms.min(Self::SUBSTEP_MS)
    }

    /// Accumulate real wall-clock milliseconds and drain whole 2 ms substeps
    /// up to `MAX_FRAME_ADVANCE_MS` per frame, retaining any remaining backlog
    /// for subsequent frames rather than dropping elapsed time.
    pub fn accumulate(&mut self, elapsed_ms: f64) -> Option<f64> {
        if elapsed_ms.is_finite() && elapsed_ms > 0.0 {
            self.accumulator_ms += elapsed_ms;
        }
        let budget = self.accumulator_ms.min(self.max_frame_advance_ms);
        let steps = (budget / Self::SUBSTEP_MS).floor();
        if steps <= 0.0 {
            return None;
        }
        let advance = steps * Self::SUBSTEP_MS;
        self.accumulator_ms = (self.accumulator_ms - advance).max(0.0);
        self.sim_ms += advance;
        Some(self.sim_ms)
    }

    /// Advance deterministically by a fixed step (used for headless/screenshot settling).
    pub fn step_fixed(&mut self, dt_ms: f64) -> f64 {
        if dt_ms.is_finite() && dt_ms > 0.0 {
            self.sim_ms += dt_ms;
        }
        self.sim_ms
    }
}

impl Default for SimulationClock {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) fn track_scene_packet(nodes: usize, now_ms: f64, position: [f64; 3]) -> [f64; 36] {
    let mut values = [0.; 36];
    values[..4].copy_from_slice(&[nodes as f64, 0.0, now_ms.max(0.0), 1.0]);
    values[4..20].copy_from_slice(&CLIENT_TO_WORLD_TRACK_MATRIX);
    // Identity transform translated to the kart's current position.
    for i in [20, 25, 30, 35] {
        values[i] = 1.;
    }
    values[32..35].copy_from_slice(&position);
    values
}

const CLIENT_TO_WORLD_TRACK_MATRIX: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 0.0, -1.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 0.0, 1.0, //
];

#[derive(Clone, Copy, Debug)]
enum DeliveryStage {
    Velocity,
    RestartScene,
    Acknowledge,
    Present,
}

struct Delivery {
    stage: DeliveryStage,
    observation: FrameObservation,
    restart: bool,
    present: bool,
}

pub struct NativeSession<E: RaceEngine> {
    pub engine: E,
    // A legacy speed-only spec may omit item data. Require it when binding items.
    pub(crate) item_start: openkart_simulation::race_driver::StartBoost,
    pub(crate) item_parameters: Result<ItemParameters, &'static str>,
    pub(crate) scenario_config: serde_json::Value,
    pub(crate) story_routes: Vec<(u32, u32)>,
    pub(crate) story_fleet: Option<u32>,
    pub(crate) story_item_scenes: std::collections::BTreeMap<String, u32>,
    pub(crate) story_items_active: bool,
    pub(crate) story_use: bool,
    pub(crate) story_directions: Vec<u32>,
    pub(crate) story_held: u8,
    pub(crate) story_cancel: bool,
    pub(crate) story_steering: Option<crate::story::devil::Steering>,
    pub session: u32,
    pub race: u32,
    pub total_laps: u32,
    pub track_scene: u32,
    pub track_scene_nodes: usize,
    pub(crate) step_track_scene: bool,
    request_id: u32,
    pub(crate) input_binding: Option<Box<inputs::InputBinding>>,
    journal: Option<Box<inputs::Journal>>,
    entrants: Option<inputs::InputQueue>,
    #[cfg(feature = "desktop")]
    pub(crate) local_drivers: Vec<crate::session::live::DrivingInput>,
    // Only allocate on failure. A committed step must never be driven again.
    pending_delivery: Option<Box<Delivery>>,
    #[cfg(feature = "desktop")]
    pub(crate) retry_output_once: bool,
    #[cfg(all(feature = "desktop", test))]
    pub(crate) fail_finish_delivery: bool,
    invalid_reply: bool,
    pending_cancel: bool,
    packet: Vec<f64>,
    retain_audio_cues: bool,
    /// Reset on this advance, before desktop audio carries pending cues forward.
    pub(crate) advanced_reset: bool,
    road_sounds: Vec<Option<String>>,
    pub last: FrameObservation,
}

impl<E: RaceEngine> NativeSession<E> {
    pub fn new(
        engine: E,
        session: u32,
        race: u32,
        total_laps: u32,
        spawn_position: [f64; 3],
        track_scene: u32,
        track_scene_nodes: usize,
        step_track_scene: bool,
        road_sounds: Vec<Option<String>>,
    ) -> Self {
        let mut last = FrameObservation::default();
        last.position = spawn_position;
        Self {
            engine,
            item_start: Default::default(),
            item_parameters: Err("Missing kart item parameters"),
            scenario_config: serde_json::Value::Null,
            story_routes: vec![],
            story_fleet: None,
            story_item_scenes: Default::default(),
            story_items_active: false,
            story_use: false,
            story_directions: Vec::new(),
            story_held: 0,
            story_cancel: false,
            story_steering: None,
            session,
            race,
            total_laps,
            track_scene,
            track_scene_nodes,
            step_track_scene,
            request_id: 0,
            input_binding: None,
            journal: None,
            entrants: None,
            #[cfg(feature = "desktop")]
            local_drivers: Vec::new(),
            pending_delivery: None,
            #[cfg(feature = "desktop")]
            retry_output_once: false,
            #[cfg(all(feature = "desktop", test))]
            fail_finish_delivery: false,
            invalid_reply: false,
            pending_cancel: false,
            packet: Vec::new(),
            retain_audio_cues: false,
            advanced_reset: false,
            road_sounds,
            last,
        }
    }

    pub(crate) fn retain_audio_cues(&mut self) {
        self.retain_audio_cues = true;
    }

    fn carry_audio_cues(&mut self, obs: &mut FrameObservation) {
        if !self.retain_audio_cues {
            obs.map_audio_cues.clear();
        } else if self.last.revision.generation == obs.revision.generation {
            carry_audio_cues(&mut self.last, obs);
        }
    }

    fn ready(&self) -> Result<(), String> {
        if self.invalid_reply {
            return Err("Invalid committed reply, reopen the session".into());
        }
        if self.pending_delivery.is_some() {
            return Err(
                "Frame already committed, call retry_delivery before submitting input".into(),
            );
        }
        Ok(())
    }

    fn decoded(
        &mut self,
        result: Result<FrameObservation, String>,
    ) -> Result<FrameObservation, String> {
        result.map_err(|e| {
            // The frame ticket is in the missing payload. Guessing it could
            // acknowledge another delivery, so only teardown is safe here.
            self.invalid_reply = true;
            format!("Invalid committed reply, reopen the session: {e}")
        })
    }

    fn deliver(&mut self, delivery: Delivery) -> Result<(), String> {
        let result = self.try_deliver(delivery);
        #[cfg(feature = "desktop")]
        if self.retry_output_once && result.is_err() && self.pending_delivery.is_some() {
            // Resume at the failed output stage. Never repeat an accepted input.
            return self.retry_delivery().map(|_| ());
        }
        result.map_err(|e| format!("{e}. Use retry_delivery or reopen the session"))
    }

    fn try_deliver(&mut self, mut delivery: Delivery) -> Result<(), String> {
        let v = delivery.observation.revision;
        let result = (|| -> Result<(), String> {
            if matches!(delivery.stage, DeliveryStage::Velocity) {
                let values = self
                    .engine
                    .simulation_read(self.session, 1, 0, 0, 3, 3)
                    .map_err(|e| e.to_string())?;
                delivery.observation.velocity = values
                    .as_slice()
                    .try_into()
                    .map_err(|_| "expected three velocity components")?;
                delivery.stage = if delivery.restart {
                    DeliveryStage::RestartScene
                } else {
                    DeliveryStage::Acknowledge
                };
            }
            if matches!(delivery.stage, DeliveryStage::RestartScene) {
                self.update_track_scene(0., delivery.observation.position)?;
                delivery.stage = DeliveryStage::Acknowledge;
            }
            if matches!(delivery.stage, DeliveryStage::Acknowledge) {
                let accepted = self
                    .engine
                    .race_frame_acknowledge(
                        self.session,
                        self.race,
                        v.generation,
                        v.simulation,
                        true,
                    )
                    .map_err(|e| e.to_string())?;
                if !accepted {
                    return Err("receipt missing or already acknowledged".into());
                }
                if !delivery.present {
                    return Ok(());
                }
                delivery.stage = DeliveryStage::Present;
            }
            #[cfg(all(feature = "desktop", test))]
            if delivery.observation.finished && std::mem::take(&mut self.fail_finish_delivery) {
                return Err("injected finish output failure".into());
            }
            self.engine
                .race_engine_present(
                    self.session,
                    self.race,
                    v.generation,
                    v.simulation,
                    v.presentation,
                )
                .map_err(|e| e.to_string())?;
            Ok(())
        })();
        if let Err(e) = result {
            let stage = delivery.stage;
            self.pending_delivery = Some(Box::new(delivery));
            return Err(format!(
                "Committed frame {}/{} failed at {stage:?}: {e}",
                v.generation, v.simulation
            ));
        }
        if delivery.present {
            self.advanced_reset = delivery.observation.reset_kart_action;
        }
        if !delivery.restart {
            self.carry_audio_cues(&mut delivery.observation);
        }
        if let Some(journal) = &mut self.journal {
            journal.delivered(delivery.observation.velocity);
        }
        self.last = delivery.observation;
        Ok(())
    }

    /// Retry only the unfinished part of an already committed reply.
    /// No input, simulation, or successfully acknowledged event is replayed.
    pub fn retry_delivery(&mut self) -> Result<&FrameObservation, String> {
        let pending = self
            .pending_delivery
            .take()
            .ok_or("No pending frame delivery")?;
        self.try_deliver(*pending)
            .map_err(|e| format!("{e}. Use retry_delivery or reopen the session"))?;
        Ok(&self.last)
    }

    /// Mark that held engine input should be cancelled on the next advance.
    pub fn cancel_inputs(&mut self) {
        self.pending_cancel = true;
    }

    pub fn has_pending_cancel(&self) -> bool {
        self.pending_cancel
    }

    /// Forward a menu pause to the native lifecycle and request a fresh frame.
    pub(crate) fn toggle_menu_pause(&mut self, now_ms: f64) -> Result<(), String> {
        self.ready()?;
        let control = [0., now_ms, 0., self.last.time_ms, 0., 1.];
        let reply = self
            .engine
            .race_frame_control_binary(self.session, self.race, &control)
            .map_err(|err| err.to_string())?;
        let mut obs = self.decoded(decode_control_reply(&reply, &self.last))?;
        self.log_control(&control, reply)?;
        obs.velocity = self.last.velocity;
        // The personal result is emitted only once, before the field
        // settles if the primary driver crosses first.
        if obs.finished {
            obs.results = obs.results.or(self.last.results);
        }
        self.deliver(Delivery {
            stage: DeliveryStage::Acknowledge,
            observation: obs,
            restart: false,
            present: false,
        })
    }

    /// Begin the race lifecycle (countdown → racing).
    pub fn begin(&mut self) -> Result<(), String> {
        self.ready()?;
        self.engine
            .race_lifecycle_command(self.session, self.race, 1, &[])
            .map_err(|err| err.to_string())?;
        Ok(())
    }

    /// Attach the remaining starting positions to this native driver. Slot
    /// order is the same immutable order used by the authority and recorder.
    pub fn bind_roster(
        &mut self,
        roster: inputs::Roster,
        policy: inputs::Policy,
        positions: &[[f64; 3]],
    ) -> Result<(), String> {
        self.ready()?;
        if self.request_id != 0
            || self.entrants.is_some()
            || self.journal.is_some()
            || positions.len() + 1 != roster.entries().len()
        {
            return Err("Expected a fresh native race and matching starting grid".into());
        }
        let slots: Vec<_> = roster.entries().iter().map(|e| e.slot).collect();
        self.engine
            .race_attach_drivers(
                self.session,
                self.race,
                positions,
                &slots,
                self.step_track_scene && self.track_scene_nodes > 0,
            )
            .map_err(|e| e.to_string())?;
        self.entrants = Some(inputs::InputQueue::new(roster, policy));
        Ok(())
    }

    /// One transaction for every car. Only the local driver's observation
    /// uses the normal desktop delivery pipeline, including retry semantics.
    pub fn advance_batch(
        &mut self,
        inputs: &[inputs::StepInput],
    ) -> Result<&FrameObservation, String> {
        self.ready()?;
        if self.pending_cancel {
            return Err("Include cancellation in the input batch".into());
        }
        let queue = self.entrants.as_mut().ok_or("Bind a roster first")?;
        let batch = queue.freeze_batch(inputs)?;
        let primary = &batch[0];
        let peers: Vec<_> = batch[1..].iter().map(|v| v.frame().clone()).collect();
        self.invalid_reply = true;
        self.prepare_packet(primary.frame().now)?;
        self.engine
            .race_peer_inputs(self.session, self.race, &peers)
            .map_err(|e| e.to_string())?;
        primary.encode(&mut self.packet);
        self.advance_packet(None)
    }

    pub fn driver_frames(&mut self) -> Result<Vec<crate::RolloutFrame>, String> {
        self.engine
            .race_driver_frames(self.session, self.race)
            .map_err(|e| e.to_string())
    }

    /// Advance one race frame through the shared orchestrator binary hot path,
    /// acknowledging delivery and recording presentation revision.
    pub fn advance(
        &mut self,
        now_ms: f64,
        edges: &[InputEdge],
    ) -> Result<&FrameObservation, String> {
        self.advance_edges(
            now_ms,
            edges.iter().map(|edge| (edge.action, edge.down, None)),
        )
    }

    /// Advance with timestamped desktop edges for sub-frame input scheduling.
    pub fn advance_timed(
        &mut self,
        now_ms: f64,
        edges: &[TimedInputEdge],
    ) -> Result<&FrameObservation, String> {
        self.advance_edges(
            now_ms,
            edges
                .iter()
                .map(|edge| (edge.action, edge.down, Some(edge.event_at_ms))),
        )
    }

    fn update_track_scene(&mut self, now_ms: f64, position: [f64; 3]) -> Result<(), String> {
        if self.step_track_scene && self.track_scene_nodes > 0 {
            let values = track_scene_packet(self.track_scene_nodes, now_ms, position);
            self.engine
                .simulation_scene_resource(self.session, self.track_scene, 8, &values)
                .map_err(|err| err.to_string())?;
        }
        Ok(())
    }

    fn advance_edges(
        &mut self,
        now_ms: f64,
        edges: impl Iterator<Item = (u32, bool, Option<f64>)>,
    ) -> Result<&FrameObservation, String> {
        self.ready()?;
        if self.entrants.is_some() {
            return Err("Submit the complete race input batch".into());
        }
        self.prepare_packet(now_ms)?;
        let cancel = std::mem::take(&mut self.pending_cancel);
        #[cfg(feature = "desktop")]
        if !self.local_drivers.is_empty() {
            let mut packet = Vec::new();
            let mut peers = Vec::with_capacity(self.local_drivers.len());
            for driver in &mut self.local_drivers {
                let edges = driver.take_edges_through(now_ms);
                input_packet(
                    &mut packet,
                    now_ms,
                    cancel,
                    edges
                        .iter()
                        .map(|edge| (edge.action, edge.down, Some(edge.event_at_ms))),
                );
                peers.push(inputs::InputFrame::decode(&packet, false)?);
            }
            self.engine
                .race_peer_inputs(self.session, self.race, &peers)
                .map_err(|e| e.to_string())?;
        }
        let mut transformed;
        let mut edges = edges;
        let edges: &mut dyn Iterator<Item = _> = if let Some(effect) = &mut self.story_steering {
            transformed = effect
                .edges(self.last.elapsed_ms as u32, cancel, edges)
                .into_iter();
            &mut transformed
        } else {
            &mut edges
        };
        self.story_cancel = cancel;
        if cancel {
            self.story_held = 0;
        }
        let story_held = &mut self.story_held;
        let story_use = &mut self.story_use;
        let story_active = self.story_items_active;
        let directions = &mut self.story_directions;
        directions.clear();
        input_packet(
            &mut self.packet,
            now_ms,
            cancel,
            edges.filter(|(action, down, _)| {
                if story_active && !cancel && *down && *action <= action::BRAKE {
                    directions.push(*action);
                }
                if story_active && action::uses_item(*action) {
                    *story_use |= *down;
                    let bit = 1u8 << *action;
                    if *down {
                        *story_held |= bit;
                    } else {
                        *story_held &= !bit;
                    }
                    false
                } else {
                    true
                }
            }),
        );
        let input = self
            .journal
            .as_ref()
            .map(|j| j.local(&self.packet))
            .transpose()?;
        self.advance_packet(input)
    }

    fn prepare_packet(&mut self, now_ms: f64) -> Result<(), String> {
        self.update_track_scene(now_ms, self.last.position)?;
        self.request_id = self
            .request_id
            .checked_add(1)
            .ok_or("race frame request counter exhausted")?;
        Ok(())
    }

    fn advance_packet(
        &mut self,
        input: Option<inputs::StepInput>,
    ) -> Result<&FrameObservation, String> {
        let reply = self
            .engine
            .race_engine_advance_binary(self.session, self.race, self.request_id, &self.packet)
            .map_err(|err| err.to_string())?;
        self.invalid_reply = false;
        let mut obs = self.decoded(decode_race_reply_with_feedback(&reply, &self.last))?;
        if let (Some(journal), Some(input)) = (&mut self.journal, input) {
            journal.commit(
                inputs::Operation::Drive(input),
                reply,
                self.story_use,
                self.story_held,
            );
        }
        obs.gauge_full_revision = obs.gauge_full.then_some(obs.revision.simulation);
        if obs.finished && obs.revision.generation == self.last.revision.generation {
            obs.results = obs.results.or(self.last.results);
        }
        self.deliver(Delivery {
            stage: DeliveryStage::Velocity,
            observation: obs,
            restart: false,
            present: true,
        })?;
        Ok(&self.last)
    }

    /// Perform the shared engine's golden restart (reusing the admitted driver
    /// and returning cleanly to the start grid without recreating physics).
    pub fn restart(&mut self, now_ms: f64) -> Result<&FrameObservation, String> {
        self.ready()?;
        let delivery = self.restart_frame(now_ms)?;
        self.deliver(delivery)?;
        Ok(&self.last)
    }

    // Rollouts have no retry_delivery entry point. A committed but undelivered
    // restart must block every subsequent operation, including another reset.
    fn rollout_ready(&self) -> Result<(), String> {
        if self.pending_delivery.is_some() || self.invalid_reply {
            return Err("Incomplete restart, rebuild the rollout session".into());
        }
        Ok(())
    }

    fn restart_rollout(&mut self) -> Result<(), String> {
        self.rollout_ready()?;
        let delivery = self.restart_frame(0.)?;
        self.try_deliver(delivery)
            .map_err(|e| format!("{e}. Please rebuild the rollout session"))
    }

    fn restart_frame(&mut self, now_ms: f64) -> Result<Delivery, String> {
        self.clear_story()?;
        let control = [3.0, now_ms, 0.0, now_ms, 0.0];
        let reply = self
            .engine
            .race_frame_control_binary(self.session, self.race, &control)
            .map_err(|err| err.to_string())?;
        let obs = self.decoded(decode_race_reply(&reply))?;
        if let Some(queue) = &mut self.entrants {
            queue.restart();
        }
        self.log_control(&control, reply)?;
        Ok(Delivery {
            stage: DeliveryStage::Velocity,
            observation: obs,
            restart: true,
            present: false,
        })
    }

    /// A checkpoint reset suspends physics while preserving held driving inputs.
    pub fn request_reset(&mut self, now_ms: f64) -> Result<bool, String> {
        // Reset does not advance the lifecycle. Reuse the effective timestamp
        // just observed so the reset frame stays on the same display clock.
        self.ready()?;
        let control = [2.0, now_ms, 1.0, self.last.time_ms, 0.0];
        let reply = self
            .engine
            .race_frame_control_binary(self.session, self.race, &control)
            .map_err(|err| err.to_string())?;
        let accepted = control_has_action(&reply, 17.);
        let mut obs = self.decoded(decode_control_reply(&reply, &self.last))?;
        self.log_control(&control, reply)?;
        if accepted {
            obs.wrong_way_since = None;
        }
        self.deliver(Delivery {
            stage: DeliveryStage::Velocity,
            observation: obs,
            restart: false,
            present: false,
        })?;
        Ok(accepted)
    }

    /// Read the current kart's 4 wheel grounded flags from `a[218..222]` for
    /// telemetry / driving verification.
    pub fn wheel_hits(&mut self) -> [bool; 4] {
        match self.engine.simulation_read(self.session, 1, 0, 0, 218, 4) {
            Ok(words) if words.len() == 4 => [
                words[0] != 0.0,
                words[1] != 0.0,
                words[2] != 0.0,
                words[3] != 0.0,
            ],
            _ => [false; 4],
        }
    }

    /// Build the audio-driving frame from the latest race observation plus
    /// the audio edges acknowledged by the shared physics planner.
    pub fn audio_frame(&mut self, total_laps: u32, paused: bool, reset: bool) -> AudioFrame {
        let mut frame = AudioFrame::from_observation(&self.last, total_laps);
        frame.paused = paused;
        frame.reset = reset;
        if let Ok(raw) = self.engine.race_audio_extract(self.session) {
            if raw.len() >= 12 {
                frame.speed = raw[0].max(0.0);
                frame.collision = raw[1].max(0.0);
                frame.landing_strength = (raw[10] != 0.).then_some(raw[11]);
                frame.steering_collision = raw[2].max(0.0);
                frame.boost_state = raw[3].max(0.0) as u32;
                frame.dual_boost = raw[4] as u32;
                frame.charger = raw[7] != 0.;
                frame.exceed = raw[8] != 0.;
                frame.transforming = raw[9] == 1.;
                if let Some(&[charge, active, pressed]) = raw.get(12..15) {
                    frame.slipstream_charging = charge != 0.;
                    frame.draft_active = active != 0. || (charge == 0. && frame.draft_active);
                    frame.pressed = pressed != 0.;
                }
                frame.drifting = raw[5] != 0.0;
                let triangle = raw[6];
                if triangle >= 0.0 && triangle.is_finite() {
                    if let Some(Some(name)) = self.road_sounds.get(triangle as usize) {
                        frame.road_sound = Some(name.clone());
                    }
                }
            }
        }
        frame
    }

    /// End the simulation session cleanly.
    pub fn end(&mut self) {
        if let Err(error) = self.try_end() {
            eprintln!("Session teardown failed: {error}");
        }
    }

    fn clear_story(&mut self) -> Result<(), String> {
        for (pose, route) in self.story_routes.drain(..) {
            self.engine
                .story_route_drop(pose, route)
                .map_err(|e| e.to_string())?;
        }
        if let Some(id) = self.story_fleet.take() {
            self.engine
                .story_fleet_drop(id)
                .map_err(|e| e.to_string())?;
        }
        self.story_items_active = false;
        self.story_directions.clear();
        self.story_use = false;
        self.story_held = 0;
        self.story_cancel = false;
        self.story_steering = None;
        Ok(())
    }
    pub fn try_end(&mut self) -> Result<(), String> {
        self.clear_story()?;
        self.engine
            .simulation_end(self.session)
            .map_err(|e| e.to_string())?;
        self.pending_delivery = None;
        Ok(())
    }
}

fn carry_audio_cues(previous: &mut FrameObservation, next: &mut FrameObservation) {
    next.reset_kart_action |= previous.reset_kart_action;
    previous.map_audio_cues.append(&mut next.map_audio_cues);
    next.map_audio_cues = std::mem::take(&mut previous.map_audio_cues);
}

fn decode_control_reply(
    reply: &[f64],
    previous: &FrameObservation,
) -> Result<FrameObservation, String> {
    let mut obs = decode_race_reply_with_feedback(reply, previous)?;
    // A control reply may still expose the previous step's receipt at a new revision.
    obs.gauge_full_revision = previous.gauge_full_revision.filter(|_| obs.gauge_full);
    Ok(obs)
}

fn control_has_action(reply: &[f64], action: f64) -> bool {
    let Some(count) = reply
        .get(45)
        .copied()
        .filter(|count| count.is_finite() && *count >= 0.)
    else {
        return false;
    };
    let count = count as usize;
    let Some(actions) = reply.get(46..46usize.saturating_add(count.saturating_mul(5))) else {
        return false;
    };
    actions.chunks_exact(5).any(|row| row[0] == action)
}

fn input_packet(
    packet: &mut Vec<f64>,
    now_ms: f64,
    cancel: bool,
    edges: impl Iterator<Item = (u32, bool, Option<f64>)>,
) {
    packet.clear();
    packet.extend([now_ms, if cancel { 1.0 } else { 0.0 }, 0.0]);
    // Each call supplies either all timed or all untimed edges. An empty
    // desktop frame uses the same three-word packet as a headless frame.
    for (action, down, time) in edges {
        if time.is_some() && packet.len() == 3 {
            packet.push(f64::NEG_INFINITY);
        }
        packet.extend([f64::from(action), if down { 1.0 } else { 0.0 }]);
        packet.extend(time);
    }
}

pub(crate) fn countdown_seconds(phase: u32, step: u32) -> u32 {
    if phase <= 1 {
        4u32.saturating_sub(step).min(3)
    } else {
        0
    }
}

fn decode_race_reply(reply: &[f64]) -> Result<FrameObservation, String> {
    decode_race_reply_with_feedback(reply, &FrameObservation::default())
}

fn decode_race_reply_with_feedback(
    reply: &[f64],
    previous: &FrameObservation,
) -> Result<FrameObservation, String> {
    if reply.len() < 46 {
        return Err(format!(
            "truncated race binary reply ({} words)",
            reply.len()
        ));
    }
    let elapsed_ms = reply[5];
    let life = &reply[6..21];
    if !(0.0..=((reply.len() - 46) / 5) as f64).contains(&reply[45]) || reply[45].fract() != 0. {
        return Err("invalid frame action count".into());
    }
    let action_count = reply[45] as usize;
    let base = 46 + action_count * 5;
    if reply.len() < base + 74 {
        return Err(format!(
            "truncated projected frame ({} < {})",
            reply.len(),
            base + 74
        ));
    }
    let p = &reply[base..];
    let phase = life[0] as u32;
    let countdown_step = life[1] as u32;
    let same_race = p[2] as u32 == previous.revision.generation;
    let mut lap_action = previous
        .lap_action
        .filter(|_| same_race && !matches!(phase, 3 | 4));
    let mut wrong_way_since = previous.wrong_way_since.filter(|_| same_race);
    let mut finish_outcome = previous.finish_outcome.filter(|_| same_race);
    let mut reset_kart_action = false;
    for action in reply[46..base].chunks_exact(5) {
        use openkart_race_hud::finish::FinishOutcome;
        match action[0] {
            10. => {
                finish_outcome = Some(if action[1] != 0. {
                    FinishOutcome::BeatTarget
                } else {
                    FinishOutcome::MissedTarget
                })
            }
            11. => lap_action = Some(("finallap", p[5])),
            12. => {
                let name = match action[1] {
                    2. => "2lap",
                    3. => "3lap",
                    4. => "4lap",
                    5. => "5lap",
                    _ => continue,
                };
                lap_action = Some((name, p[5]));
            }
            17. => reset_kart_action = true,
            _ => {}
        }
    }
    let effects = p
        .get(74usize.saturating_add(p[71] as usize)..)
        .and_then(|tail| tail.get(..(p[72] as usize).saturating_mul(6)))
        .ok_or("truncated projected frame effects")?;
    for effect in effects.chunks_exact(6).filter(|effect| effect[0] == 11.) {
        wrong_way_since = (effect[2] == 1.).then_some(effect[1]);
    }
    let mut map_audio_cues = Vec::new();
    let map_offset = 74 + p[71] as usize + effects.len();
    let map_words = (p[73] as usize).saturating_mul(6);
    let map_events = p
        .get(map_offset..map_offset.saturating_add(map_words))
        .ok_or("truncated projected map effects")?;
    for event in map_events.chunks_exact(6) {
        match event[0] {
            6. => map_audio_cues.push((event[2] as u32, event[3] as u32)),
            7. if event[3] == 1. => map_audio_cues.push((event[2] as u32, 0)),
            _ => {}
        }
    }
    if reset_kart_action {
        wrong_way_since = None;
    }
    let countdown_seconds = countdown_seconds(phase, countdown_step);
    let mask = p[6] as u32;
    let booster_sequence = if mask & (1 << 27) != 0 {
        Some(
            *p.get(map_offset + map_events.len())
                .ok_or("truncated booster HUD event")? as u32,
        )
    } else {
        None
    };
    let finished = phase == 3 || phase == 4 || life[3] > 0.0;
    let route_lap = p[9] as i32;
    let life_lap = life[6] as u32;
    Ok(FrameObservation {
        time_ms: p[5],
        elapsed_ms: elapsed_ms.max(0.0),
        phase,
        countdown_step,
        countdown_start_ms: openkart_race_hud::presentation::CountdownDisplay::scheduled_start(
            phase,
            countdown_step,
            life[2],
        ),
        countdown_seconds,
        best_lap_ms: life[5].max(0.0),
        results: results_from_actions(&reply[46..base]),
        results_complete: life[11] != 0.,
        section: p[8] as u32,
        route_lap,
        lap: life_lap.max(route_lap.max(1) as u32),
        local_distance: p[10],
        completed_distance: p[11],
        continuous_distance: p[12],
        position: [p[13], p[14], p[15]],
        velocity: [0.0; 3],
        forward: [p[16], p[17], p[18]],
        right: [p[19], p[20], p[21]],
        up: [p[22], p[23], p[24]],
        booster_state: p[31] as u32,
        dashboard: projected_dashboard(p, mask, booster_sequence),
        speed_kmh: p[40].max(0.0),
        gauge_ratio: p[41].clamp(0.0, 1.0),
        wheel_contact: (mask & 1) != 0,
        slots: [p[47], p[48], p[49]],
        small_boost_ready: Some(mask & (1 << 18) != 0),
        gauge_full: mask & (1 << 22) != 0,
        gauge_full_revision: None,
        slot_reordered: mask & (1 << 20) != 0,
        slot_window_start_ms: p[50],
        slot_count: (p[7] as u32).clamp(1, 3),
        slot_disabled: [
            (mask & (1 << 23)) != 0,
            (mask & (1 << 24)) != 0,
            (mask & (1 << 25)) != 0,
        ],
        finished,
        finish_outcome,
        lap_action,
        wrong_way_since: wrong_way_since.filter(|_| !finished),
        reset_kart_action,
        map_audio_cues,
        revision: FrameRevision {
            generation: p[2] as u32,
            simulation: p[3] as u32,
            presentation: p[4] as u32,
        },
    })
}

pub(super) fn results_from_actions(
    actions: &[f64],
) -> Option<openkart_race_hud::orchestrator::RaceResults> {
    actions
        .chunks_exact(5)
        .find(|action| action[0] == 13.)
        .map(|action| openkart_race_hud::orchestrator::RaceResults {
            finish_ms: action[1],
            whole_race_best_ms: action[3],
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projected_feedback_survives_followup_frames_and_clears_on_exit_or_retry() {
        let mut entry = vec![0.; 46];
        entry[45] = 1.;
        entry.extend([12., 2., 0., 0., 0.]);
        let mut frame = [0.; 74];
        frame[2] = 1.;
        frame[5] = 700.;
        frame[71] = 1.;
        frame[72] = 2.;
        entry.extend(frame);
        entry.extend([123., 4., 600., 0., 0., 0., 0., 11., 650., 1., 0., 0., 0.]);
        let obs = decode_race_reply(&entry).unwrap();
        assert_eq!(obs.lap_action, Some(("2lap", 700.)));
        assert_eq!(obs.wrong_way_since, Some(650.));

        let mut next = vec![0.; 46];
        frame[71] = 0.;
        frame[72] = 0.;
        next.extend(frame);
        let retained = decode_race_reply_with_feedback(&next, &obs).unwrap();
        assert_eq!(retained.lap_action, obs.lap_action);
        assert_eq!(retained.wrong_way_since, obs.wrong_way_since);

        next[46 + 72] = 1.;
        assert!(decode_race_reply_with_feedback(&next, &obs).is_err());
        next.extend([11., 800., 0., 0., 0., 0.]);
        let cleared = decode_race_reply_with_feedback(&next, &obs).unwrap();
        assert_eq!(cleared.wrong_way_since, None);
        next[46 + 2] = 2.;
        let retried = decode_race_reply_with_feedback(&next, &obs).unwrap();
        assert_eq!(retried.lap_action, None);
    }

    #[test]
    fn final_lap_and_finish_music_use_the_lifecycle_actions() {
        use openkart_race_hud::finish::FinishOutcome;
        let mut reply = vec![0.; 125];
        reply[45] = 1.;
        reply[46] = 11.;
        reply[51 + 5] = 2500.;
        let final_lap = decode_race_reply(&reply).unwrap();
        assert_eq!(final_lap.lap_action, Some(("finallap", 2500.)));

        reply[6] = 3.;
        reply[46] = 10.;
        reply[47] = 1.;
        let finish = decode_race_reply_with_feedback(&reply, &final_lap).unwrap();
        assert_eq!(finish.lap_action, None);
        assert_eq!(finish.finish_outcome, Some(FinishOutcome::BeatTarget));

        reply[47] = 0.;
        let finish = decode_race_reply(&reply).unwrap();
        assert_eq!(finish.finish_outcome, Some(FinishOutcome::MissedTarget));
    }

    #[test]
    fn tacho1_projected_events_decode_start_and_cancel_with_the_same_tick() {
        let mut reply = vec![0.; 46 + 74];
        let base = 46;
        reply[base + 6] = ((1 << 27) | (1 << 17)) as f64;
        reply[base + 64] = 1234.;
        reply[base + 65] = 2400.;
        assert!(decode_race_reply(&reply).is_err());
        reply.push(7.);
        let start = decode_race_reply(&reply)
            .unwrap()
            .dashboard
            .booster_hud_event
            .unwrap();
        assert_eq!(
            (start.sequence, start.at_ms, start.duration_ms),
            (7, 1234, Some(2400))
        );

        reply[base + 6] = (1 << 27) as f64;
        *reply.last_mut().unwrap() = 8.;
        let cancel = decode_race_reply(&reply)
            .unwrap()
            .dashboard
            .booster_hud_event
            .unwrap();
        assert_eq!(
            (cancel.sequence, cancel.at_ms, cancel.duration_ms),
            (8, 1234, None)
        );
    }

    #[test]
    fn countdown_and_instant_boost_follow_the_same_binary_receipt() {
        use crate::session::{Event, Observer, Topics};
        let (mut o, mut events) = Observer::with_topics(
            false,
            Topics {
                hud: Some(1),
                ..Default::default()
            },
        );
        let mut reply = [0.; 120];
        reply[6..9].copy_from_slice(&[1., 2., 5000.]);
        for (t, ready) in [(2100., false), (2102., true), (2104., false)] {
            reply[46 + 5] = t;
            reply[46 + 6] = if ready { f64::from(1 << 18) } else { 0. };
            let frame = decode_race_reply(&reply).unwrap();
            o.hud(&frame, t + 100.);
        }
        drop(o);
        for (t, ready) in [(2100., false), (2102., true), (2104., false)] {
            let Some(Event::Hud {
                immediate: true,
                snapshot,
                ..
            }) = events.next()
            else {
                panic!()
            };
            assert_eq!(snapshot.countdown_start_sim_ms, Some(2100.));
            assert_eq!(snapshot.go_sim_ms, Some(5100.));
            assert_eq!(snapshot.countdown_remaining_ms, Some(5000. - t));
            assert_eq!(snapshot.small_boost_ready, Some(ready));
        }
    }

    #[test]
    fn control_replies_keep_the_producing_gauge_revision() {
        let already_played = Some(7);
        let previous = FrameObservation {
            gauge_full: true,
            gauge_full_revision: already_played,
            ..Default::default()
        };
        let mut reply = [0.; 120];
        reply[46 + 3] = 8.;
        reply[46 + 6] = f64::from(1u32 << 22);
        let controlled = decode_control_reply(&reply, &previous).unwrap();
        assert_eq!(controlled.revision.simulation, 8);
        assert_eq!(controlled.gauge_full_after(None), already_played);
        assert_eq!(controlled.gauge_full_after(already_played), None);

        reply[46 + 6] = 0.;
        let released = decode_control_reply(&reply, &controlled).unwrap();
        assert_eq!(released.gauge_full_after(None), None);
    }

    #[test]
    fn audio_cues_survive_a_replaced_observation_until_presented() {
        let mut reply = vec![0.; 46 + 5 + 74];
        reply[45] = 1.;
        reply[46] = 17.;
        reply[51 + 73] = 3.;
        reply.extend([
            6., 100., 2., 5., 0., 0., 7., 102., 2., 1., 0., 0., 7., 103., 2., 0., 0., 0.,
        ]);
        let mut first = decode_race_reply(&reply).unwrap();
        let mut recovered = decode_race_reply(&[0.; 120]).unwrap();
        assert!(!recovered.reset_kart_action);
        carry_audio_cues(&mut first, &mut recovered);
        assert!(std::mem::take(&mut recovered.reset_kart_action));
        assert_eq!(
            std::mem::take(&mut recovered.map_audio_cues),
            [(2, 5), (2, 0)]
        );
        let mut next = decode_race_reply(&[0.; 120]).unwrap();
        carry_audio_cues(&mut recovered, &mut next);
        assert!(!next.reset_kart_action && next.map_audio_cues.is_empty());
    }

    #[test]
    fn reset_action_17_restores_the_automatic_reset_cue_and_clears_wrong_way() {
        let previous = FrameObservation {
            wrong_way_since: Some(650.0),
            ..Default::default()
        };
        let mut reply = vec![0.0; 46 + 5 + 74];
        reply[45] = 1.0;
        reply[46] = 17.0;
        let observation = decode_race_reply_with_feedback(&reply, &previous).unwrap();
        assert!(observation.reset_kart_action);
        assert_eq!(observation.wrong_way_since, None);
    }

    #[test]
    fn simulation_clock_preserves_all_elapsed_time_across_high_refresh_and_hitches() {
        let mut clock = SimulationClock::new();
        // 144 Hz: 144 frames * (1000 / 144) ms = 1000 ms wall time.
        let frame_144hz = 1000.0 / 144.0;
        for _ in 0..144 {
            let _ = clock.accumulate(frame_144hz);
        }
        let total = clock.sim_ms() + clock.accumulator_ms();
        assert!((total - 1000.0).abs() < 1e-9, "dropped wall time: {total}");
        assert!(clock.accumulator_ms() < SimulationClock::SUBSTEP_MS);
        assert_eq!(clock.render_remainder_ms(), clock.accumulator_ms());

        // HT+ catches up at most 500 ms; P872 keeps the original 1000 ms budget.
        let mut ht = SimulationClock::with_max_frame_advance(500.0);
        assert_eq!(ht.accumulate(700.0), Some(500.0));
        assert_eq!(ht.accumulator_ms(), 200.0);
        assert_eq!(ht.accumulate(16.0), Some(716.0));
        assert!(ht.accumulator_ms() < 1e-9);

        let mut p872 = SimulationClock::with_max_frame_advance(1000.0);
        assert_eq!(p872.accumulate(1200.0), Some(1000.0));
        assert_eq!(p872.accumulator_ms(), 200.0);
        assert_eq!(p872.max_frame_advance_ms(), 1000.0);
    }

    #[test]
    fn event_timestamps_map_into_unpaused_simulation_time() {
        let mut clock = SimulationClock::new();
        assert_eq!(clock.accumulate(24.0), Some(24.0));
        assert_eq!(clock.event_time_ms(0.75, true), 24.75);
        assert_eq!(clock.event_time_ms(30.0, false), 24.0);
    }

    #[test]
    fn desktop_input_packet_preserves_subframe_event_time() {
        let mut packet = Vec::new();
        input_packet(
            &mut packet,
            40.0,
            false,
            [(action::FORWARD, true, Some(39.25))].into_iter(),
        );
        assert_eq!(
            packet,
            vec![40.0, 0.0, 0.0, f64::NEG_INFINITY, 2.0, 1.0, 39.25]
        );

        input_packet(
            &mut packet,
            42.0,
            true,
            [(action::FORWARD, false, None)].into_iter(),
        );
        assert_eq!(packet, vec![42.0, 1.0, 0.0, 2.0, 0.0]);
        input_packet(&mut packet, 44.0, false, std::iter::empty());
        assert_eq!(packet, vec![44.0, 0.0, 0.0]);
    }

    #[test]
    fn reset_control_detects_only_an_emitted_reset_action() {
        let mut reply = vec![0.; 120];
        reply[45] = 1.;
        reply[46] = 16.;
        assert!(!control_has_action(&reply, 17.));
        reply[46] = 17.;
        assert!(control_has_action(&reply, 17.));
        reply[45] = 2.;
        reply.truncate(50);
        assert!(!control_has_action(&reply, 17.));
    }
}

// Fixed projected-frame prefix, validated by decode_race_reply.
fn projected_dashboard(
    p: &[f64],
    mask: u32,
    booster_sequence: Option<u32>,
) -> openkart_race_hud::tachometer::Input {
    use openkart_race_hud::tachometer::{BoosterHudEvent, Collision, Exceed, Input};
    let flag = |n: u32| mask & (1u32 << n) != 0;
    Input {
        frame_tick_ms: p[5] as u32,
        // Play1S subtracts this offset. The panel clock already excludes pauses.
        source_tick_ms: 0,
        state_code: p[31] as u32,
        display_speed: p[40].max(0.),
        main_ratio: p[41],
        instant_ratio: p[42],
        wall_compensation_event_id: p[43] as u32,
        instant_interpolation_ms: p[44],
        team_ratio: p[45],
        team_booster: flag(7),
        auto_charge_low_speed: p[51],
        inc_gauge: flag(9),
        draft_on: flag(10),
        animation_state: p[52] as u32,
        dual_booster_mode: p[53] as u32,
        dual_booster_state: Some(p[54] as u32),
        booster_unlimited: p[55] as f32 == 1.,
        team_settled_at_ms: p[56] as u32,
        collision: Collision {
            crash: flag(11),
            charging: flag(12),
            timer_enabled: flag(13),
            collision_anchor_ms: p[57] as u32,
            refill_anchor_ms: p[58] as u32,
            cooldown_ms: p[59] as u32,
        },
        exceed: Exceed {
            active: flag(1),
            usable: flag(14),
            full: flag(15),
            usable_threshold_ratio: Some(p[60]),
        },
        wall_clock_ms: p[5] as u32,
        charger: openkart_race_hud::tachometer::ChargeInput {
            count: p[61] as u32,
            capacity: p[62] as u32,
            active: flag(16),
            duration_ms: p[63] as u32,
        },
        normal_booster: flag(17).then_some((p[64] as u32, p[65] as u32)),
        booster_hud_event: booster_sequence.map(|sequence| BoosterHudEvent {
            sequence,
            at_ms: p[64] as u32,
            duration_ms: flag(17).then_some(p[65] as u32),
        }),
        ..Input::default()
    }
}

/// Dedicated, thread-local training owner. Static courses use the typed
/// lifecycle directly. Animated courses retain the full scene update path.
pub struct RolloutSession {
    inner: crate::HeadlessSession,
    last: openkart_race_engine::RolloutFrame,
}

pub struct RolloutSnapshot {
    state: openkart_race_engine::RolloutCheckpoint,
    last: openkart_race_engine::RolloutFrame,
}

impl RolloutSession {
    pub(crate) fn new(
        mut inner: crate::HeadlessSession,
        course: &mut openkart_race_engine::SharedCourse,
    ) -> Self {
        // Training reads driving events directly and never plays road audio.
        inner.road_sounds = Vec::new();
        inner.engine.prepare_rollout(
            course,
            (!inner.step_track_scene && inner.track_scene_nodes > 0).then_some(inner.track_scene),
        );
        Self {
            inner,
            last: Default::default(),
        }
    }
    pub fn last(&self) -> &openkart_race_engine::RolloutFrame {
        &self.last
    }
    pub fn restart(&mut self) -> Result<(), String> {
        self.inner.restart_rollout()?;
        self.last = Default::default();
        Ok(())
    }
    pub fn advance(
        &mut self,
        now_ms: f64,
        edges: &[InputEdge],
    ) -> Result<&openkart_race_engine::RolloutFrame, String> {
        let s = &mut self.inner;
        s.rollout_ready()?;
        // Scene sampling needs the previous pose, including the spawn pose
        // on the first step. Static courses have no scene work.
        s.update_track_scene(now_ms, s.last.position)?;
        input_packet(
            &mut s.packet,
            now_ms,
            false,
            edges.iter().map(|e| (e.action, e.down, None)),
        );
        self.last = s
            .engine
            .advance_rollout(s.session, s.race, &s.packet, self.last.wrong_way)
            .map_err(|e| e.to_string())?;
        s.last.position = self.last.position;
        Ok(&self.last)
    }
    pub fn sample_ahead<const N: usize>(
        &mut self,
        distances: [f64; N],
    ) -> Result<[Option<[f64; 3]>; N], String> {
        self.inner.rollout_ready()?;
        self.inner
            .engine
            .sample_ahead(self.inner.session, distances)
            .map_err(|e| e.to_string())
    }
    pub fn snapshot(&self) -> Result<RolloutSnapshot, String> {
        let s = &self.inner;
        s.rollout_ready()?;
        if s.step_track_scene {
            return Err("Dynamic scenes cannot be checkpointed".into());
        }
        let state = s
            .engine
            .capture_rollout(s.session, s.race)
            .map_err(|e| e.to_string())?;
        Ok(RolloutSnapshot {
            state,
            last: self.last,
        })
    }
    pub fn restore(&mut self, snapshot: &RolloutSnapshot) -> Result<(), String> {
        let s = &mut self.inner;
        s.rollout_ready()?;
        s.engine
            .restore_rollout(s.session, s.race, &snapshot.state)
            .map_err(|e| e.to_string())?;
        self.last = snapshot.last;
        Ok(())
    }
}

#[cfg(test)]
mod delivery_tests {
    use super::*;
    use crate::host::engine::DeliveryProbe;

    #[test]
    fn incomplete_rollout_restart_requires_rebuilding_without_replaying() {
        let engine = DeliveryProbe {
            fail: "simulation_read",
            ..Default::default()
        };
        let mut s = NativeSession::new(engine, 1, 1, 1, [4.; 3], 0, 0, false, vec![]);
        let error = s.restart_rollout().unwrap_err();
        assert!(error.contains("Velocity") && error.contains("injected"));
        s.engine.fail = "";
        for message in [
            error,
            s.rollout_ready().unwrap_err(),
            s.restart_rollout().unwrap_err(),
        ] {
            assert!(message.contains("rebuild the rollout session"));
            assert!(!message.contains("retry_delivery"));
        }
        assert_eq!(
            s.engine.calls,
            ["race_frame_control_binary", "simulation_read"]
        );
    }

    #[test]
    fn retry_only_repeats_the_failed_stage() {
        for failed in [
            "simulation_read",
            "race_frame_acknowledge",
            "reject",
            "race_engine_present",
        ] {
            let engine = DeliveryProbe {
                fail: failed,
                ..Default::default()
            };
            let mut s = NativeSession::new(engine, 1, 1, 1, [4.; 3], 0, 0, false, vec![]);
            assert!(s.advance(16., &[]).unwrap_err().contains("retry_delivery"));
            assert_eq!(s.last.position, [4.; 3]);
            assert!(s.advance(32., &[]).is_err());
            assert!(s.restart(0.).is_err());
            assert!(s.request_reset(0.).is_err());
            s.engine.fail = "";
            assert_eq!(s.retry_delivery().unwrap().velocity, [1., 2., 3.]);
            assert!(s.retry_delivery().is_err());
            let mut expected = vec![
                "race_engine_advance_binary",
                "simulation_read",
                "race_frame_acknowledge",
                "race_engine_present",
            ];
            let retry = if failed == "reject" {
                "race_frame_acknowledge"
            } else {
                failed
            };
            expected.insert(expected.iter().position(|v| *v == retry).unwrap(), retry);
            assert_eq!(s.engine.calls, expected);
        }
    }
}
