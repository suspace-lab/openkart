//! Shared logical driving protocol. No I/O, keyboard codes or policy features.
use crate::{action, InputEdge, RolloutFrame, RolloutSession};
use serde::Serialize;

#[cfg(feature = "desktop")]
pub mod feed;
#[cfg(feature = "desktop")]
pub(crate) mod live;
mod observe;
#[cfg(feature = "desktop")]
pub mod remote;
mod telemetry;
pub use observe::{Event, Events, Observer, Progress, Terminal, SAMPLE_INTERVAL_MS};
pub use telemetry::{Edge, Hud, Origin, Settlement, Topics};

#[cfg(feature = "desktop")]
pub use openkart_race_engine::preview::Preview;

/// Independently requested, process-local outputs for a single race.
#[derive(Default)]
#[cfg(feature = "desktop")]
pub struct Outputs {
    pub hosted: Option<([u32; 2], u32)>,
    pub remote: Option<remote::Remote>,
    pub observer: Option<Observer>,
    pub preview: Option<Preview>,
}

pub const SCHEMA: &str = "openkart.drive/1";

pub const DISTANCES: [f64; 4] = [10., 25., 50., 100.];
pub const WIDTH: usize = 32 + 4 * DISTANCES.len();

/// Public result fields, indexed by original grid seat. None means unreported.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResultDetail {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guild: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rp: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lucci: Option<u32>,
}

/// Public room data for the camera driver, in the authority's scoring order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FieldStatus {
    pub perfect: Option<bool>,
    pub details_by_seat: Vec<ResultDetail>,
    /// Accepted time since the first finish, shared by HUD and audio.
    pub finish_count_ms: Option<u32>,
    /// Confirmed drafting state for the listener. Vehicle frames may predict it.
    pub draft: crate::DraftOutput,
    /// Retired drivers at the accepted step, in starting grid order.
    pub dnf: [bool; 8],
    pub item_view: Option<crate::items::ItemView>,
    pub item: Option<crate::items::Item>,
    pub team: Option<u8>,
    pub scores: Vec<crate::TeamScore>,
}

/// Held buttons. Changes become edges on the first tick of a repeat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Action {
    pub left: bool,
    pub right: bool,
    pub forward: bool,
    pub brake: bool,
    pub drift: bool,
    pub boost: bool,
    pub swap: bool,
    pub instant_boost: bool,
}

impl Action {
    /// Packed logical controls used by both the C binding and session events.
    pub fn from_mask(mask: u8) -> Self {
        Self {
            forward: mask & 1 != 0,
            brake: mask & 2 != 0,
            left: mask & 4 != 0,
            right: mask & 8 != 0,
            drift: mask & 16 != 0,
            boost: mask & 32 != 0,
            instant_boost: mask & 64 != 0,
            swap: mask & 128 != 0,
        }
    }

    pub fn mask(self) -> u8 {
        [
            self.forward,
            self.brake,
            self.left,
            self.right,
            self.drift,
            self.boost,
            self.instant_boost,
            self.swap,
        ]
        .into_iter()
        .enumerate()
        .fold(0, |mask, (i, held)| mask | (u8::from(held) << i))
    }

    /// Apply the same logical edges that were submitted to the host.
    pub fn apply_edge(&mut self, key: u32, down: bool) {
        match key {
            action::FORWARD => self.forward = down,
            action::BRAKE => self.brake = down,
            action::LEFT => self.left = down,
            action::RIGHT => self.right = down,
            action::DRIFT => self.drift = down,
            action::BOOST => self.boost = down,
            action::INSTANT_BOOST => self.instant_boost = down,
            action::SWAP_SLOT => self.swap = down,
            _ => {}
        }
    }

    /// Digital controls only. Positive steering turns right, negative throttle brakes.
    pub fn from_axes(steer: f32, throttle: f32) -> Self {
        Self {
            left: steer < -0.5,
            right: steer > 0.5,
            forward: throttle > 0.5,
            brake: throttle < -0.5,
            ..Self::default()
        }
    }

    pub fn edges(self, previous: Self, out: &mut [InputEdge; 8]) -> &[InputEdge] {
        let buttons = [
            (action::LEFT, self.left, previous.left),
            (action::RIGHT, self.right, previous.right),
            (action::FORWARD, self.forward, previous.forward),
            (action::BRAKE, self.brake, previous.brake),
            (action::DRIFT, self.drift, previous.drift),
            (action::BOOST, self.boost, previous.boost),
            (action::SWAP_SLOT, self.swap, previous.swap),
            (
                action::INSTANT_BOOST,
                self.instant_boost,
                previous.instant_boost,
            ),
        ];
        let mut len = 0;
        // Release the previous direction before pressing its opposite.
        for down in [false, true] {
            for (action, current, held) in buttons {
                if current == down && current != held {
                    out[len] = InputEdge { action, down };
                    len += 1;
                }
            }
        }
        &out[..len]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Observation {
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub forward: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub speed_kmh: f32,
    pub lap: u32,
    pub section: u32,
    pub distance: f32,
    pub slots: [f32; 3],
    pub gauge: f32,
    pub booster_state: u32,
    pub grounded: bool,
    pub wrong_way: bool,
    pub finished: bool,
    pub drifting: bool,
    pub crashes: u32,
    pub phase: u32,
    pub elapsed_ms: f32,
    pub reset_kart: bool,
    /// Displacement along (right, up, forward), or None for a route gap.
    pub ahead: [Option<[f32; 3]>; DISTANCES.len()],
}

fn body_coordinates(f: &RolloutFrame, point: [f64; 3]) -> [f32; 3] {
    [f.right, f.up, f.forward].map(|axis| {
        (0..3)
            .map(|i| (point[i] - f.position[i]) * axis[i])
            .sum::<f64>() as f32
    })
}

impl Observation {
    pub fn read(session: &mut RolloutSession) -> Result<Self, String> {
        let points = session.sample_ahead(DISTANCES)?;
        Ok(Self::project(session.last(), points))
    }

    pub fn project(f: &RolloutFrame, points: [Option<[f64; 3]>; DISTANCES.len()]) -> Self {
        let narrow = |x: f64| x as f32;
        Self {
            position: f.position.map(narrow),
            velocity: f.velocity.map(narrow),
            forward: f.forward.map(narrow),
            right: f.right.map(narrow),
            up: f.up.map(narrow),
            speed_kmh: f.speed_kmh as f32,
            lap: f.lap,
            section: f.section,
            distance: f.continuous_distance as f32,
            slots: f.slots.map(narrow),
            gauge: f.gauge_ratio as f32,
            booster_state: f.booster_state,
            grounded: f.wheel_contact,
            wrong_way: f.wrong_way,
            finished: f.finish_ms.is_some(),
            drifting: f.drifting,
            crashes: f.crashes,
            phase: f.phase,
            elapsed_ms: f.elapsed_ms as f32,
            reset_kart: f.reset_kart_action,
            ahead: points.map(|p| p.map(|p| body_coordinates(f, p))),
        }
    }

    pub fn row(&self) -> [f32; WIDTH] {
        let mut row = [0.; WIDTH];
        for (dst, src) in row[..15].chunks_exact_mut(3).zip([
            self.position,
            self.velocity,
            self.forward,
            self.right,
            self.up,
        ]) {
            dst.copy_from_slice(&src);
        }
        row[15..32].copy_from_slice(&[
            self.speed_kmh,
            self.lap as f32,
            self.section as f32,
            self.distance,
            self.slots[0],
            self.slots[1],
            self.slots[2],
            self.gauge,
            self.booster_state as f32,
            self.grounded.into(),
            self.wrong_way.into(),
            self.finished.into(),
            self.drifting.into(),
            self.crashes as f32,
            self.phase as f32,
            self.elapsed_ms,
            self.reset_kart.into(),
        ]);
        for (dst, point) in row[32..].chunks_exact_mut(4).zip(self.ahead) {
            if let Some([x, y, z]) = point {
                dst.copy_from_slice(&[x, y, z, 1.]);
            }
        }
        row
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// Actual number of ticks advanced by this call.
    pub advanced: u32,
    /// Transitions during this call, including intermediate ticks.
    pub drift_starts: u32,
    pub collisions: u32,
    pub ticks: u32,
    pub terminated: bool,
    pub truncated: bool,
    pub finish_ms: Option<f64>,
}

impl Status {
    /// Begin a new delivery interval while preserving episode totals.
    pub fn clear_deltas(&mut self) {
        self.advanced = 0;
        self.drift_starts = 0;
        self.collisions = 0;
    }

    /// Count transitions on every advance, including frames between two
    /// observations. A finish takes precedence over the host's time limit.
    #[inline]
    pub fn record(
        &mut self,
        previous: &mut (bool, u32),
        frame: &RolloutFrame,
        advanced: bool,
        limit: bool,
    ) {
        if advanced {
            self.advanced += 1;
            self.ticks += 1;
        }
        self.drift_starts += u32::from(!previous.0 && frame.drifting);
        self.collisions += frame.crashes.saturating_sub(previous.1);
        *previous = (frame.drifting, frame.crashes);
        self.finish_ms = frame.finish_ms;
        self.terminated = frame.finish_ms.is_some();
        self.truncated = limit && !self.terminated;
    }

    /// Stable tail of the raw C observation, in ABI order.
    pub fn row(self) -> [f32; 7] {
        [
            self.advanced as _,
            self.ticks as _,
            self.collisions as _,
            self.drift_starts as _,
            self.terminated.into(),
            self.truncated.into(),
            self.finish_ms.unwrap_or_default() as _,
        ]
    }

    pub fn done(self) -> bool {
        self.terminated || self.truncated
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub observation: Observation,
    pub status: Status,
}

#[cfg(test)]
pub(crate) fn trace_action(obs: Observation, tick: u32) -> Action {
    let x = obs.ahead[1]
        .or(obs.ahead[0])
        .or(obs.ahead[2])
        .unwrap_or_default()[0];
    Action {
        forward: tick > 0,
        left: x > 2.,
        right: x < -2.,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_masks_round_trip_without_reordering_the_c_abi() {
        for mask in 0..=u8::MAX {
            let next = Action::from_mask(mask);
            assert_eq!(next.mask(), mask);
            let mut previous = Action::from_mask(!mask);
            let mut edges = [InputEdge::default(); 8];
            for edge in next.edges(previous, &mut edges) {
                previous.apply_edge(edge.action, edge.down);
            }
            assert_eq!(previous, next);
        }
        assert_eq!(Action::from_axes(-1., 1.).mask(), 5);
        assert!(Action::from_mask(64).instant_boost);
        assert!(Action::from_mask(128).swap);
    }

    #[test]
    fn quantization_and_edges_preserve_button_changes() {
        let mut edges = [InputEdge::default(); 8];
        let a = Action::from_axes(1., 1.);
        let b = Action::from_axes(-1., 1.);
        assert_eq!(Action::from_axes(-0.5, 0.5), Action::default());
        assert!(a.right && a.forward && b.left);
        assert!(Action::from_axes(0., -1.).brake);
        assert!(a.edges(a, &mut edges).is_empty());
        assert_eq!(
            b.edges(a, &mut edges),
            &[
                InputEdge {
                    action: action::RIGHT,
                    down: false
                },
                InputEdge {
                    action: action::LEFT,
                    down: true
                },
            ]
        );
    }

    #[test]
    fn body_coordinates_translate_then_project() {
        let frame = RolloutFrame {
            position: [1., 2., 3.],
            right: [0., 0., -1.],
            forward: [1., 0., 0.],
            up: [0., 1., 0.],
            ..Default::default()
        };
        assert_eq!(body_coordinates(&frame, [5., 8., 10.]), [-7., 6., 4.]);
    }
}
