//! Original P872 multiplayer kart contact policy, using the same solver as
//! scenario actors and the same resident remote fleet. No body DTO enters host.
use super::{command_native, get_native, number_or_zero, put_native, text_or_empty, Result};
use crate::{
    race_ai::{f, V},
    race_mode_physics::Giant,
    race_modes::RandomAbility,
    replay::FleetAdvance,
    scenario_ai::{overlap, pair_is_closing, pair_response_with_normal, PairBody},
};
pub(crate) mod relay_contact;
use openkart_simulation::{app_runtime as core, race_driver::DriverKernel};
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
    ordinary: f64,
    charger: f64,
}
pub struct Pairing {
    pub config: Configuration,
    pub updated: bool,
    pub bypass: bool,
    pub roundtrip: Option<f64>,
    pub fps: f64,
    pub shadow: bool,
    samples: BTreeMap<String, relay_contact::Sample>,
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
            || !config.ordinary.is_finite()
            || !config.charger.is_finite()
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
            samples: BTreeMap::new(),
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
            self.samples.clear();
            return Ok(());
        }

        let shape = get_native(driver.kernel(), 0, 256, 3)?;
        let collision_scale = driver.collision_scale();
        let balance =
            if get_native(driver.kernel(), 1, 17, 1)?[0] != 0. && self.config.charger != 1. {
                self.config.charger
            } else {
                self.config.ordinary
            };
        let rows = frame
            .remote
            .rows(self.roundtrip)
            .map_err(|_| "Native remote collision rows failed")?;
        self.samples
            .retain(|id, _| rows.iter().any(|row| row.id == *id));
        let mut giant = giant;
        let mut random = random;
        let mut contacts = 0;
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
                    self.samples.remove(&row.id);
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
            let sample_scales = [scales[0], scales[1], collision_scale[0], collision_scale[1]];
            let previous = self.samples.get(&row.id).filter(|sample| {
                sample.valid(
                    time,
                    driver.pose_revision,
                    row.contact_revision,
                    sample_scales,
                )
            });
            let contact = if frame.remote.relay() {
                relay_contact::contact(&local, &remote, previous)
            } else {
                None
            };
            let hit = if frame.remote.relay() {
                contact.is_some()
            } else {
                overlap(&local, &remote)
            };
            let normal = contact.map(|contact| contact.normal);
            let response = hit
                && (!frame.remote.relay()
                    || pair_is_closing(
                        &local,
                        &remote,
                        [shape[1], shape[2]],
                        [row.half_width, row.half_length],
                        normal,
                    ));
            frame.history.record(&row.id, hit)?;
            let mut sampled_remote = remote.position;
            if !hit {
                if frame.remote.relay() {
                    self.samples.insert(
                        row.id,
                        relay_contact::Sample {
                            local: local.position,
                            remote: sampled_remote,
                            time,
                            local_revision: driver.pose_revision,
                            remote_revision: row.contact_revision,
                            scales: sample_scales,
                        },
                    );
                }
                continue;
            }
            contacts += 1;
            frame
                .remote
                .mark_contact(&row.id, time as f64)
                .map_err(|_| "Native contact marker rejected")?;
            let (linear, angular, strength) = pair_response_with_normal(
                &local,
                &remote,
                [shape[1], shape[2]],
                [row.half_width, row.half_length],
                normal,
            );
            if let Some(giant) = giant.as_mut() {
                let remote_giant =
                    remote_giant.ok_or("Giant collision requires actual opponent rule")?;
                let remote_flat = remote_giant.flattened();
                let speed = f(remote.velocity.length() * f(3.6));
                let result=giant.command(&json!({"op":"contact","otherMain":remote_giant.main,"speed":get_native(driver.kernel(),0,89,1)?[0],"otherSpeed":speed,"time":time,"suppressed":get_native(driver.kernel(),1,29,1)?[0]!=0.})).map_err(|_|"Native Giant kart contact rejected")?;
                for _ in 0..result["compensate"].as_u64().unwrap_or(0) {
                    command_native(driver.kernel(), 81, 0., 0)?;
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
            if response {
                let opposite_normal = normal.map(|normal| normal.scale(-1.));
                if frame.remote.relay()
                    && pair_is_closing(
                        &remote,
                        &local,
                        [row.half_width, row.half_length],
                        [shape[1], shape[2]],
                        opposite_normal,
                    )
                {
                    let (other_linear, other_angular, _) = pair_response_with_normal(
                        &remote,
                        &local,
                        [row.half_width, row.half_length],
                        [shape[1], shape[2]],
                        opposite_normal,
                    );
                    frame
                        .remote
                        .apply_impulse(
                            &row.id,
                            other_linear
                                .scale(row.contact_scale)
                                .scale(f(balance))
                                .scale(framerate)
                                .values(),
                            other_angular
                                .scale(row.contact_scale)
                                .scale(f(balance))
                                .scale(framerate)
                                .values(),
                        )
                        .map_err(|_| "Native relay impulse rejected")?;
                }
                let linear = linear
                    .scale(row.contact_scale)
                    .scale(f(balance))
                    .scale(framerate)
                    .course();
                let angular = angular
                    .scale(row.contact_scale)
                    .scale(f(balance))
                    .scale(framerate)
                    .course();
                let mut impulse = linear.values().to_vec();
                impulse.extend(angular.values());
                put_native(driver.kernel(), 0, 400, &impulse)?;
                command_native(driver.kernel(), 77, strength, 1)?;
            }
            if let Some(contact) = contact.filter(|contact| contact.depth > 0.) {
                let separation = contact
                    .normal
                    .scale((contact.depth + 0.001) * row.contact_scale.min(1.));
                let local_shift = separation
                    .scale(-remote.mass / (local.mass + remote.mass))
                    .course();
                let body = get_native(driver.kernel(), 0, 0, 3)?;
                let position = V::read(&body).add(local_shift);
                put_native(driver.kernel(), 0, 0, &position.values())?;
                let remote_shift = separation.scale(local.mass / (local.mass + remote.mass));
                frame
                    .remote
                    .separate(&row.id, remote_shift.values())
                    .map_err(|_| "Native relay separation rejected")?;
                sampled_remote = sampled_remote.add(remote_shift);
            }
            if frame.remote.relay() {
                let body = get_native(driver.kernel(), 0, 0, 3)?;
                self.samples.insert(
                    row.id,
                    relay_contact::Sample {
                        local: V::new(f(body[0]), f(-body[2]), f(body[1])),
                        remote: sampled_remote,
                        time,
                        local_revision: driver.pose_revision,
                        remote_revision: row.contact_revision,
                        scales: sample_scales,
                    },
                );
            }
        }

        if frame.remote.relay() && contacts > 1 {
            for _ in 0..3 {
                let mut shifted = false;
                let rows = frame
                    .remote
                    .rows(self.roundtrip)
                    .map_err(|_| "Native overlap rows failed")?;
                for row in rows {
                    if let Some(random) = random.as_mut() {
                        if !random
                            .contact(&row.id)
                            .map_err(|_| "Native contact gate rejected")?
                        {
                            continue;
                        }
                    }
                    let remote_giant = row.giant.and_then(|id| frame.giants.get(&id));
                    if giant.is_some() && remote_giant.is_some_and(|g| g.flattened()) {
                        continue;
                    }
                    let scales = remote_giant.map_or([row.scale_x, row.scale_y], |g| {
                        [g.main_scale.x, g.main_scale.y]
                    });
                    let local = local_body(driver, &shape, collision_scale)?;
                    let mut remote = PairBody {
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
                    if let Some(contact) =
                        relay_contact::contact(&local, &remote, None).filter(|c| c.depth > 0.001)
                    {
                        let separation = contact
                            .normal
                            .scale((contact.depth + 0.001) * row.contact_scale.min(1.));
                        let shift = separation
                            .scale(-remote.mass / (local.mass + remote.mass))
                            .course();
                        let body = get_native(driver.kernel(), 0, 0, 3)?;
                        put_native(driver.kernel(), 0, 0, &V::read(&body).add(shift).values())?;
                        let shift = separation.scale(local.mass / (local.mass + remote.mass));
                        frame
                            .remote
                            .separate(&row.id, shift.values())
                            .map_err(|_| "Native overlap separation rejected")?;
                        remote.position = remote.position.add(shift);
                        frame
                            .remote
                            .mark_contact(&row.id, time as f64)
                            .map_err(|_| "Native contact marker rejected")?;
                        shifted = true;
                    }
                    if let Some(sample) = self.samples.get_mut(&row.id) {
                        sample.remote = remote.position;
                    }
                }
                if !shifted {
                    break;
                }
            }
            let body = get_native(driver.kernel(), 0, 0, 3)?;
            let local = V::new(f(body[0]), f(-body[2]), f(body[1]));
            for sample in self.samples.values_mut().filter(|s| s.time == time) {
                sample.local = local;
            }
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
