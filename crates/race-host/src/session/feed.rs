//! A producer supplies committed race frames to the normal desktop presentation.
//! The renderer never advances the field a second time or invents a result.
use super::{Action, FieldStatus};
use crate::{FrameObservation, Race, RolloutFrame};
use openkart_race_hud::{finish::FinishOutcome, orchestrator::RaceResults};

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
    fn item_teams(&self) -> bool;
    fn item_boxes(&self) -> Option<&[[f64; 3]]>;
    fn manifest(&self) -> Option<&crate::authority::Manifest>;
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
        items: &mut crate::story::items::ItemMedia,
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
    selection: crate::match_rules::MatchRules,
}

pub(crate) struct Subscription {
    pub peers: Vec<PeerVisual>,
    pub opening_cue: OpeningCue,
    source: Box<dyn RaceFeed>,
    track: String,
    selection: crate::match_rules::MatchRules,
    admitted: Option<crate::authority::Manifest>,
    pub item_teams: bool,
    pub boxes: Option<Vec<[f64; 3]>>,
    pub items: Option<crate::story::items::ItemMedia>,
    pub count: usize,
    pub slot: Option<usize>,
    held: Action,
    started: bool,
    last: Option<u32>,
    pub drifting: bool,
    pub status: FieldStatus,
}

impl Race {
    /// A spectator follows the first car and never submits input.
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
        source: impl RaceFeed + 'static,
        peers: impl Iterator<Item = Result<crate::PreparedRace, String>>,
    ) -> Result<(), String> {
        if self.content().is_some()
            && (count < 2 || source.item_teams() || source.item_boxes().is_some())
        {
            return Err("Content rooms require 2–8 slots without items or teams".into());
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
        for peer in peers {
            self.legacy()?;
            let mut race = peer?.0;
            if race.ids[0] != self.ids[0] || visuals.len() >= count - 1 {
                return Err("Invalid display peer".into());
            }
            let selection = crate::match_rules::MatchRules::solo(&race);
            let mut assets = race
                .legacy_mut()?
                .visuals
                .take()
                .ok_or("Missing peer models")?;
            // Keep only one copy of the course graph for device recreation.
            if let Some(focus) = self.legacy()?.visuals.as_ref() {
                assets.track.graph = focus.track.graph.clone();
            }
            let display = crate::host::bootstrap::peer_kart(&mut race, assets.kart.root())?;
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
                selection,
            });
        }
        if !visuals.is_empty() && visuals.len() + 1 != count {
            return Err("Incomplete display grid".into());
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
            track: self.ids[0].clone(),
            selection: crate::match_rules::MatchRules::solo(self),
            admitted: None,
            item_teams: source.item_teams(),
            boxes: source.item_boxes().map(<[_]>::to_vec),
            items: None,
            source: Box::new(source),
            count,
            slot,
            held: Action::default(),
            started: false,
            last: None,
            drifting: false,
            status: FieldStatus::default(),
        });
        Ok(())
    }

    pub(crate) fn other_drivers(&self) -> usize {
        self.feed
            .as_ref()
            .map_or(self.local_drivers.len(), |s| s.count - 1)
    }
}

impl Subscription {
    pub fn start(&mut self) -> Result<(), String> {
        if !self.started {
            self.source.start()?;
            self.started = true;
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
        if self.slot.is_none() || !self.started {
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
            if self.peers.len() != manifest.rules.peers.len() {
                return Err("Display roster differs from admission".into());
            }
            let mut ordered = self.peers.iter().map(|p| &p.selection).collect::<Vec<_>>();
            // A shared loadout has one selection regardless of camera seat.
            ordered.insert(if ordered.is_empty() { 0 } else { focus }, &self.selection);
            let mut selection = ordered[0].clone();
            for (row, admitted) in ordered[1..].iter().zip(&manifest.rules.peers) {
                selection.peers.push(crate::match_rules::PeerRules {
                    kart: row.kart.clone(),
                    source: row.source.clone(),
                    era: row.era,
                    vehicle: admitted.vehicle,
                });
            }
            manifest.validate_presentation(&self.track, &selection, layout)?;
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
        self.last = Some(update.step);
        self.status = std::mem::take(&mut update.status);
        if let (Some(bank), Some(view)) = (&mut self.items, self.status.item_view.take()) {
            if !view.validate(self.count, update.step, bank.cubes.len()) {
                return Err("Invalid field item presentation".into());
            }
            let now = view.now;
            for (i, f) in update.frames.iter_mut().enumerate() {
                bank.poses[i] =
                    crate::story::items::kart_pose(f.position, f.right, f.forward, f.up);
                bank.positions[i] = f.position;
                f.slot_count = u32::from(view.capacity[i].max(1));
                (f.slots, f.slot_disabled) = view.slots[i];
            }
            // A rebuilt media bank can outlive the first admitted baseline.
            bank.set_water_teams(manifest.roster.teams());
            bank.spectator = self.slot.is_none();
            bank.accept_view(view, now);
        }
        // Keep the camera actor first only at the presentation boundary.
        update.frames[..=focus].rotate_right(1);
        self.drifting = update.frames[0].drifting;
        Ok(Some(update))
    }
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
        self.wrong_way_since = frame
            .wrong_way
            .then(|| self.wrong_way_since.unwrap_or(frame.time_ms));
        self.finished = frame.finish_ms.is_some();
        self.results_complete = settled;
        self.results = frame.finish_ms.map(|finish_ms| RaceResults {
            finish_ms,
            whole_race_best_ms: finish_ms,
        });
        self.finish_outcome = frame
            .finish_ms
            .map(|ms| FinishOutcome::against_best(ms, None));
        self.revision.simulation = step;
        self.revision.presentation = step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
