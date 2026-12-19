//! Original LteCoin slot12/slot13 in the existing Driver coordinator. No
//! host collision/radius/clock/rotation computation remains in native mode.
use crate::RuntimeError;
use bevy::prelude::*;
use openkart_simulation::app_runtime as core;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
fn err(s: impl ToString) -> RuntimeError {
    RuntimeError::message(&s.to_string())
}
fn f(v: f64) -> f64 {
    v as f32 as f64
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Configuration {
    positions: Vec<[f64; 3]>,
    radius: f64,
    eaten_life_ms: u32,
}
struct Binding {
    stay: u32,
    eaten: u32,
    stay_local: [f64; 16],
    eaten_local: [f64; 16],
}
pub(crate) struct ScenePlacement {
    pub scene: u32,
    pub parent: [f64; 16],
    pub visible: bool,
    pub restart_at: Option<u32>,
}
struct Coin {
    binding: Option<Binding>,
    position: [f64; 3],
    state: u8,
    eaten_at: u32,
    collector: [f64; 16],
    angle: f64,
    used: bool,
    destroyed: bool,
}
pub struct Fleet {
    coins: Vec<Coin>,
    radius: f64,
    eaten_life: u32,
    events: Vec<Value>,
}

#[derive(Clone, PartialEq, Serialize)]
pub(crate) struct CoinObservation {
    used: Vec<bool>,
}

impl CoinObservation {
    pub(crate) fn used_count(&self) -> usize {
        self.used.iter().filter(|&&used| used).count()
    }
}

impl Fleet {
    pub fn new(config: Configuration) -> Result<Self, RuntimeError> {
        // Shared by licence maps and the admitted B01's 164 authored ToLucci.
        // Keep a finite scene budget that covers the original source family.
        if config.positions.len() > 256
            || !config.radius.is_finite()
            || config.radius <= 0.
            || config.positions.iter().flatten().any(|v| !v.is_finite())
        {
            return Err(err("Invalid original coin resource"));
        }
        Ok(Self {
            coins: config
                .positions
                .into_iter()
                .map(|p| Coin {
                    position: p,
                    binding: None,
                    state: 0,
                    eaten_at: 0,
                    collector: crate::race_item_presentation::identity_mat4(),
                    angle: 0.,
                    used: false,
                    destroyed: false,
                })
                .collect(),
            radius: config.radius,
            eaten_life: config.eaten_life_ms,
            events: vec![],
        })
    }
    pub(crate) fn hook_kernel<K: core::Kernel>(
        &mut self,
        stage: u32,
        time: u32,
        phase: u32,
        driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
    ) -> Result<(), &'static str> {
        let p = driver.kernel().buffer(1, 0, 0, 0, 3, None)?;
        let position = [p[0], p[1], p[2]];
        let collector = if stage == 3 && self.coins.iter().any(|coin| matches!(coin.state, 1 | 2)) {
            crate::race_item_presentation::systems::place_world_matrix(driver.kart_anchor(false)?)
        } else {
            Self::position_anchor(position)
        };
        self.stage(stage, time, phase, driver.reset_phase, position, collector)
    }
    fn position_anchor(position: [f64; 3]) -> [f64; 16] {
        let mut anchor = crate::race_item_presentation::identity_mat4();
        anchor[12..15].copy_from_slice(&position);
        anchor
    }
    fn stage(
        &mut self,
        stage: u32,
        time: u32,
        phase: u32,
        reset: f64,
        position: [f64; 3],
        collector: [f64; 16],
    ) -> Result<(), &'static str> {
        match stage {
            // The shared driver publishes 3 (slot12), 5 (after course), then
            // 4 (slot13 pairing). Coins have no after-course callback; accepting
            // that phase must not advance, collect or retire a coin early.
            5 => {}
            3 => {
                for (index, coin) in self.coins.iter_mut().enumerate() {
                    if coin.destroyed {
                        continue;
                    }
                    match coin.state {
                        1 => {
                            coin.state = 2;
                            coin.eaten_at = time;
                            coin.used = true;
                            coin.collector = collector;
                            self.events.push(json!({"kind":"eaten","index":index,"position":position,"time":time}));
                        }
                        2 => {
                            if time.wrapping_sub(coin.eaten_at) >= self.eaten_life {
                                coin.state = 3;
                                self.events.push(json!({"kind":"hide","index":index}));
                            } else {
                                coin.collector = collector;
                                // Original LteCoin.slot12 repeats this callback
                                // on every alive eaten frame, even after phase2.
                                self.events.push(json!({"kind":"eaten","index":index,"position":position,"time":coin.eaten_at}));
                            }
                        }
                        0 => {
                            coin.angle =
                                f(f(f((time % 4000) as f64) * f(0.00050000002)) * f(3.141592));
                        }
                        _ => {}
                    }
                }
            }
            4 => {
                for (index, coin) in self.coins.iter_mut().enumerate() {
                    if coin.destroyed {
                        continue;
                    }
                    if coin.state == 0 && phase == 2 && reset == 0. {
                        let x = f(position[0] - coin.position[0]);
                        let y = f(position[1] - coin.position[1]);
                        let z = f(position[2] - coin.position[2]);
                        let distance = f(f(f(f(x * x) + f(y * y)) + f(z * z)).sqrt());
                        if distance.is_finite() && distance <= self.radius {
                            coin.state = 1;
                        }
                    }
                    if coin.state == 3 {
                        coin.destroyed = true;
                        self.events.push(json!({"kind":"destroy","index":index}));
                    }
                }
            }
            _ => return Err("Invalid coin coordinator phase"),
        }
        Ok(())
    }
    pub fn reset(&mut self) {
        for coin in &mut self.coins {
            coin.state = 0;
            coin.eaten_at = 0;
            coin.angle = 0.;
            coin.used = false;
            coin.destroyed = false;
        }
        self.events.clear();
    }

    pub(crate) fn observation(&self) -> CoinObservation {
        CoinObservation {
            used: self.coins.iter().map(|coin| coin.used).collect(),
        }
    }
    pub fn snapshot(&self) -> Value {
        json!(self.observation())
    }
    pub fn drain_events(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.events)
    }
    pub fn placement(&self, index: usize) -> Option<([f64; 16], bool, bool, bool)> {
        let c = self.coins.get(index)?;
        let root = if c.used {
            c.collector
        } else if c.angle == 0. {
            Self::position_anchor(c.position)
        } else {
            let y = crate::process_fx::angle_sin(c.angle / 2.);
            let w = crate::process_fx::angle_cos(c.angle / 2.);
            let y2 = y + y;
            let cos = 1. - y * y2;
            let sin = w * y2;
            let mut root = Self::position_anchor(c.position);
            root[0] = cos;
            root[2] = 0. - sin;
            root[8] = 0. + sin;
            root[10] = cos;
            root
        };
        Some((root, !c.used, c.used, c.state != 3 && !c.destroyed))
    }
    pub fn scene_placements(&self) -> Vec<ScenePlacement> {
        let mut out = vec![];
        for (index, coin) in self.coins.iter().enumerate() {
            let Some(binding) = &coin.binding else {
                continue;
            };
            let Some((root, stay, eaten, visible)) = self.placement(index) else {
                continue;
            };
            let multiply = |local: [f64; 16]| {
                crate::actor_math::wide(crate::actor_math::mul(
                    crate::actor_math::affine(root),
                    crate::actor_math::affine(local),
                ))
            };
            out.push(ScenePlacement {
                scene: binding.stay,
                parent: multiply(binding.stay_local),
                visible: visible && stay,
                restart_at: None,
            });
            out.push(ScenePlacement {
                scene: binding.eaten,
                parent: multiply(binding.eaten_local),
                visible: visible && eaten,
                restart_at: (visible && eaten).then_some(coin.eaten_at),
            });
        }
        out
    }
    pub fn command(&mut self, c: &Value) -> Result<Value, RuntimeError> {
        match c["op"].as_str().unwrap_or("") {
            "bind-sources"=>{let index=c["index"].as_u64().ok_or_else(||err("Invalid coin binding index"))?as usize;let binding=Binding{stay:c["stay"].as_u64().ok_or_else(||err("Invalid coin stay scene"))?as u32,eaten:c["eaten"].as_u64().ok_or_else(||err("Invalid coin eaten scene"))?as u32,stay_local:serde_json::from_value(c["stayLocal"].clone()).map_err(err)?,eaten_local:serde_json::from_value(c["eatenLocal"].clone()).map_err(err)?};if binding.stay_local.iter().chain(binding.eaten_local.iter()).any(|v|!v.is_finite()){return Err(err("Invalid coin source matrix"))}let coin=self.coins.get_mut(index).ok_or_else(||err("Foreign coin binding"))?;if coin.binding.is_some(){return Err(err("Coin source already bound"))}coin.binding=Some(binding);Ok(Value::Null)},
            "diagnostic-hook"=>{let p=serde_json::from_value::<[f64;3]>(c["position"].clone()).map_err(err)?;if p.iter().any(|v|!v.is_finite()){return Err(err("Invalid coin diagnostic position"))}self.stage(c["stage"].as_u64().unwrap_or(0)as u32,core::number_word(c["time"].as_f64().unwrap_or(0.)),c["phase"].as_u64().unwrap_or(0)as u32,c["reset"].as_f64().unwrap_or(0.),p,Self::position_anchor(p)).map_err(err)?;Ok(Value::Null)},
            "observe"=>Ok(json!(self.coins.iter().map(|c|json!({"state":(["stay","pending","eaten","removed"][c.state as usize]),"eatenAt":c.eaten_at,"active":c.state!=3&&!c.destroyed,"removeRequested":c.state==3||c.destroyed,"destroyed":c.destroyed,"target":c.state==1||c.state==2,"used":c.used})).collect::<Vec<_>>())),
            "reset" => {
                self.reset();
                Ok(Value::Null)
            }
            "flags" => Ok(self.snapshot()),
            "events" => Ok(json!(self.drain_events())),
            "placements" => Ok(json!((0..self.coins.len())
                .filter_map(|i| self.placement(i))
                .collect::<Vec<_>>())),
            _ => Err(err("Unknown coin owner command")),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eaten_source_follows_the_collectors_basis_without_rebasing_the_clock() {
        let mut fleet = Fleet::new(Configuration {
            positions: vec![[0.; 3]],
            radius: 2.,
            eaten_life_ms: 100,
        })
        .unwrap();
        let identity = Fleet::position_anchor([0.; 3]);
        let local = Fleet::position_anchor([0., 0., 2.]);
        fleet.coins[0].binding = Some(Binding {
            stay: 1,
            eaten: 2,
            stay_local: identity,
            eaten_local: local,
        });
        assert_eq!(fleet.scene_placements()[1].restart_at, None);
        fleet.stage(4, 30, 2, 0., [0.; 3], identity).unwrap();
        let mut turned = Fleet::position_anchor([5., 6., 7.]);
        turned[0] = 0.;
        turned[2] = -1.;
        turned[8] = 1.;
        turned[10] = 0.;
        fleet.stage(3, 31, 2, 0., [5., 6., 7.], turned).unwrap();
        let rows = fleet.scene_placements();
        assert_eq!((rows[0].visible, rows[1].visible), (false, true));
        assert_eq!(&rows[1].parent[12..15], &[7., 6., 7.]);
        assert_eq!(rows[1].restart_at, Some(31));
        fleet.stage(3, 40, 2, 0., [0.; 3], identity).unwrap();
        let rows = fleet.scene_placements();
        assert_eq!(&rows[1].parent[12..15], &[0., 0., 2.]);
        assert_eq!(rows[1].restart_at, Some(31));
        fleet.reset();
        let rows = fleet.scene_placements();
        assert_eq!((rows[0].visible, rows[1].visible), (true, false));
        assert_eq!(rows[1].restart_at, None);
        assert!(fleet.drain_events().is_empty());
    }

    #[test]
    fn coins_follow_the_complete_driver_cycle_without_collecting_before_pairing() {
        let mut fleet = Fleet::new(Configuration {
            positions: vec![[0., 0., 0.]],
            radius: 2.,
            eaten_life_ms: 100,
        })
        .unwrap();
        for stage in [3, 5] {
            fleet
                .stage(stage, 0, 2, 0., [0.; 3], Fleet::position_anchor([0.; 3]))
                .unwrap();
            assert_eq!(fleet.coins[0].state, 0);
            assert!(fleet.drain_events().is_empty());
        }
        fleet
            .stage(4, 0, 2, 0., [0.; 3], Fleet::position_anchor([0.; 3]))
            .unwrap();
        assert_eq!(fleet.coins[0].state, 1);
        assert!(!fleet.coins[0].used);
        fleet
            .stage(3, 1, 2, 0., [0.; 3], Fleet::position_anchor([0.; 3]))
            .unwrap();
        assert!(fleet.coins[0].used);
        assert_eq!(fleet.drain_events()[0]["kind"], "eaten");
        fleet
            .stage(5, 101, 2, 0., [0.; 3], Fleet::position_anchor([0.; 3]))
            .unwrap();
        assert_eq!(fleet.coins[0].state, 2);
        fleet
            .stage(3, 101, 2, 0., [0.; 3], Fleet::position_anchor([0.; 3]))
            .unwrap();
        assert_eq!(fleet.drain_events()[0]["kind"], "hide");
        fleet
            .stage(4, 101, 2, 0., [0.; 3], Fleet::position_anchor([0.; 3]))
            .unwrap();
        assert_eq!(fleet.drain_events()[0]["kind"], "destroy");
        assert!(fleet
            .stage(99, 101, 2, 0., [0.; 3], Fleet::position_anchor([0.; 3]))
            .is_err());
    }
}
// PARITY-LOCK(coin-source-trig): preserve original Group Euler Y rotation and
// f32 angle stages, including pending->eaten next-slot12 timing. Candidate LUT
// or fused distance/trig risks boundary collection and visual ULP differences;
// require coin phase/geometry/rotation oracle and CPU/GPU A/B; NOT_MEASURED.
