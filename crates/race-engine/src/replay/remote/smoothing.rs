// main's bounded prediction and post-contact display filter. Gameplay poses are
// authoritative; actor/camera presentation reads the separate resident display.
use super::relay::{relay_exp, relay_normalize, relay_slerp, RelayPose};
use super::{grounding, vector, Axis, Remote, Snapshot, V};
use crate::actor_math::f;
use crate::replay::{error, events::ContactFootprint};
use openkart_simulation::kart_basis::{basis, quaternion};
use serde::Serialize;
use serde_json::Value;

pub(in crate::replay) struct DisplayOptions {
    bypass_smoothing: bool,
    grounding: bool,
}

impl DisplayOptions {
    pub(in crate::replay) fn from_wire(options: &Value) -> Self {
        Self {
            bypass_smoothing: options["smoothing"] == false
                || options["bypass"] == true
                || options["locked"] == true,
            grounding: options["grounding"] == true,
        }
    }
}

#[derive(Default)]
pub(super) struct Quality {
    ages: Vec<f64>,
    gaps: Vec<f64>,
    last: Option<f64>,
    horizon: f64,
    sequence: Option<u32>,
    sequence_gaps: u64,
    receipts: u64,
    errors: Vec<f64>,
    offsets: Vec<f64>,
    corrections: u64,
    snaps: u64,
    pub(super) exhausted: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct QualityReport {
    receipts: u64,
    sequence_gaps: u64,
    age_p50: f64,
    age_p95: f64,
    age_p99: f64,
    gap_p50: f64,
    gap_p95: f64,
    gap_p99: f64,
    prediction_ms: f64,
    correction_p95: f64,
    display_offset_p95: f64,
    corrections: u64,
    snaps: u64,
    exhausted_frames: u64,
}

impl Quality {
    fn push(rows: &mut Vec<f64>, v: f64) {
        rows.push(v);
        if rows.len() > 64 {
            rows.remove(0);
        }
    }
    fn percentile(rows: &[f64], p: f64) -> f64 {
        let mut rows = rows.to_vec();
        rows.sort_by(f64::total_cmp);
        if rows.is_empty() {
            0.
        } else {
            rows[((rows.len() as f64 * p).floor() as usize).min(rows.len() - 1)]
        }
    }
    pub(super) fn receive(&mut self, tick: f64, at: f64) {
        if let Some(last) = self.last {
            Self::push(&mut self.gaps, (at - last).max(0.));
        }
        self.last = Some(at);
        self.receipts += 1;
        Self::push(&mut self.ages, (at - tick).max(0.));
        let target =
            (Self::percentile(&self.ages, 0.9) + Self::percentile(&self.gaps, 0.9).max(64.) + 20.)
                .clamp(150., 600.);
        self.horizon = if target > self.horizon {
            target
        } else {
            self.horizon * 0.95 + target * 0.05
        };
    }
    pub(super) fn sequence(&mut self, s: u32) {
        if let Some(old) = self.sequence {
            self.sequence_gaps += s.wrapping_sub(old).saturating_sub(1) as u64;
        }
        self.sequence = Some(s);
    }
    pub(super) fn prediction(&self, snapshot: Option<&Snapshot>, relay: bool) -> f64 {
        let horizon = self.horizon.max(150.).round();
        let unstable = snapshot.is_some_and(|p| {
            p.is_kinematic()
                && (p.reset_started_at.is_some()
                    || vector(&p.angular_velocity)
                        .is_ok_and(|v| openkart_simulation::app_runtime::hypot3(v) > 2.)
                    || p.presentation
                        .as_ref()
                        .and_then(Option::as_ref)
                        .and_then(|presentation| presentation.collision_strength)
                        .unwrap_or(0.)
                        > 0.)
        });
        if unstable {
            horizon.min((self.ages.last().copied().unwrap_or(0.) + 80.).max(150.))
        } else {
            horizon.max(if relay { 150. } else { 250. })
        }
    }
    pub(super) fn report(&self) -> QualityReport {
        QualityReport {
            receipts: self.receipts,
            sequence_gaps: self.sequence_gaps,
            age_p50: Self::percentile(&self.ages, 0.5),
            age_p95: Self::percentile(&self.ages, 0.95),
            age_p99: Self::percentile(&self.ages, 0.99),
            gap_p50: Self::percentile(&self.gaps, 0.5),
            gap_p95: Self::percentile(&self.gaps, 0.95),
            gap_p99: Self::percentile(&self.gaps, 0.99),
            prediction_ms: self.horizon.max(150.).round(),
            correction_p95: Self::percentile(&self.errors, 0.95),
            display_offset_p95: Self::percentile(&self.offsets, 0.95),
            corrections: self.corrections,
            snaps: self.snaps,
            exhausted_frames: self.exhausted,
        }
    }
}
#[derive(Default)]
pub(super) struct Display {
    pub(super) pose: Option<RelayPose>,
    tick: Option<f64>,
    anchor: u64,
    revision: Option<f64>,
    offset: V,
    pub(super) rotation: Option<[f64; 4]>,
    remaining: f64,
}

pub(super) struct DisplayFrame {
    time: f64,
    revision: f64,
    bypass: bool,
    limit: f64,
}

impl DisplayFrame {
    pub(super) fn from_words(words: &[f64]) -> Result<Self, String> {
        let &[time, revision, bypass, limit] = words else {
            return Err(error("Invalid remote presentation frame"));
        };
        Ok(Self {
            time,
            revision,
            bypass: bypass != 0.,
            limit,
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DisplayState {
    position: V,
    velocity: V,
    angular_velocity: V,
    rotation: [Axis; 3],
}

impl Remote {
    fn raw_pose(&self) -> Option<RelayPose> {
        if self.previous.is_none() && self.relay.as_ref().and_then(|r| r.pose.as_ref()).is_none() {
            return None;
        }
        Some(
            self.relay
                .as_ref()
                .and_then(|r| r.pose.clone())
                .unwrap_or(RelayPose {
                    position: self.position,
                    velocity: self.velocity,
                    angular: self.angular,
                    rotation: self.rotation,
                }),
        )
    }
    pub(super) fn advance_display(&mut self, frame: DisplayFrame) -> Result<bool, String> {
        let DisplayFrame {
            time,
            revision,
            bypass,
            limit,
        } = frame;
        let limit = if self
            .last_contact
            .or_else(|| self.relay.as_ref().and_then(|r| r.contact_at))
            .is_some_and(|at| time - at <= 64.)
        {
            0.
        } else {
            limit.max(0.)
        };
        let Some(raw) = self.raw_pose() else {
            return Ok(false);
        };
        let d = &mut self.display;
        if d.tick.is_some_and(|t| time < t) {
            return Err(error("Remote presentation clock moved backwards"));
        }
        if d.tick == Some(time) {
            return Ok(true);
        }
        let dt = d.tick.map_or(0., |t| time - t);
        let target = relay_normalize(quaternion(raw.rotation));
        let mut snapped = false;
        let mut correction = 0.;
        if d.pose.is_none() || bypass || d.revision != Some(revision) || dt > 500. {
            d.offset = [0.; 3];
            d.remaining = 0.;
            d.rotation = Some(target);
            snapped = true;
        } else if d.anchor != self.anchor {
            let old = d.pose.as_ref().unwrap();
            let offset = std::array::from_fn(|i| {
                old.position[i] + old.velocity[i] * dt / 1000. - raw.position[i]
            });
            correction = openkart_simulation::app_runtime::hypot3(offset);
            let previous = relay_normalize(quaternion(old.rotation));
            let dot = previous
                .iter()
                .zip(target)
                .map(|(a, b)| a * b)
                .sum::<f64>()
                .abs()
                .clamp(-1., 1.);
            if correction > 8. || 2. * dot.acos() > std::f64::consts::FRAC_PI_2 {
                d.offset = [0.; 3];
                d.rotation = Some(target);
                d.remaining = 0.;
                snapped = true;
            } else {
                d.offset = offset;
                d.rotation = Some(previous);
                let change = openkart_simulation::app_runtime::hypot3(std::array::from_fn(|i| {
                    raw.velocity[i] - old.velocity[i]
                }));
                d.remaining = if change
                    > (openkart_simulation::app_runtime::hypot3(old.velocity) * 0.5).max(10.)
                {
                    64.
                } else {
                    (dt * 2.).clamp(100., 160.)
                };
            }
        }
        let keep = if d.remaining > 0. {
            (1. - dt / d.remaining).max(0.)
        } else {
            0.
        };
        d.offset = d.offset.map(|v| v * keep);
        d.remaining = (d.remaining - dt).max(0.);
        let length = openkart_simulation::app_runtime::hypot3(d.offset);
        if length > limit {
            d.offset = d.offset.map(|v| v * limit / length);
        }
        if bypass || limit == 0. {
            d.offset = [0.; 3];
            d.rotation = Some(target);
            d.remaining = 0.;
        } else {
            d.rotation = Some(relay_slerp(
                d.rotation.unwrap_or(target),
                target,
                1. - relay_exp(-dt / 40.),
            ));
        }
        d.pose = Some(RelayPose {
            position: std::array::from_fn(|i| raw.position[i] + d.offset[i]),
            rotation: basis(d.rotation.unwrap()),
            ..raw
        });
        d.tick = Some(time);
        d.anchor = self.anchor;
        d.revision = Some(revision);
        if correction != 0. {
            self.quality.corrections += 1;
            Quality::push(&mut self.quality.errors, correction);
            if snapped {
                self.quality.snaps += 1;
            }
        }
        Quality::push(
            &mut self.quality.offsets,
            openkart_simulation::app_runtime::hypot3(d.offset),
        );
        Ok(true)
    }
    pub(super) fn display_state(&self) -> Option<DisplayState> {
        let pose = self.display.pose.as_ref()?;
        Some(DisplayState {
            position: pose.position,
            velocity: pose.velocity,
            angular_velocity: pose.angular,
            rotation: pose.rotation.map(Axis::from),
        })
    }
}

impl Remote {
    pub(in crate::replay) fn clear_display(&mut self) {
        self.display = Display::default();
    }
    pub(in crate::replay) fn prepare_display<K: openkart_simulation::app_runtime::Kernel>(
        &mut self,
        time: f64,
        local: Option<V>,
        reset: Option<f64>,
        footprint: &ContactFootprint,
        options: &DisplayOptions,
        kernel: &mut K,
    ) -> Result<(), String> {
        let Some(raw) = self.raw_pose() else {
            return Ok(());
        };
        let position = [raw.position[0], raw.position[2], f(-raw.position[1])];
        let distance = local.map_or(f64::INFINITY, |local| {
            openkart_simulation::app_runtime::hypot3(std::array::from_fn(|i| {
                position[i] - local[i]
            }))
        });
        let [half_width, half_length] = footprint.half_extents()?;
        let near = (half_width * 0.5).min(0.5);
        let factor = ((distance - 8.) / 16.).clamp(0., 1.);
        let limit = if self
            .last_contact
            .or_else(|| self.relay.as_ref().and_then(|r| r.contact_at))
            .is_some_and(|at| time - at <= 64.)
        {
            0.
        } else {
            near + (8. - near) * factor
        };
        let revision = self
            .relay
            .as_ref()
            .map_or(reset.unwrap_or(0.), |r| r.revision as f64);
        let bypass = options.bypass_smoothing || self.display_locked;
        self.advance_display(DisplayFrame {
            time,
            revision,
            bypass,
            limit,
        })?;
        if !options.grounding || limit <= 0. || distance > 100. {
            return Ok(());
        }
        let Some(snapshot) = self
            .snapshot
            .as_ref()
            .filter(|snapshot| snapshot.is_kinematic())
        else {
            return Ok(());
        };
        let anchor = vector(&snapshot.position)?;
        let velocity = vector(&snapshot.linear_velocity)?;
        let Some(display) = self.display.pose.as_ref() else {
            return Ok(());
        };
        let b = display.rotation;
        let shown = grounding::Pose {
            position: [
                display.position[0],
                display.position[2],
                -display.position[1],
            ],
            right: [b[0][0], b[2][0], f(-b[1][0])],
            forward: [f(-b[0][1]), f(-b[2][1]), b[1][1]],
            up: [b[0][2], b[2][2], f(-b[1][2])],
        };
        let grounded = grounding::constrain(
            shown,
            [anchor[0], anchor[2], -anchor[1]],
            [velocity[0], velocity[2], -velocity[1]],
            half_width,
            half_length,
            limit.min(2.),
            &mut |o, d| kernel.presentation_ray(o, d).map_err(str::to_string),
        )?;
        if openkart_simulation::app_runtime::hypot3(std::array::from_fn(|i| {
            grounded.position[i] - position[i]
        })) > limit + 1e-6
        {
            return Ok(());
        }
        let p = self.display.pose.as_mut().unwrap();
        p.position = [
            grounded.position[0],
            -grounded.position[2],
            grounded.position[1],
        ];
        p.rotation = [
            [grounded.right[0], -grounded.forward[0], grounded.up[0]],
            [-grounded.right[2], grounded.forward[2], -grounded.up[2]],
            [grounded.right[1], -grounded.forward[1], grounded.up[1]],
        ];
        self.display.rotation = Some(relay_normalize(quaternion(p.rotation)));
        if let Some(offset) = self.quality.offsets.last_mut() {
            *offset = openkart_simulation::app_runtime::hypot3(std::array::from_fn(|i| {
                grounded.position[i] - position[i]
            }));
        }
        Ok(())
    }
}
