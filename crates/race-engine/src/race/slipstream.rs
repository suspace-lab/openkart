//! Original peer trail/slipstream and catch-up policy state in the Main World.
use bevy::prelude::*;
use openkart_simulation::peer_driving;
use serde_json::{json, Value};

use crate::{RuntimeError, RuntimeErrorExt};
use openkart_rules::wire::{boolean_or_false, number_or_zero, text_or_empty};
fn f(v: f64) -> f64 {
    v as f32 as f64
}
fn point(v: &Value) -> [f64; 3] {
    [
        number_or_zero(&v["x"]),
        number_or_zero(&v["y"]),
        number_or_zero(&v["z"]),
    ]
}
fn value(v: [f64; 3]) -> Value {
    json!({"x":v[0],"y":v[1],"z":v[2]})
}
fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    crate::race_transfer::number_hypot3(a[0] - b[0], a[1] - b[1], a[2] - b[2])
}
fn err(s: &str) -> RuntimeError {
    RuntimeError::message(s)
}
pub struct Slipstream {
    charge_ms: f64,
    history: Vec<(String, Vec<[f64; 3]>)>,
    charge_start: Option<f64>,
    active_start: Option<f64>,
    cooldown_start: Option<f64>,
    presentation_visible: bool,
    hud_active: bool,
    driver: Option<(u32, u32)>,
    presentation: Option<(u32, u32, String)>,
}
impl Slipstream {
    pub fn new(v: &Value) -> Result<Self, RuntimeError> {
        let charge = v["chargeMs"].as_f64().unwrap_or(2500.);
        if !charge.is_finite() || charge < 0. {
            return Err(err("Invalid slipstream charge time"));
        }
        Ok(Self {
            charge_ms: charge,
            history: vec![],
            charge_start: None,
            active_start: None,
            cooldown_start: None,
            presentation_visible: false,
            hud_active: false,
            driver: None,
            presentation: None,
        })
    }
    pub(crate) fn presentation_flags(
        &self,
        session: u32,
        subject: Option<&str>,
        local: bool,
    ) -> Option<(bool, bool)> {
        let matches = if local {
            self.driver.is_some_and(|(owner, _)| owner == session)
        } else {
            subject.is_some_and(|subject| {
                self.presentation
                    .as_ref()
                    .is_some_and(|(owner, _, id)| *owner == session && id == subject)
            })
        };
        matches.then_some((self.presentation_visible, self.hud_active))
    }

    pub(crate) fn belongs_to_race(&self, session: u32, race: u32) -> bool {
        self.driver == Some((session, race))
            || self
                .presentation
                .as_ref()
                .is_some_and(|(owner, handle, _)| (*owner, *handle) == (session, race))
    }

    fn authored_parameters(
        &self,
        world: &mut impl crate::race_modes::ModeContext,
    ) -> Result<Option<peer_driving::Parameters>, RuntimeError> {
        let Some((session, race)) = self.driver else {
            return Ok(None);
        };
        world.validate_driver(session, race)?;
        let words = world
            .buffer(
                1,
                0,
                0,
                peer_driving::CONFIG_OFFSET,
                peer_driving::CONFIG_LEN,
                None,
            )
            .map_err(err)?;
        Ok(peer_driving::Parameters::decode(&words))
    }

    fn publish_scale(
        world: &mut impl crate::race_modes::ModeContext,
        scale: f64,
    ) -> Result<(), RuntimeError> {
        world
            .buffer(1, 0, 0, peer_driving::DRAFT_SCALE, 1, Some(&[scale]))
            .map_err(err)?;
        Ok(())
    }

    pub fn snapshot(&self) -> Value {
        json!({"chargeMs":self.charge_ms,"history":self.history.iter().map(|(id,rows)|json!([id,rows.iter().map(|p|value(*p)).collect::<Vec<_>>()])).collect::<Vec<_>>(),"chargeStart":self.charge_start,"activeStart":self.active_start,"cooldownStart":self.cooldown_start,"presentationVisible":self.presentation_visible,"hudActive":self.hud_active})
    }
    pub fn command(&mut self, world: &mut World, cmd: &Value) -> Result<Value, RuntimeError> {
        self.command_with(&mut crate::race_modes::LegacyModeContext(world), cmd)
    }
    pub(crate) fn command_with<C: crate::race_modes::ModeContext>(
        &mut self,
        world: &mut C,
        c: &Value,
    ) -> Result<Value, RuntimeError> {
        let peers = c["peers"].as_array().cloned().unwrap_or_default();
        match text_or_empty(&c["op"]) {
            "bind-presentation" => {
                let session = number_or_zero(&c["session"]) as u32;
                let race = number_or_zero(&c["race"]) as u32;
                let id = text_or_empty(&c["playerId"]);
                if id.is_empty() || id.len() > 128 {
                    return Err(err("Invalid draft presentation identity"));
                }
                world.validate_driver(session, race)?;
                let binding = (session, race, id.to_owned());
                if self
                    .presentation
                    .as_ref()
                    .is_some_and(|old| *old != binding)
                {
                    return Err(err("Draft presentation cannot change owner"));
                }
                self.presentation = Some(binding);
                return Ok(Value::Null);
            }
            "bind-driver" => {
                let binding = (
                    number_or_zero(&c["session"]) as u32,
                    number_or_zero(&c["race"]) as u32,
                );
                world.validate_driver(binding.0, binding.1)?;
                if self.driver.is_some_and(|old| old != binding) {
                    return Err(err("Draft driver cannot change owner"));
                }
                self.driver = Some(binding);
                return Ok(Value::Null);
            }
            "reset" => {
                if self.authored_parameters(world)?.is_some() {
                    Self::publish_scale(world, 1.)?;
                }
                self.history.clear();
                self.charge_start = None;
                self.active_start = None;
                self.cooldown_start = None;
                self.presentation_visible = false;
                self.hud_active = false;
                return Ok(Value::Null);
            }
            "catchup" | "charger" => {
                let progress = number_or_zero(&c["progress"]);
                if !progress.is_finite() || progress < 0. {
                    return Ok(if text_or_empty(&c["op"]) == "catchup" {
                        json!({"drag":1.,"steering":1.})
                    } else {
                        Value::Null
                    });
                }
                let mut leader = progress;
                for peer in &peers {
                    if let Some(v) = peer["progress"]["distance"].as_f64() {
                        if v.is_finite() && v >= 0. && v > leader {
                            leader = v;
                        }
                    }
                }
                if text_or_empty(&c["op"]) == "charger" {
                    if leader == progress {
                        return Ok(Value::Null);
                    }
                    let gap = f(leader - progress);
                    return Ok(json!(if gap >= f(701.) {
                        f(1.8)
                    } else if gap >= f(401.) {
                        f(1.4)
                    } else if gap >= f(201.) {
                        f(1.2)
                    } else {
                        1.
                    }));
                }
                let gap = f(f(leader - progress).max(0.));
                if gap == 0. {
                    return Ok(json!({"drag":1.,"steering":1.}));
                }
                let drag = if gap < f(300.) {
                    f(f(1.) - f(gap / f(400.)).min(f(0.1)))
                } else {
                    f(f(1.) - f(f(0.1) + f(gap / f(16000.)).min(f(0.05))))
                };
                let steering = f(f(1.) - f(gap / f(1000.)).min(f(0.05)));
                return Ok(json!({"drag":drag,"steering":steering}));
            }
            "update" => {}
            _ => return Err(err("Unknown slipstream command")),
        }
        let authored = self.authored_parameters(world)?;
        let mut position = point(&c["position"]);
        let mut speed = number_or_zero(&c["speed"]);
        if self.driver.is_some() {
            let body = world
                .buffer(1, 0, 0, 0, 6, None)
                .map_err(|s| RuntimeError::message(s))?;
            position = body[..3].try_into().unwrap();
            speed = crate::race_transfer::number_hypot3(body[3], body[4], body[5]) * 3.6;
        }
        let time = number_or_zero(&c["time"]);
        let (duration, multiplier) = if let Some(params) = authored {
            let tick = world
                .buffer(1, 0, 0, peer_driving::DRAFT_TICK, 1, None)
                .map_err(err)?[0];
            (tick, params.draft_multiplier)
        } else {
            (
                c["duration"].as_f64().unwrap_or(0.),
                c["multiplier"].as_f64().unwrap_or(1.),
            )
        };
        let scale = self.advance(
            time,
            position,
            speed,
            &peers,
            (duration, multiplier),
            boolean_or_false(&c["suspended"]),
        );
        if authored.is_some() {
            Self::publish_scale(world, scale)?;
        }
        Ok(json!(scale))
    }

    fn advance(
        &mut self,
        time: f64,
        position: [f64; 3],
        speed: f64,
        peers: &[Value],
        (duration, multiplier): (f64, f64),
        suspended: bool,
    ) -> f64 {
        self.hud_active = self.active_start.is_some();
        self.history
            .retain(|(id, _)| peers.iter().any(|p| text_or_empty(&p["playerId"]) == id));
        let mut following = false;
        for peer in peers {
            let p = point(&peer["position"]);
            let forward = point(&peer["forward"]);
            if !p.iter().chain(forward.iter()).all(|v| v.is_finite()) {
                continue;
            }
            let id = text_or_empty(&peer["playerId"]);
            let index = if let Some(index) = self.history.iter().position(|v| v.0 == id) {
                index
            } else {
                self.history.push((id.into(), vec![]));
                self.history.len() - 1
            };
            let trail = &mut self.history[index].1;
            if trail.is_empty() || distance(p, *trail.last().unwrap()) > 6. {
                trail.push(p);
                if trail.len() > 5 {
                    trail.remove(0);
                }
            }
            if following || trail.len() < 2 || distance(p, position) > 50. {
                continue;
            }
            for index in (0..trail.len()).rev() {
                if distance(trail[index], position) >= 6. {
                    continue;
                }
                if index == trail.len() - 1 {
                    let ahead = std::array::from_fn::<_, 3, _>(|i| p[i] - position[i]);
                    if ahead[0] * forward[0] + ahead[1] * forward[1] + ahead[2] * forward[2] < 0. {
                        break;
                    }
                }
                following = true;
                break;
            }
        }
        if !time.is_finite()
            || !speed.is_finite()
            || !multiplier.is_finite()
            || !duration.is_finite()
            || duration <= 0.
            || multiplier <= 1.
            || multiplier > 4.
            || suspended
            || speed < 100.
        {
            following = false;
        }
        if let Some(start) = self.active_start {
            // Native P2626/P3563 clear charging while consuming an active window,
            // including its expiry frame. A frame gap may skip every intermediate tick.
            self.charge_start = None;
            self.presentation_visible = false;
            if time > start + duration {
                self.active_start = None;
                self.cooldown_start = Some(time);
            } else {
                return f(multiplier);
            }
        }
        if following {
            if self.cooldown_start.is_some_and(|v| time < v + 3000.) {
                self.presentation_visible = false;
                return 1.;
            }
            self.presentation_visible = true;
            let start = *self.charge_start.get_or_insert(time);
            if self.charge_ms == 0. || time > start + self.charge_ms {
                self.active_start = Some(time);
                if self.charge_ms == 0. {
                    self.charge_start = None;
                    self.presentation_visible = false;
                    self.hud_active = true;
                }
                return f(multiplier);
            }
            return 1.;
        }
        self.charge_start = None;
        self.presentation_visible = false;
        1.
    }
}

#[cfg(test)]
mod presentation_tests {
    use super::*;
    use openkart_simulation::app_runtime as core;
    use openkart_simulation::app_runtime::Kernel;

    #[test]
    fn per_kart_draft_changes_longitudinal_force_only_inside_burst() {
        for multiplier in [f(1.10), f(1.15), 1.] {
            let mut world = World::new();
            world.init_resource::<crate::simulation::Owner>();
            world.init_resource::<crate::race_lifecycle::Sessions>();
            let session = crate::simulation::begin(&mut world).unwrap();
            let race = crate::race_lifecycle::create(&mut world, session, &[], true).unwrap();
            assert_eq!(
                core::batch_in_world(&mut world, &[51], &[1., 2., 0., 0., 0., 0.]).unwrap(),
                [0.]
            );
            let mut kart = [0.; 512];
            kart[5] = 40.;
            kart[9] = 1.;
            kart[72] = 2000.; // live forward acceleration
            kart[71] = 1.; // drive scale
            kart[196] = 1.; // average ground normal Y
            kart[384] = 1.; // throttle
            kart[peer_driving::DRAFT_SCALE] = 1.;
            kart[peer_driving::DRAFT_TICK] = 2000.;
            kart[peer_driving::CONFIG_OFFSET..][..peer_driving::CONFIG_LEN].copy_from_slice(
                &peer_driving::Parameters {
                    draft_multiplier: multiplier,
                    ..Default::default()
                }
                .encode(),
            );
            core::buffer_in_world(&mut world, 1, 0, 0, 0, kart.len(), Some(&kart)).unwrap();
            let mut packet = [0.; 43];
            packet[1] = -1.;
            crate::race_lifecycle::closed::configure(&mut world, session, race, &packet).unwrap();
            let mode = crate::race_modes::create(&mut world, "slipstream", "{}").unwrap();
            crate::race_modes::invoke(
                &mut world,
                mode,
                &json!({"op":"bind-driver","session":session,"race":race}),
            )
            .unwrap();

            let advance = |world: &mut World, time, x, suspended| {
                let (state, scale) = crate::race_modes::invoke(world, mode, &json!({
                    "op":"update","time":time,"suspended":suspended,
                    "peers":[{"playerId":"lead","position":{"x":x,"y":0,"z":0},"forward":{"x":1,"y":0,"z":0}}]
                })).unwrap();
                let force = core::with_kernel(world, |kernel| {
                    kernel.buffer(1, 0, 0, 128, 3, Some(&[0.; 3]))?;
                    kernel.command(8, 0.002, 0)?;
                    Ok(kernel.buffer(1, 0, 0, 130, 1, None)?[0])
                })
                .unwrap();
                assert_eq!(force, f(2000. * scale.as_f64().unwrap()));
                (state, scale)
            };

            assert_eq!(advance(&mut world, 100, 0, false).1, json!(1.));
            let (charging, scale) = advance(&mut world, 200, 10, false);
            assert_eq!(charging["presentationVisible"], multiplier > 1.);
            assert_eq!(scale, json!(1.));
            assert_eq!(advance(&mut world, 2700, 10, false).1, json!(1.));
            assert_eq!(advance(&mut world, 2701, 10, false).1, json!(multiplier));
            let (burst, scale) = advance(&mut world, 4701, 10, false);
            assert_eq!(burst["hudActive"], multiplier > 1.);
            assert_eq!(scale, json!(multiplier));
            let (expiry, scale) = advance(&mut world, 4702, 10, false);
            assert_eq!(expiry["hudActive"], multiplier > 1.);
            assert_eq!(scale, json!(1.));
            assert_eq!(advance(&mut world, 4703, 10, false).0["hudActive"], false);

            advance(&mut world, 7702, 10, false);
            assert_eq!(advance(&mut world, 10203, 10, false).1, json!(multiplier));
            crate::race_modes::invoke(&mut world, mode, &json!({"op":"reset"})).unwrap();
            assert_eq!(
                core::buffer_in_world(&mut world, 1, 0, 0, peer_driving::DRAFT_SCALE, 1, None)
                    .unwrap(),
                [1.]
            );
            let (reset, scale) = advance(&mut world, 10204, 10, false);
            assert_eq!(reset["presentationVisible"], false);
            assert_eq!(reset["hudActive"], false);
            assert_eq!(scale, json!(1.));
        }
    }

    #[test]
    fn draft_inputs_match_session_and_subject_without_copying_state() {
        let mut local = Slipstream::new(&json!({})).unwrap();
        local.driver = Some((7, 11));
        local.presentation_visible = true;
        assert_eq!(local.presentation_flags(7, None, true), Some((true, false)));
        assert_eq!(local.presentation_flags(8, None, true), None);
        assert_eq!(local.presentation_flags(7, None, false), None);
        let mut remote = Slipstream::new(&json!({})).unwrap();
        remote.presentation = Some((7, 11, "peer".into()));
        remote.hud_active = true;
        assert_eq!(
            remote.presentation_flags(7, Some("peer"), false),
            Some((false, true))
        );
        assert_eq!(remote.presentation_flags(7, Some("other"), false), None);
        assert_eq!(remote.presentation_flags(8, Some("peer"), false), None);
        assert_eq!(remote.presentation_flags(7, None, true), None);
    }
}
