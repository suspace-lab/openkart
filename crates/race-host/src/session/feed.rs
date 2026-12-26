//! A producer supplies committed race frames to the normal desktop presentation.
//! The renderer never advances the field a second time or invents a result.
use super::{Action, FieldStatus};
use crate::{FrameObservation, Race, RolloutFrame};
use openkart_race_hud::orchestrator::RaceResults;
use std::time::{Duration, Instant};

/// Frames stay in starting order. A receipt lists the final rank at each
/// slot, with None for a driver who did not finish.
#[cfg_attr(test, derive(Clone))]
pub struct FieldUpdate {
    pub step: u32,
    pub frames: Vec<RolloutFrame>,
    pub receipt: Option<Vec<Option<u8>>>,
    pub status: FieldStatus,
}

pub trait RaceFeed: Send + Sync {
    /// Required even for clients without item play. Resolve media before
    /// start, then expose the admitted manifest before the first frame.
    fn bind_grid(&mut self, _grid: &crate::authority::GridBinding) -> Result<(), String> {
        Ok(())
    }
    /// Names in starting order, available before graphics loading.
    fn nicknames(&self) -> &[String] {
        &[]
    }
    /// Count only ready drivers, never spectators.
    fn lobby_ready(&self) -> Option<(u8, u8)> {
        None
    }
    /// Host loading budget, if the room has published its deadline.
    fn lobby_remaining(&self) -> Option<Duration> {
        None
    }
    fn item_teams(&self) -> bool;
    fn item_boxes(&self) -> Option<&[[f64; 3]]>;
    fn manifest(&self) -> Option<&crate::authority::Manifest>;
    /// Start preparing a returning driver during graphics loading.
    /// The first poll signals that the display can handle live input.
    fn reconnecting(&self) -> bool {
        false
    }
    fn start(&mut self) -> Result<(), String>;
    fn drive(&mut self, action: Action) -> Result<(), String>;
    fn reset(&mut self) -> Result<(), String>;
    fn poll(&mut self) -> Result<Option<FieldUpdate>, String>;
}

// One subscription follows one admitted race. Reconnecting the transport
// or replacing the display bank must not re-arm its opening sound.
#[derive(Default)]
pub(crate) struct OpeningCue {
    consumed: bool,
}

impl OpeningCue {
    pub(crate) fn observe(
        &mut self,
        items: &mut crate::item_media::ItemMedia,
        obs: &FrameObservation,
    ) {
        if !self.consumed && items.opening_elapsed(obs).is_some() {
            self.consumed = true;
            if obs.countdown_step == 2 {
                items.cues.push("opening-slot".into());
            }
        }
    }
}

pub(crate) struct PeerVisual {
    pub assets: crate::VisualAssets,
    pub display: crate::host::bootstrap::PeerKart,
    pub pet: Option<crate::host::race_equipment::RacePetModel>,
    pub flying: Option<crate::host::race_equipment::RacePetModel>,
    pub kart: Option<u16>,
}

pub(crate) struct Subscription {
    pub peers: Vec<PeerVisual>,
    pub opening_cue: OpeningCue,
    source: Box<dyn RaceFeed>,
    grid: crate::authority::GridBinding,
    admitted: Option<crate::authority::Manifest>,
    pub item_teams: bool,
    pub boxes: Option<Vec<[f64; 3]>>,
    pub items: Option<crate::item_media::ItemMedia>,
    pub count: usize,
    pub slot: Option<usize>,
    held: Action,
    started: Option<Instant>,
    last: Option<u32>,
    pub drifting: bool,
    pub status: FieldStatus,
}

impl Race {
    /// A spectator starts at the first car and never submits input.
    pub fn follow_field(
        &mut self,
        count: usize,
        slot: Option<usize>,
        source: impl RaceFeed + 'static,
    ) -> Result<(), String> {
        self.follow_field_with_peers(count, slot, source, std::iter::empty())
    }

    /// Peer models follow the same order as projected frames (focus omitted).
    pub fn follow_field_with_peers(
        &mut self,
        count: usize,
        slot: Option<usize>,
        mut source: impl RaceFeed + 'static,
        peers: impl Iterator<Item = Result<crate::PreparedRace, String>>,
    ) -> Result<(), String> {
        let item_race = source.item_boxes().is_some();
        if item_race && self.loadout.kart_item_id.is_none() {
            return Err("Missing kart item identity and item media".into());
        }
        if !(1..=8).contains(&count)
            || slot.is_some_and(|i| i >= count)
            || self.feed.is_some()
            || self.story.is_some()
            || self.ghost_playback.is_some()
            || !self.local_drivers.is_empty()
            || self.recording_allowed
            || self.export_path.is_some()
        {
            return Err(
                "Expected a fresh field with valid seats and local records disabled".into(),
            );
        }
        let mut visuals = Vec::new();
        let mut selections = Vec::new();
        let mut rigid = Vec::new();
        let mut vehicles = Vec::new();
        let road = openkart_race_engine::SharedRoad::default();
        for peer in peers {
            let mut race = peer?.0;
            if race.ids[0] != self.ids[0] || selections.len() >= count - 1 {
                return Err("Invalid display peer".into());
            }
            race.grid_digests(&road)?;
            selections.push(race.frozen_grid()?);
            if let crate::RaceSource::Content(c) = race.source {
                let data = c.scene.ok_or("Missing peer scene")?;
                data.check_generation(&c.inputs)
                    .map_err(|e| e.to_string())?;
                vehicles.push(c.inputs.vehicle);
                rigid.push(data);
                continue;
            }
            let mut assets = race
                .legacy_mut()?
                .visuals
                .take()
                .ok_or("Missing peer models")?;
            // Keep only one copy of the course graph for device recreation.
            if let Some(focus) = self.legacy()?.visuals.as_ref() {
                assets.track.graph = focus.track.graph.clone();
            }
            let display = crate::host::bootstrap::peer_kart(&mut race)?;
            let (pet, flying) = race
                .equipment
                .map(|e| (e.pet, e.flying_pet))
                .unwrap_or_default();
            visuals.push(PeerVisual {
                display,
                assets,
                pet,
                flying,
                kart: race.loadout.kart_item_id,
            });
        }
        if !selections.is_empty()
            && (selections.len() + 1 != count
                || (if self.content().is_some() {
                    rigid.len()
                } else {
                    visuals.len()
                }) != selections.len())
        {
            return Err("Incomplete display grid".into());
        }
        let focus = if selections.is_empty() {
            0
        } else {
            slot.unwrap_or(0)
        };
        self.grid_digests(&road)?;
        selections.insert(focus, self.frozen_grid()?);
        let mut rows = selections.into_iter();
        let mut grid = rows.next().unwrap();
        for row in rows {
            grid.push(row)?;
        }
        if item_race && visuals.iter().any(|peer| peer.kart.is_none()) {
            return Err("missing peer kart identity".into());
        }
        // Shared vehicles have no peer rows, but still occupy every grid slot.
        // Independent vehicles must be checked in starting order, not focus order.
        let positions = if let Some(c) = self.content() {
            let slots = (0..count as u8).collect::<Vec<_>>();
            if vehicles.is_empty() {
                c.inputs
                    .course
                    .grid(&c.inputs.vehicle, &slots)
                    .map_err(|e| e.to_string())?;
                None
            } else {
                Some(c.grid_positions(&slots, focus, &vehicles)?)
            }
        } else {
            None
        };
        source.bind_grid(&grid)?;
        if let crate::RaceSource::Content(c) = &mut self.source {
            c.projected_grid = positions;
            c.peers = rigid;
        }
        self.refresh_best = false;
        self.origin.input_source = if slot.is_some() {
            "network"
        } else {
            "spectator"
        };
        self.feed = Some(Subscription {
            peers: visuals,
            opening_cue: OpeningCue::default(),
            grid,
            admitted: None,
            item_teams: source.item_teams(),
            boxes: source.item_boxes().map(<[_]>::to_vec),
            items: None,
            source: Box::new(source),
            count,
            slot,
            held: Action::default(),
            started: None,
            last: None,
            drifting: false,
            status: FieldStatus::default(),
        });
        Ok(())
    }

    pub(crate) fn driver_names(&self) -> Result<Vec<String>, String> {
        let names = self.feed.as_ref().map_or(&[][..], |f| f.source.nicknames());
        let local = self
            .competition
            .record_metadata()
            .map(|m| m.player_name.as_str());
        (0..=self.other_drivers())
            .map(|slot| {
                if self.feed.is_none() && slot == 0 {
                    crate::rider_nickname(local.unwrap_or_default()).map(str::to_owned)
                } else {
                    crate::room_nickname(slot, names.get(slot).map_or("", String::as_str))
                }
            })
            .collect()
    }

    pub(crate) fn other_drivers(&self) -> usize {
        self.feed
            .as_ref()
            .map_or(self.local_drivers.len(), |s| s.count - 1)
    }
}

impl Subscription {
    /// Admitted team IDs in starting grid order, independent of camera focus.
    pub(crate) fn teams(&self) -> Option<&[u8]> {
        self.admitted.as_ref()?.roster.teams()
    }

    pub(crate) fn waiting(&self) -> bool {
        self.last.is_none()
    }

    pub(crate) fn lobby_ready(&self) -> Option<(u8, u8)> {
        self.source.lobby_ready()
    }

    pub(crate) fn waiting_seconds(&self) -> Option<u32> {
        if !self.waiting() {
            return None;
        }
        waiting_seconds(self.started?.elapsed(), self.source.lobby_remaining()?)
    }

    pub fn resume_during_mount(&mut self) -> Result<(), String> {
        if self.slot.is_some() && self.source.reconnecting() {
            self.start()?;
        }
        Ok(())
    }

    pub fn start(&mut self) -> Result<(), String> {
        if self.started.is_none() {
            self.source.start()?;
            self.started = Some(Instant::now());
        }
        Ok(())
    }

    pub fn release(&mut self) -> Result<(), String> {
        if self.held != Action::default() {
            self.held = Action::default();
            self.source.drive(self.held)?;
        }
        Ok(())
    }

    fn submit_controls(&mut self, input: &mut super::live::DrivingInput) -> Result<(), String> {
        for edge in input.take_edges_through(f64::INFINITY) {
            if self.slot.is_some() {
                self.held.apply_edge(edge.action, edge.down);
                self.source.drive(self.held)?;
            }
        }
        Ok(())
    }

    pub fn request_reset(&mut self, input: &mut super::live::DrivingInput) -> Result<bool, String> {
        if self.slot.is_none() || self.started.is_none() {
            return Ok(false);
        }
        // Keep earlier key transitions ahead of this request, even when
        // the next display frame has not been drawn yet.
        self.submit_controls(input)?;
        self.source.reset()?;
        Ok(true)
    }

    pub fn poll(
        &mut self,
        input: &mut super::live::DrivingInput,
    ) -> Result<Option<FieldUpdate>, String> {
        self.submit_controls(input)?;
        let Some(mut update) = self.source.poll()? else {
            return Ok(None);
        };
        let focus = self.slot.unwrap_or(0);
        if update.frames.len() != self.count || self.last.is_some_and(|last| update.step < last) {
            return Err("Invalid roster or stale race update".into());
        }
        let manifest = self
            .source
            .manifest()
            .ok_or("Missing admitted race manifest")?;
        if let Some(first) = &self.admitted {
            first.validate(manifest)?;
        } else {
            // Check the actual media after resolving course markers. Comparing
            // requested box counts would miss moves and reorderings.
            let layout = self
                .items
                .as_ref()
                .map(|media| crate::items::layout_digest(media.cubes.iter().map(|cube| cube.pos)));
            self.grid.validate_display(manifest, layout)?;
            self.admitted = Some(manifest.clone());
        }
        let team = manifest
            .roster
            .teams()
            .and_then(|ids| ids.get(focus))
            .copied();
        if manifest.roster.entries().len() != self.count
            || self.item_teams != manifest.rules.teams.is_some()
            || update.status.team != team
            || self.boxes.is_some() != manifest.rules.items.is_some()
            || update.status.item_view.is_some() != manifest.rules.items.is_some()
        {
            return Err("Presentation disagrees with admitted teams or items".into());
        }
        if let Some(ranks) = &update.receipt {
            validate_receipt(ranks, &update.frames)?;
            update.frames[focus].phase = 4;
        }
        // Keep status in grid order alongside the receipt as the camera moves
        // its driver to the front of the projected vehicle frames below.
        if update.status.dnf[self.count..]
            .iter()
            .any(|&retired| retired)
            || update
                .frames
                .iter()
                .zip(update.status.dnf)
                .any(|(frame, retired)| retired && frame.finish_ms.is_some())
        {
            return Err("Invalid field retirement status".into());
        }
        self.last = Some(update.step);
        self.status = std::mem::take(&mut update.status);
        if let (Some(bank), Some(view)) = (&mut self.items, self.status.item_view.take()) {
            if !view.validate(self.count, update.step, bank.cubes.len()) {
                return Err("Invalid field item presentation".into());
            }
            let now = view.now;
            for (i, f) in update.frames.iter_mut().enumerate() {
                bank.poses[i] = crate::item_media::kart_pose(f.position, f.right, f.forward, f.up);
                bank.positions[i] = f.position;
                f.slot_count = u32::from(view.capacity[i].max(1));
                (f.slots, f.slot_disabled) = view.slots[i];
            }
            // A rebuilt media bank can outlive the first admitted baseline.
            bank.set_water_teams(manifest.roster.teams());
            bank.spectator = self.slot.is_none();
            bank.accept_view(view, now);
        }
        // Keep the mounted primary actor first. Spectator camera selection
        // does not change this roster or the server's seat numbering.
        update.frames[..=focus].rotate_right(1);
        self.drifting = update.frames[0].drifting;
        Ok(Some(update))
    }
}

// The local delay gates the message, not the deadline. A late join must
// not grant the room another full loading window.
fn waiting_seconds(waited: Duration, remaining: Duration) -> Option<u32> {
    (waited.as_millis() > 9_000).then(|| remaining.as_millis().div_ceil(1000) as u32)
}

fn validate_receipt(ranks: &[Option<u8>], frames: &[RolloutFrame]) -> Result<(), String> {
    let mut ordered: Vec<_> = ranks.iter().flatten().copied().collect();
    ordered.sort_unstable();
    if ranks.len() != frames.len()
        || !ordered.iter().copied().eq(1..=ordered.len() as u8)
        || ranks
            .iter()
            .zip(frames)
            .any(|(rank, f)| rank.is_some() != f.finish_ms.is_some())
    {
        return Err("Invalid field receipt".into());
    }
    Ok(())
}

impl FrameObservation {
    pub(crate) fn project(&mut self, frame: &RolloutFrame, step: u32, settled: bool) {
        self.time_ms = frame.time_ms;
        self.elapsed_ms = frame.elapsed_ms;
        self.phase = frame.phase;
        self.countdown_step = frame.countdown_step;
        self.countdown_start_ms = frame.countdown_start_ms;
        self.countdown_seconds =
            crate::host::session::countdown_seconds(frame.phase, frame.countdown_step);
        self.position = frame.position;
        self.velocity = frame.velocity;
        self.forward = frame.forward;
        self.right = frame.right;
        self.up = frame.up;
        self.section = frame.section;
        self.local_distance = frame.local_distance;
        self.completed_distance = frame.completed_distance;
        self.best_lap_ms = frame.best_lap_ms;
        self.slot_count = frame.slot_count.clamp(1, 3);
        self.slot_disabled = frame.slot_disabled;
        self.slot_window_start_ms = frame.slot_window_start_ms;
        self.lap = frame.lap;
        self.continuous_distance = frame.continuous_distance;
        self.speed_kmh = frame.speed_kmh;
        self.gauge_ratio = frame.gauge_ratio;
        self.slots = frame.slots;
        self.booster_state = frame.booster_state;
        self.small_boost_ready = Some(frame.small_boost_ready);
        self.wheel_contact = frame.wheel_contact;
        self.reset_kart_action = frame.reset_kart_action;
        self.dashboard.frame_tick_ms = frame.time_ms as u32;
        self.dashboard.display_speed = frame.speed_kmh;
        self.dashboard.state_code = frame.booster_state;
        self.dashboard.main_ratio = frame.gauge_ratio;
        self.dashboard.draft_on = frame.draft.hud_active;
        let team = frame.team_nitro.unwrap_or_default();
        self.dashboard.team_booster = frame.team_nitro.is_some();
        self.dashboard.team_ratio = team.ratio;
        self.dashboard.team_settled_at_ms = team.settled_at_ms;
        self.wrong_way_since = frame
            .wrong_way
            .then(|| self.wrong_way_since.unwrap_or(frame.time_ms));
        self.finished = frame.finish_ms.is_some();
        self.results_complete = settled;
        self.results = frame.finish_ms.map(|finish_ms| RaceResults {
            finish_ms,
            whole_race_best_ms: finish_ms,
        });
        // Projected cars have no personal-best target. The room supplies
        // the outcome only when it commits the entire field.
        self.finish_outcome = None;
        self.revision.simulation = step;
        self.revision.presentation = step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_countdown_only_appears_after_nine_seconds_and_uses_the_host_budget() {
        let left = Duration::from_millis(2_001);
        for ms in [8_999, 9_000] {
            assert_eq!(waiting_seconds(Duration::from_millis(ms), left), None);
        }
        let waited = Duration::from_millis(9_001);
        for (ms, second) in [(2_001, 3), (2_000, 2), (1, 1), (0, 0)] {
            assert_eq!(
                waiting_seconds(waited, Duration::from_millis(ms)),
                Some(second)
            );
        }
    }

    #[test]
    fn content_projection_replaces_mini_boost_feedback_even_at_the_same_step() {
        let mut obs = FrameObservation::default();
        // A local forecast can change between two authoritative steps.
        for (ready, booster_state) in [(true, 0), (false, 2), (true, 0), (false, 0)] {
            let frame = RolloutFrame {
                small_boost_ready: ready,
                booster_state,
                ..Default::default()
            };
            obs.project(&frame, 310, false);
            assert_eq!(obs.small_boost_ready, Some(ready));
            assert_eq!(obs.booster_state, booster_state);
        }
    }

    #[test]
    fn draft_hud_reads_the_display_flag_and_clears_a_corrected_forecast() {
        let mut obs = FrameObservation::default();
        for (scale, charging, hud_active) in [
            (1.15, true, false),
            (1.15, false, true),
            (1., false, true),
            (1., false, false),
        ] {
            let frame = RolloutFrame {
                draft: crate::DraftOutput {
                    scale,
                    charging,
                    hud_active,
                },
                ..Default::default()
            };
            obs.project(&frame, 371, false);
            assert_eq!(obs.dashboard.draft_on, hud_active);
        }
    }

    #[test]
    fn a_receipt_covers_each_slot_once_and_preserves_dnf() {
        let winner = RolloutFrame {
            finish_ms: Some(120.),
            ..Default::default()
        };
        let frames = [RolloutFrame::default(), winner];
        assert!(validate_receipt(&[None, Some(1)], &frames).is_ok());
        assert!(validate_receipt(&[None, Some(2)], &frames).is_err());
        assert!(validate_receipt(&[Some(1), Some(1)], &[winner, winner]).is_err());
        assert!(validate_receipt(&[None, None], &frames).is_err());
        assert!(validate_receipt(&[None], &frames[..1]).is_ok());
    }
}
