//! Clock and pose inputs for the resident race-pet presentation.
use super::race_equipment::{follow_flying_pet, FLYING_PET_OFFSET};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RacePetClock {
    pub generation: u32,
    pub phase: u32,
    pub countdown_step: u32,
    /// Scheduled countdown start in the same clock as actor animation.
    pub countdown_start_ms: Option<u32>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RacePetCountdown {
    race_generation: Option<u32>,
    pet_generation: u32,
    event: u8,
}

impl Default for RacePetCountdown {
    fn default() -> Self {
        Self {
            race_generation: None,
            pet_generation: 1,
            event: 0,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RacePetCommand {
    Begin { generation: u32, seed: u32 },
    Jump { generation: u32, at: u32 },
    Land { generation: u32 },
}

impl RacePetCountdown {
    /// The existing animation owner has already begun pet generation one.
    /// Publish commands once per countdown, even if rendering skips a number.
    pub fn step(
        &mut self,
        item_id: u16,
        clock: RacePetClock,
    ) -> crate::Result<Vec<RacePetCommand>> {
        let mut commands = Vec::new();
        if self
            .race_generation
            .is_some_and(|generation| clock.generation < generation)
        {
            return Ok(commands);
        }
        if self.race_generation != Some(clock.generation) {
            if self.race_generation.is_some() {
                self.pet_generation = self
                    .pet_generation
                    .checked_add(1)
                    .ok_or("Pet generation exhausted")?;
                commands.push(RacePetCommand::Begin {
                    generation: self.pet_generation,
                    seed: u32::from(item_id) ^ self.pet_generation,
                });
            }
            self.race_generation = Some(clock.generation);
            self.event = 0;
        }
        let generation = self.pet_generation;
        if self.event < 2 && (clock.phase == 2 || (clock.phase == 1 && clock.countdown_step == 4)) {
            commands.push(RacePetCommand::Land { generation });
            self.event = 2;
        } else if self.event == 0 && clock.phase == 1 && clock.countdown_step == 3 {
            if let Some(start) = clock.countdown_start_ms {
                commands.push(RacePetCommand::Jump {
                    generation,
                    at: start.saturating_add(1000),
                });
                self.event = 1;
            }
        }
        Ok(commands)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FlyingPetMotion {
    time_ms: Option<u32>,
    position: [f32; 3],
    velocity: [f32; 3],
    revision: Option<[u32; 2]>,
}

impl FlyingPetMotion {
    pub fn reset(&mut self) {
        self.time_ms = None;
    }

    pub(super) fn accept_revision(
        &mut self,
        generation: u32,
        pose_revision: u32,
    ) -> crate::Result<()> {
        let revision = [generation, pose_revision];
        if self.revision.is_some_and(|previous| revision < previous) {
            return Err("stale flying-pet revision".into());
        }
        if self.revision != Some(revision) {
            self.reset();
            self.revision = Some(revision);
        }
        Ok(())
    }

    /// Step against the current kart placement, expressed as a column-major
    /// affine world matrix. Return both the world pose and its parent-relative
    /// translation, so hosts do not implement follow or reset rules.
    pub fn step(
        &mut self,
        anchor: [f64; 16],
        time_ms: u32,
        paused: bool,
    ) -> crate::Result<FlyingPetPose> {
        let [a, b, c, _, d, e, f, _, g, h, i, _, x, y, z, _] = anchor;
        let det = a * (e * i - f * h) - d * (b * i - c * h) + g * (b * f - c * e);
        if !anchor.into_iter().all(f64::is_finite)
            || !det.is_finite()
            || det == 0.
            || [anchor[3], anchor[7], anchor[11], anchor[15]] != [0., 0., 0., 1.]
        {
            return Err("invalid flying-pet world anchor".into());
        }
        let [ox, oy, oz] = FLYING_PET_OFFSET.map(f64::from);
        let target = [
            (x + a * ox + d * oy + g * oz) as f32,
            (y + b * ox + e * oy + h * oz) as f32,
            (z + c * ox + f * oy + i * oz) as f32,
        ];
        if !target
            .into_iter()
            .chain(self.position)
            .chain(self.velocity)
            .all(f32::is_finite)
        {
            return Err("invalid flying-pet motion state".into());
        }
        match self.time_ms {
            None => {
                self.position = target;
                self.velocity = [0.; 3];
            }
            Some(previous) if !paused && time_ms < previous => {
                self.position = target;
                self.velocity = [0.; 3];
            }
            Some(previous) if !paused && previous < time_ms => {
                follow_flying_pet(
                    &mut self.position,
                    &mut self.velocity,
                    target,
                    time_ms - previous,
                );
            }
            _ => {}
        }
        if !paused || self.time_ms.is_none() {
            self.time_ms = Some(time_ms);
        }
        let [px, py, pz] = self.position.map(f64::from);
        let [u, v, w] = [px - x, py - y, pz - z];
        let local = [
            ((e * i - f * h) * u + (g * f - d * i) * v + (d * h - g * e) * w) / det,
            ((h * c - i * b) * u + (i * a - g * c) * v + (g * b - h * a) * w) / det,
            ((b * f - e * c) * u + (d * c - a * f) * v + (a * e - d * b) * w) / det,
        ];
        if !local.into_iter().all(f64::is_finite) || !self.velocity.into_iter().all(f32::is_finite)
        {
            return Err("flying-pet pose overflow".into());
        }
        Ok(FlyingPetPose {
            position: self.position,
            local,
        })
    }
}

#[derive(Debug, PartialEq, Serialize)]
pub struct FlyingPetPose {
    pub position: [f32; 3],
    pub local: [f64; 3],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn race_pet_countdown_stays_frozen_and_retries_in_actor_time() {
        let mut state = RacePetCountdown::default();
        let jump = RacePetClock {
            generation: 4,
            phase: 1,
            countdown_step: 3,
            countdown_start_ms: Some(800),
        };
        assert!(state
            .step(
                3,
                RacePetClock {
                    countdown_step: 2,
                    ..jump
                }
            )
            .unwrap()
            .is_empty());
        assert_eq!(
            state.step(3, jump).unwrap(),
            [RacePetCommand::Jump {
                generation: 1,
                at: 1800
            }]
        );
        assert!(state.step(3, jump).unwrap().is_empty());
        let paused = RacePetClock {
            phase: 5,
            countdown_step: 3,
            ..jump
        };
        assert!(state.step(3, paused).unwrap().is_empty());
        let land = RacePetClock {
            countdown_step: 4,
            ..jump
        };
        assert_eq!(
            state.step(3, land).unwrap(),
            [RacePetCommand::Land { generation: 1 }]
        );
        let retry = RacePetClock {
            generation: 5,
            countdown_start_ms: Some(900),
            ..jump
        };
        assert_eq!(
            state.step(3, retry).unwrap(),
            [
                RacePetCommand::Begin {
                    generation: 2,
                    seed: 1
                },
                RacePetCommand::Jump {
                    generation: 2,
                    at: 1900
                },
            ]
        );
        assert!(state.step(3, land).unwrap().is_empty());
        let first_racing_frame = RacePetClock {
            generation: 6,
            phase: 2,
            countdown_step: 4,
            ..retry
        };
        assert_eq!(
            state.step(3, first_racing_frame).unwrap(),
            [
                RacePetCommand::Begin {
                    generation: 3,
                    seed: 0
                },
                RacePetCommand::Land { generation: 3 },
            ]
        );
    }

    #[test]
    fn flying_pet_freezes_then_snaps_on_checkpoint_or_retry() {
        let mut motion = FlyingPetMotion::default();
        let mut anchor = [
            0., 0., -2., 0., 0., 2., 0., 0., 2., 0., 0., 0., 0., 0., 0., 1.,
        ];
        let start = motion.step(anchor, 100, false).unwrap();
        assert_eq!(start.local, FLYING_PET_OFFSET.map(f64::from));
        anchor[12] = 10.;
        let moving = motion.step(anchor, 120, false).unwrap();
        assert!(moving.position[0] > start.position[0] && moving.position[0] < 11.);
        assert_eq!(motion.step(anchor, 120, true).unwrap(), moving);
        assert_eq!(motion.step(anchor, 120, false).unwrap(), moving);
        motion.reset();
        let checkpoint = motion.step(anchor, 140, false).unwrap();
        assert_eq!(checkpoint.position[0], 11.);
        anchor[12] = 0.;
        assert_eq!(motion.step(anchor, 0, false).unwrap(), start);
    }
}
