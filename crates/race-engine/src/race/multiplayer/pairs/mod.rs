//! P3563 multiplayer kart contact policy for the resident remote fleet.
use super::{get_native, number_or_zero, text_or_empty, Result};
use crate::{
    race_ai::{f, V},
    race_mode_physics::Giant,
    race_modes::RandomAbility,
    replay::FleetAdvance,
    scenario_ai::{overlap, p3563_pair_response, PairBody},
};
pub(crate) mod grid;
pub(crate) mod relay_contact;
use openkart_simulation::{app_runtime as core, peer_driving, race_driver::DriverKernel};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Framerate {
    enabled: bool,
    previous: Vec<(String, bool)>,
}
impl Framerate {
    pub fn new(config: &Value) -> Result<Self> {
        let ids: Vec<String> = serde_json::from_value(config["opponents"].clone())
            .map_err(|_| "Invalid collision history opponents")?;
        if ids.len() > 7 || ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id)) {
            return Err("Collision history needs unique roster");
        }
        Ok(Self {
            enabled: config["enabled"].as_bool().unwrap_or(false),
            previous: ids.into_iter().map(|id| (id, false)).collect(),
        })
    }
    fn factor(&self, id: &str, scheduled: bool, fps: f64) -> Result<f64> {
        let previous = self
            .previous
            .iter()
            .find(|(key, _)| key == id)
            .ok_or("Collision history received foreign opponent")?
            .1;
        if !self.enabled || !previous {
            return Ok(1.);
        }
        Ok(if fps < 30. {
            2.
        } else if fps < 60. {
            f(60. / fps)
        } else if fps == 60. || scheduled {
            1.
        } else {
            0.
        })
    }
    fn record(&mut self, id: &str, collided: bool) -> Result<()> {
        self.previous
            .iter_mut()
            .find(|(key, _)| key == id)
            .ok_or("Collision history received foreign opponent")?
            .1 = collided;
        Ok(())
    }
    pub fn command(&mut self, c: &Value) -> Result<Value> {
        if let Some(enabled) = c["enabled"].as_bool() {
            self.enabled = enabled;
        }
        match text_or_empty(&c["op"]) {
            "factor" => Ok(json!(self.factor(
                text_or_empty(&c["id"]),
                c["scheduled"].as_bool().unwrap_or(false),
                number_or_zero(&c["fps"])
            )?)),
            "record" => {
                self.record(
                    text_or_empty(&c["id"]),
                    c["collided"].as_bool().unwrap_or(false),
                )?;
                Ok(Value::Null)
            }
            "dispose" => {
                self.previous.clear();
                Ok(Value::Null)
            }
            _ => Err("Unknown collision history command"),
        }
    }
}
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Configuration {
    pub fleet: u32,
    pub history: u32,
    pub giant_handles: Vec<u32>,
    ordinary: Option<f64>,
    charger: Option<f64>,
}

fn balance(
    kernel: &mut impl core::Kernel,
    ordinary: Option<f64>,
    charger: Option<f64>,
) -> Result<f64> {
    let authored = peer_driving::Parameters::decode(&get_native(
        kernel,
        0,
        peer_driving::CONFIG_OFFSET,
        peer_driving::CONFIG_LEN,
    )?)
    .unwrap_or_default();
    let charger_active = get_native(kernel, 1, 17, 1)?[0] != 0.;
    let charger = charger.unwrap_or(authored.charger_balance);
    // The reference kart-pair owner uses 1 as the no-override value.
    Ok(if charger_active && charger != 1. {
        charger
    } else {
        ordinary.unwrap_or(authored.ordinary_balance)
    })
}

impl Configuration {
    fn balance(&self, kernel: &mut impl core::Kernel) -> Result<f64> {
        balance(kernel, self.ordinary, self.charger)
    }
}

fn scale_impulse(impulse: V, contact: f64, balance: f64, framerate: f64) -> V {
    impulse.scale(contact).scale(f(balance)).scale(framerate)
}

// Keep the directed box test in the same operand order as the impulse solver.
// A separating pair still overlaps, but must not start hit history or effects.
struct PairContact {
    overlaps: bool,
    impulse: Option<(V, V, f64)>,
}

impl PairContact {
    fn record_remote(
        &self,
        kernel: &mut impl core::Kernel,
        history: &mut Framerate,
        id: &str,
    ) -> Result<()> {
        history.record(id, self.impulse.is_some())?;
        if self.overlaps {
            kernel.physics(|phase| {
                phase.apply_multiplayer_overlap();
                Ok(())
            })?;
        }
        Ok(())
    }
}

fn pair_contact(a: &PairBody, b: &PairBody, a_half: [f64; 2], b_half: [f64; 2]) -> PairContact {
    let overlaps = overlap(a, b);
    let impulse = if overlaps {
        p3563_pair_response(a, b, a_half, b_half)
    } else {
        None
    };
    PairContact { overlaps, impulse }
}

pub struct Pairing {
    pub config: Configuration,
    pub updated: bool,
    pub bypass: bool,
    pub roundtrip: Option<f64>,
    pub fps: f64,
    pub shadow: bool,
}
pub struct Frame<'a, 'f, 'g> {
    pub remote: &'a mut crate::replay_runtime::FleetFrame<'f>,
    pub history: &'a mut Framerate,
    pub giants: &'a mut BTreeMap<u32, &'g mut Giant>,
}
impl Pairing {
    pub fn new(config: &Value) -> Result<Self> {
        let config: Configuration = serde_json::from_value(config.clone())
            .map_err(|_| "Invalid native collision bindings")?;
        if config.fleet == 0
            || config.history == 0
            || config.ordinary.is_some_and(|v| !v.is_finite())
            || config.charger.is_some_and(|v| !v.is_finite())
        {
            return Err("Invalid native collision policy");
        }
        Ok(Self {
            config,
            updated: false,
            bypass: false,
            roundtrip: None,
            fps: 60.,
            shadow: false,
        })
    }
    pub fn command(&mut self, c: &Value) {
        self.updated = c["updated"].as_bool().unwrap_or(false);
        self.bypass = c["bypass"].as_bool().unwrap_or(false);
        self.roundtrip = c["roundtrip"].as_f64();
        self.fps = c["fps"].as_f64().unwrap_or(60.);
    }
    pub fn hook<K: core::Kernel>(
        &mut self,
        stage: u32,
        time: u32,
        driver: &mut DriverKernel<'_, K>,
        frame: &mut Frame<'_, '_, '_>,
        giant: Option<&mut Giant>,
        random: Option<&mut RandomAbility>,
        phase: u32,
        start: f64,
        scheduled: bool,
        race_over: bool,
    ) -> Result<()> {
        if stage == 0 {
            if !self.updated {
                let mut options = FleetAdvance {
                    bypass: self.bypass,
                    locked: phase < 2 || phase == 4 || race_over,
                    ..Default::default()
                };
                if let Some(random) = random.as_ref() {
                    if scheduled && phase < 2 {
                        options.locks = random
                            .draws()
                            .ok_or("Missing native contact roster")?
                            .iter()
                            .map(|(id, ability)| {
                                (
                                    id.clone(),
                                    (time as f64)
                                        < start - if ability == "early-start" { 5000. } else { 0. },
                                )
                            })
                            .collect();
                    }
                }
                frame
                    .remote
                    .advance(time as f64, options)
                    .map_err(|_| "Native remote slot12 failed")?;
                for remote in frame.giants.values_mut() {
                    remote.vehicle(time as f64);
                }
                self.updated = true;
            }
            if let Some(giant) = giant {
                giant
                    .command(&json!({"op":"effects","time":time}))
                    .map_err(|_| "Native Giant effects failed")?;
            }
            for remote in frame.giants.values_mut() {
                remote
                    .command(&json!({"op":"effects","time":time}))
                    .map_err(|_| "Native remote Giant effects failed")?;
            }
            return Ok(());
        }
        if stage != 5 || self.shadow {
            return Ok(());
        }
        if !driver.interaction {
            return Ok(());
        }

        let shape = get_native(driver.kernel(), 0, 256, 3)?;
        let collision_scale = driver.collision_scale();
        let balance = self.config.balance(driver.kernel())?;
        let rows = frame
            .remote
            .rows(self.roundtrip)
            .map_err(|_| "Native remote collision rows failed")?;
        let mut giant = giant;
        let mut random = random;
        for row in rows {
            if let Some(random) = random.as_mut() {
                let allowed = random
                    .contact(&row.id)
                    .map_err(|_| "Native ability contact gate rejected")?;
                let lead = |id: &str| {
                    if random.ability_for(id) == Some("early-start") {
                        5000.
                    } else {
                        0.
                    }
                };
                if !scheduled
                    || !allowed
                    || (time as f64) < start - lead(&random.local_id)
                    || (time as f64) < start - lead(&row.id)
                {
                    continue;
                }
            }
            let framerate = frame.history.factor(
                &row.id,
                get_native(driver.kernel(), 0, 233, 1)?[0] != 0.,
                self.fps,
            )?;
            let local = local_body(driver, &shape, collision_scale)?;
            let remote_giant = row.giant.and_then(|id| frame.giants.get(&id));
            let scales = remote_giant.map_or([row.scale_x, row.scale_y], |g| {
                [g.main_scale.x, g.main_scale.y]
            });
            let remote = PairBody {
                position: V::read(&row.position),
                matrix: row
                    .basis_rows
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .try_into()
                    .unwrap(),
                velocity: V::read(&row.velocity),
                angular: V::read(&row.angular_velocity),
                mass: row.mass,
                half: [
                    f(row.half_width * scales[0]),
                    f(row.half_length * scales[1]),
                    1.,
                ],
            };
            let local_half = [shape[1], shape[2]];
            let remote_half = [row.half_width, row.half_length];
            let contact = pair_contact(&local, &remote, local_half, remote_half);
            contact.record_remote(driver.kernel(), frame.history, &row.id)?;
            let Some((linear, angular, strength)) = contact.impulse else {
                continue;
            };
            frame
                .remote
                .mark_contact(&row.id, time as f64)
                .map_err(|_| "Native contact marker rejected")?;
            if let Some(giant) = giant.as_mut() {
                let remote_giant =
                    remote_giant.ok_or("Giant collision requires actual opponent rule")?;
                let remote_flat = remote_giant.flattened();
                let speed = f(remote.velocity.length() * f(3.6));
                let result=giant.command(&json!({"op":"contact","otherMain":remote_giant.main,"speed":get_native(driver.kernel(),0,89,1)?[0],"otherSpeed":speed,"time":time,"suppressed":get_native(driver.kernel(),1,29,1)?[0]!=0.})).map_err(|_|"Native Giant kart contact rejected")?;
                for _ in 0..result["compensate"].as_u64().unwrap_or(0) {
                    driver.kernel().physics(|phase| Ok(phase.grant_booster()))?;
                }
                let press = result["value"]["otherPressVisual"]
                    .as_bool()
                    .unwrap_or(false);
                if press {
                    frame
                        .giants
                        .get_mut(&row.giant.unwrap())
                        .unwrap()
                        .command(&json!({"op":"press-visual"}))
                        .map_err(|_| "Native remote Giant press rejected")?;
                }
                if remote_flat || press {
                    continue;
                }
            }
            // This driver owns only its own velocity. The peer publishes
            // its response with its own balance and contact history.
            let linear = scale_impulse(linear, row.contact_scale, balance, framerate).course();
            let angular = scale_impulse(angular, row.contact_scale, balance, framerate).course();
            driver.kernel().physics(|phase| {
                phase.apply_pair_impulse(linear.values(), angular.values(), strength);
                Ok(())
            })?;
        }
        Ok(())
    }
}

fn local_body<K: core::Kernel>(
    driver: &mut DriverKernel<'_, K>,
    shape: &[f64],
    collision_scale: [f64; 3],
) -> Result<PairBody> {
    let raw_local = get_native(driver.kernel(), 0, 0, 18)?;
    Ok(PairBody {
        position: V::new(f(raw_local[0]), f(-raw_local[2]), f(raw_local[1])),
        matrix: [
            raw_local[9],
            -raw_local[12],
            raw_local[15],
            -raw_local[11],
            raw_local[14],
            -raw_local[17],
            raw_local[10],
            -raw_local[13],
            raw_local[16],
        ],
        velocity: V::new(f(raw_local[3]), f(-raw_local[5]), f(raw_local[4])),
        angular: V::new(f(raw_local[6]), f(-raw_local[8]), f(raw_local[7])),
        mass: shape[0],
        half: [
            f(shape[1] * collision_scale[0]),
            f(shape[2] * collision_scale[1]),
            1.,
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::super::put_native;
    use super::*;

    #[test]
    fn remote_overlap_clears_tail_without_extending_hit_history() {
        let mut world = bevy::prelude::World::new();
        core::prepare_world(&mut world);
        let mut history = Framerate::new(&json!({"enabled": true, "opponents": ["peer"]})).unwrap();
        core::with_kernel(&mut world, |kernel| {
            put_native(kernel, 1, 9, &[1.])?;
            for overlaps in [false, true] {
                history.record("peer", true)?;
                assert_eq!(history.factor("peer", false, 20.)?, 2.);
                PairContact {
                    overlaps,
                    impulse: None,
                }
                .record_remote(kernel, &mut history, "peer")?;
                assert_eq!(history.factor("peer", false, 20.)?, 1.);
                assert_eq!(get_native(kernel, 1, 9, 1)?, [f64::from(!overlaps)]);
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn per_kart_collision_balances_change_the_pair_impulse() {
        let pairing = Pairing::new(&json!({"fleet":1,"history":2,"giantHandles":[]})).unwrap();
        let make_body = |x, speed| PairBody {
            position: V::new(x, 0., 0.),
            matrix: [1., 0., 0., 0., 1., 0., 0., 0., 1.],
            velocity: V::new(speed, 0., 0.),
            angular: V::new(0., 0., 0.),
            mass: 100.,
            half: [0.75, 1., 1.],
        };
        let local = make_body(0., 10.);
        let remote = make_body(1., 0.);
        let (linear, _, _) = p3563_pair_response(&local, &remote, [0.75, 1.], [0.75, 1.]).unwrap();
        assert_eq!(linear.x, -7.);
        let mut world = bevy::prelude::World::new();
        core::prepare_world(&mut world);
        let mut impulse = |words: &[f64], charger: bool| {
            core::with_kernel(&mut world, |kernel| {
                put_native(kernel, 0, peer_driving::CONFIG_OFFSET, words)?;
                put_native(kernel, 1, 17, &[f64::from(charger)])?;
                let balance = pairing.config.balance(kernel)?;
                Ok(scale_impulse(linear, 1., balance, 1.).x)
            })
            .unwrap()
        };
        let reference = peer_driving::Parameters {
            ordinary_balance: f(0.9),
            charger_balance: f(0.6),
            ..Default::default()
        };
        let ordinary_changed = peer_driving::Parameters {
            ordinary_balance: f(0.98),
            ..reference
        };
        let charged_changed = peer_driving::Parameters {
            charger_balance: f(0.75),
            ..reference
        };
        for (parameters, ordinary, charged) in [
            (reference, 0.9, 0.6),
            (ordinary_changed, 0.98, 0.6),
            (charged_changed, 0.9, 0.75),
        ] {
            let words = parameters.encode();
            assert_eq!(impulse(&words, false), f(linear.x * f(ordinary)));
            assert_eq!(impulse(&words, true), f(linear.x * f(charged)));
        }
        let neutral_charger = peer_driving::Parameters {
            charger_balance: 1.,
            ..reference
        }
        .encode();
        assert_eq!(impulse(&neutral_charger, true), f(linear.x * f(0.9)));
        assert_eq!(impulse(&[0.; peer_driving::CONFIG_LEN], false), linear.x);
        assert_eq!(impulse(&[0.; peer_driving::CONFIG_LEN], true), linear.x);
    }
}
