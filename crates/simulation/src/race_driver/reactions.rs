//! Dynamic item hits use the driving clock, including within-frame input edges.
//! Only the motion track is sampled here. The renderer owns its own scene clock.
use super::{kart_word, DriverKernel, Recovery, RuntimeField};
use crate::app_runtime::{Kernel, Result};
use crate::kart::layout::Flag;
use crate::track::MapItemKind;

/// Both the authoritative request validator and the driving simulation use
/// the same escape windows. Holding a direction does not count as a new press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaterEscape {
    Fly,
    Bomb,
    Coke,
}

impl WaterEscape {
    pub fn for_item(id: u32) -> Option<Self> {
        match id {
            4 | 118..=120 => Some(Self::Fly),
            // The fly's timed bomb shares the extra 250 ms escape delay.
            20..=22 | 121 => Some(Self::Coke),
            9 | 13 | 19 | 27..=29 | 34 | 35 | 37 | 44 | 47 => Some(Self::Bomb),
            _ => None,
        }
    }

    pub fn presses(self) -> u32 {
        if self == Self::Fly {
            7
        } else {
            11
        }
    }

    pub fn delay_ms(self, life_ms: u32) -> u32 {
        life_ms / 2 + if self == Self::Coke { 250 } else { 0 }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum ItemReaction {
    /// No motion owner changes for a slowdown. Independent hits stack.
    Drag {
        until: u32,
        ufo: bool,
    },
    /// One renewable secondary field per recipient, independent of primary hits.
    AreaUfo {
        until: u32,
    },
    ClearUfo,
    /// None removes only the secondary EMP slowdown.
    LockdownDrag(Option<u32>),
    Reverse {
        until: u32,
        longitudinal: bool,
    },
    ForceZone {
        at: u32,
        life_ms: u32,
    },
    Shrink {
        until: u32,
    },
    Boost {
        life_ms: u32,
    },
    Pull {
        force: [f64; 3],
    },
    Hit {
        at: u32,
        life_ms: u32,
        /// The resident scene and its firedkart node, if the hit has a motion track.
        motion: Option<(u32, u32)>,
        spin: bool,
        escape: Option<WaterEscape>,
        recovery: Option<(u32, super::RecoveryGrades)>,
    },
    /// End an existing talisman hit on the EscapeAffect clock.
    EscapeTalisman {
        until: u32,
    },
    /// Read the active anchor so early releases retire the matching visual.
    Observe,
}

#[derive(Clone, Copy)]
struct Hit {
    at: u32,
    life_ms: u32,
    anchor: [f64; 16],
    motion: Option<(u32, u32)>,
    spin: bool,
    escape: Option<WaterEscape>,
    strokes: u32,
    forward: Option<f64>,
    after_boost_ms: Option<u32>,
}

#[derive(Clone, Copy, PartialEq)]
enum DragSource {
    Generic,
    Ufo,
    AreaUfo,
    Lockdown,
}

#[derive(Clone, Default)]
pub(super) struct Reactions {
    hit: Option<Hit>,
    drag: Vec<(u32, DragSource)>,
    reverse_until: [u32; 2],
    shrink_until: Option<u32>,
    recovery: Recovery,
}

impl Reactions {
    pub(super) fn press(&mut self, action: u32, at: f64) {
        if let Some(hit) = self.hit.as_mut() {
            if at < f64::from(hit.at) {
                return;
            }
            match action {
                0 | 1 if hit.escape.is_some() => hit.strokes = hit.strokes.saturating_add(1),
                2 => hit.forward = Some(at),
                _ => {}
            }
        } else if action == 2 {
            self.recovery.forward(at);
        }
    }
}

impl super::Driver {
    /// Effective control directions only. The raw held keys remain untouched.
    pub fn item_reversal(&self, at: f64) -> [bool; 2] {
        self.reactions
            .reverse_until
            .map(|until| until > 0 && at < f64::from(until))
    }

    /// Item eligibility and vehicle contact share reset protection. A running
    /// hit animation owns the kart motion but must not freeze item processing.
    pub fn story_interaction(&self) -> (bool, bool) {
        let active = self.interaction && self.reset_phase == 0.;
        (active, active && !self.item_stunned())
    }

    pub fn item_stunned(&self) -> bool {
        self.reactions.hit.is_some()
    }
}

impl<K: Kernel> DriverKernel<'_, K> {
    pub fn item_contact_state(&mut self) -> Result<(bool, bool)> {
        let interaction = self.driver.interaction;
        self.kernel.physics(|phase| {
            Ok((
                !phase.flag(Flag::FullPhysicsBypass) && interaction,
                phase.flag(Flag::DriveSteeringSuppressed),
            ))
        })
    }
    fn local_item_body_scale(&mut self, scale: f64, animate: bool) -> Result<()> {
        self.driver.packet.set_target_scale(crate::f(scale));
        self.put(RuntimeField::EventScaleAnchorMs.word(), &[0.])?; // eventScaleAnchorMs
        self.put(RuntimeField::EventScaleMode.word(), &[animate as u8 as f64])?; // eventScaleMode
        if !animate {
            self.driver.packet.set_current_scales(crate::f(scale));
        }
        Ok(())
    }

    pub fn item_reaction(&mut self, command: ItemReaction) -> Result<Option<[f64; 16]>> {
        match command {
            ItemReaction::EscapeTalisman { until } => {
                if let Some(hit) = &mut self.reactions.hit {
                    hit.life_ms = until.saturating_sub(hit.at);
                }
                Ok(None)
            }
            ItemReaction::Observe => Ok(self.reactions.hit.map(|h| h.anchor)),
            ItemReaction::Boost { life_ms } => {
                if !self.item_stunned() {
                    self.kernel.physics(|p| {
                        p.story_booster(life_ms.into());
                        Ok(())
                    })?;
                }
                Ok(None)
            }
            ItemReaction::Pull { force } => {
                if force.iter().any(|v| !v.is_finite()) {
                    return Err("Invalid item force");
                }
                if !self.item_stunned() {
                    self.kernel.physics(|p| {
                        p.magnet_force(force);
                        Ok(())
                    })?;
                }
                Ok(None)
            }
            ItemReaction::Shrink { until } => {
                // Snowman owns its own drag factor, independent of UFO removal
                // and of the visual scale deadline shared by repeated hits.
                self.add_drag(until, DragSource::Generic)?;
                self.local_item_body_scale(0.5, false)?;
                let deadline = &mut self.reactions.shrink_until;
                *deadline = Some(until.max(deadline.unwrap_or_default()));
                Ok(None)
            }
            ItemReaction::Reverse {
                until,
                longitudinal,
            } => {
                let expiry =
                    &mut self.reactions.reverse_until[usize::from(longitudinal)];
                *expiry = until.max(*expiry);
                Ok(None)
            }
            ItemReaction::ForceZone { at, life_ms } => {
                self.kernel.physics(|p| {
                    p.force_zone(at.into(), life_ms.into(), p.velocity());
                    Ok(())
                })?;
                Ok(None)
            }
            ItemReaction::ClearUfo => {
                self.retain_drag(|_, source| source != DragSource::Ufo)?;
                Ok(None)
            }
            ItemReaction::AreaUfo { until } => {
                let drag = &mut self.driver.reactions.drag;
                if let Some((end, _)) = drag
                    .iter_mut()
                    .find(|(_, source)| *source == DragSource::AreaUfo)
                {
                    *end = until;
                } else {
                    self.add_drag(until, DragSource::AreaUfo)?;
                }
                // The driving kernel clears the brake threshold when speed reaches it.
                self.put(
                    RuntimeField::ItemBrakeUntilSpeed.word(),
                    &[crate::f(60. / crate::f(3.6))],
                )?;
                Ok(None)
            }
            ItemReaction::Drag { until, ufo } => {
                self.add_drag(
                    until,
                    if ufo {
                        DragSource::Ufo
                    } else {
                        DragSource::Generic
                    },
                )?;
                Ok(None)
            }
            ItemReaction::LockdownDrag(until) => {
                if let Some(end) = until {
                    self.add_drag(end, DragSource::Lockdown)?;
                } else {
                    self.retain_drag(|_, source| source != DragSource::Lockdown)?;
                }
                Ok(None)
            }
            ItemReaction::Hit {
                at,
                life_ms,
                motion,
                spin,
                escape,
                recovery,
            } => {
                if life_ms == 0 || self.item_contact_state()? != (true, false) {
                    return Ok(None);
                }
                let after_boost_ms = match recovery {
                    Some((ms, grades))
                        if self.kernel.physics(|p| Ok(grades.accepts(p.values())))? =>
                    {
                        Some(ms)
                    }
                    _ => None,
                };
                let anchor = self.kart_anchor(!spin)?;
                let hit = Hit {
                    at,
                    life_ms,
                    anchor,
                    motion,
                    spin,
                    escape,
                    after_boost_ms,
                    strokes: 0,
                    forward: None,
                };
                let first = if let Some((scene, node)) = motion {
                    Some(self.kernel.scene_sample_authored_motion(scene, node, 0.)?)
                } else {
                    None
                };
                self.cancel(false)?;
                if !spin {
                    self.put(kart_word::GROUNDED, &[0.])?;
                    self.put(kart_word::VELOCITY, &[0.; 6])?;
                }
                self.map_item_affect(spin, true)?;
                if let Some(sample) = first {
                    self.sample_hit(hit, sample)?;
                }
                self.reactions.hit = Some(hit);
                self.reactions.recovery = Recovery::default();
                Ok(Some(anchor))
            }
        }
    }

    fn sample_hit(&mut self, hit: Hit, sample: [f64; 16]) -> Result<()> {
        let kind = if hit.spin {
            MapItemKind::Banana
        } else {
            MapItemKind::Generic
        };
        self.apply_affect_sample(hit.anchor, sample, kind as u32)
    }

    fn add_drag(&mut self, until: u32, source: DragSource) -> Result<()> {
        let word = RuntimeField::LiveDragFactor.word();
        let value = crate::f(self.values(word, 1)?[0] * 4.);
        if !value.is_finite() {
            return Err("Invalid item drag factor");
        }
        self.put(word, &[value])?;
        self.reactions.drag.push((until, source));
        Ok(())
    }

    fn retain_drag(&mut self, keep: impl Fn(u32, DragSource) -> bool) -> Result<()> {
        let state = &mut self.driver.reactions;
        if !state.drag.is_empty() {
            let previous = state.drag.len();
            state.drag.retain(|&(until, source)| keep(until, source));
            let expired = previous - state.drag.len();
            if expired > 0 {
                // Remove only our factors. Other gameplay may change drag while active.
                let word = RuntimeField::LiveDragFactor.word();
                let value = self.values(word, 1)?[0] / 4f64.powi(expired as i32);
                self.put(word, &[crate::f(value)])?;
            }
        }
        Ok(())
    }

    pub(super) fn update_reactions(&mut self, time: f64) -> Result<()> {
        self.retain_drag(|until, _| time < f64::from(until))?;
        if self
            .reactions
            .shrink_until
            .is_some_and(|end| time >= f64::from(end))
        {
            self.local_item_body_scale(1., true)?;
            self.reactions.shrink_until = None;
        }
        if let Some(hit) = self.reactions.hit {
            let age = (time - f64::from(hit.at)).max(0.);
            let escaped = hit.escape.is_some_and(|rule| {
                hit.strokes >= rule.presses() && age >= f64::from(rule.delay_ms(hit.life_ms))
            });
            // The endpoint of a looping water track is its first (ground)
            // pose. Release the last lifted sample to gravity, as for NPCs.
            if let Some((scene, node)) = hit
                .motion
                .filter(|_| hit.escape.is_none() || age < f64::from(hit.life_ms))
            {
                let sample = self.kernel.scene_sample_authored_motion(
                    scene,
                    node,
                    age.min(f64::from(hit.life_ms)),
                )?;
                self.sample_hit(hit, sample)?;
            }
            if escaped || age >= f64::from(hit.life_ms) {
                // Keep the final physical height. Gravity takes over from this
                // position instead of snapping the kart back to its origin.
                self.map_item_affect(hit.spin, false)?;
                let state = &mut self.driver.reactions;
                state.hit = None;
                if let Some(life) = hit.after_boost_ms {
                    state.recovery.start(time, life.into(), hit.at.into());
                    if let Some(key) = hit.forward {
                        state.recovery.forward(key);
                    }
                }
            }
        }
        let recovery = &mut self.driver.reactions.recovery;
        if recovery.active() {
            self.kernel.physics(|p| {
                if recovery.update_map(time, p.values()) {
                    p.item_recovery_boost();
                }
                Ok(())
            })?;
        }
        Ok(())
    }
}

#[cfg(all(test, feature = "app-world"))]
mod tests;
