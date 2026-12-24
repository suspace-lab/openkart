//! P872 authored ChallengeItem target selection, pose/quaternion and static
//! route identity. Content/model bytes remain the existing resource catalog.
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
use openkart_rules::item_presentation::ItemPoseRow;
use openkart_rules::lesson::{TargetFlags, TargetObservation};
use openkart_rules::wire::{number_or_zero, text_or_empty};
use serde_json::{json, Value};
fn err(s: impl ToString) -> RuntimeError {
    RuntimeError::message(&s.to_string())
}
fn vec3(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    if a.len() != 3 {
        return None;
    }
    let out = [a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?];
    out.iter().all(|v| v.is_finite()).then_some(out)
}
struct Target {
    index: usize,
    model: String,
    damage: bool,
    position: [f64; 3],
    matrix: [f64; 16],
    quaternion: [f64; 4],
    hit: bool,
    struck: bool,
    route: f64,
}

impl Target {
    fn flags(&self) -> TargetFlags {
        TargetFlags {
            damage: self.damage,
            hit: self.hit,
            struck: self.struck,
        }
    }
}

pub struct Owner {
    targets: Vec<Target>,
    bound: bool,
    total_laps: u32,
}
fn quaternion(m: [f64; 16]) -> [f64; 4] {
    crate::actor_math::quaternion_number(m)
}

impl Owner {
    pub fn new(v: &Value) -> Result<Self, RuntimeError> {
        let sources = v["sources"]
            .as_array()
            .ok_or_else(|| err("Missing target dummy sources"))?;
        let mut targets = vec![];
        for (index, source) in sources.iter().enumerate() {
            let name = text_or_empty(&source["name"]);
            let target_suffix = name
                .strip_prefix("target")
                .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()));
            let model = if target_suffix.is_some() {
                v["targetName"].as_str().unwrap_or("target")
            } else {
                match name {
                    "target_scaver" => "scaver",
                    "target_brodi" => "brodi",
                    "iron" => "iron",
                    _ => continue,
                }
            };
            if ![
                "target",
                "target2",
                "target_flint",
                "scaver",
                "brodi",
                "iron",
            ]
            .contains(&model)
            {
                return Err(err("Original target model invalid"));
            }
            let position = vec3(&source["transform"]["position"])
                .ok_or_else(|| err("Original target position invalid"))?;
            let rows = source["transform"]["basis"]
                .as_array()
                .filter(|v| v.len() == 3)
                .ok_or_else(|| err("Original target basis invalid"))?;
            let basis = [
                vec3(&rows[0]).ok_or_else(|| err("Target axis invalid"))?,
                vec3(&rows[1]).ok_or_else(|| err("Target axis invalid"))?,
                vec3(&rows[2]).ok_or_else(|| err("Target axis invalid"))?,
            ];
            let matrix = [
                basis[0][0],
                basis[0][1],
                basis[0][2],
                0.,
                basis[1][0],
                basis[1][1],
                basis[1][2],
                0.,
                basis[2][0],
                basis[2][1],
                basis[2][2],
                0.,
                position[0],
                position[1],
                position[2],
                1.,
            ];
            targets.push(Target {
                index,
                model: model.into(),
                damage: model != "iron" && !v["preserveTargets"].as_bool().unwrap_or(false),
                position,
                matrix,
                quaternion: quaternion(matrix),
                hit: false,
                struck: false,
                route: 0.,
            });
        }
        if targets.len() > 8 {
            return Err(err("Original target capacity"));
        }
        Ok(Self {
            targets,
            bound: false,
            total_laps: number_or_zero(&v["totalLaps"]) as u32,
        })
    }
    pub(crate) fn len(&self) -> usize {
        self.targets.len()
    }

    pub(crate) fn item_poses(&self) -> impl Iterator<Item = ItemPoseRow> + '_ {
        self.targets
            .iter()
            .enumerate()
            .filter(|(_, target)| !target.hit)
            .map(|(index, target)| {
                let basis = std::array::from_fn(|column| {
                    std::array::from_fn(|row| target.matrix[column * 4 + row])
                });
                (format!("ai-{index}"), target.position, basis)
            })
    }

    pub(crate) fn first_unstruck(&self) -> Option<[f64; 3]> {
        self.targets
            .iter()
            .find(|t| !t.hit && !t.struck)
            .map(|t| t.position)
    }

    pub fn descriptors(&self) -> Value {
        json!(self
            .targets
            .iter()
            .map(|t| json!({"index":t.index,"model":t.model,"damage":t.damage}))
            .collect::<Vec<_>>())
    }
    pub fn snapshot(&self) -> Value {
        json!({"targets":self.targets.iter().map(Target::flags).collect::<Vec<_>>()})
    }
    pub(crate) fn flags_at(&self, index: usize) -> Option<TargetFlags> {
        self.targets.get(index).map(Target::flags)
    }

    pub(crate) fn strike(&mut self, index: usize) -> Result<(), RuntimeError> {
        let target = self
            .targets
            .get_mut(index)
            .ok_or_else(|| err("Foreign target"))?;
        target.struck = true;
        target.hit = target.damage;
        Ok(())
    }

    pub(crate) fn observe<C: crate::race_modes::ModeContext>(
        &mut self,
        world: &mut C,
        index: usize,
    ) -> Result<TargetObservation, RuntimeError> {
        self.bind(world)?;
        self.observation(index)
    }

    fn observation(&self, index: usize) -> Result<TargetObservation, RuntimeError> {
        let target = self
            .targets
            .get(index)
            .ok_or_else(|| err("Foreign target"))?;
        let q = target.quaternion;
        let rows = openkart_simulation::kart_basis::basis([q[3], q[0], q[1], q[2]]);
        Ok(TargetObservation {
            position: target.position,
            right: [rows[0][0], rows[1][0], rows[2][0]],
            up: [rows[0][2], rows[1][2], rows[2][2]],
            progress: target.route,
            finished: target.hit,
            damage: target.damage,
        })
    }

    fn bind<C: crate::race_modes::ModeContext>(
        &mut self,
        world: &mut C,
    ) -> Result<(), RuntimeError> {
        if self.bound {
            return Ok(());
        }
        for target in &mut self.targets {
            target.route = (|| -> Result<f64, &'static str> {
                let p = target.position;
                let io = world.buffer(3, 5, 0, 0, 128, None)?;
                let result = (|| {
                    world.buffer(3, 5, 0, 1, 3, Some(&[p[0], p[2], -p[1]]))?;
                    let metadata = world.buffer(3, 5, 0, 120, 2, None)?;
                    let section = metadata[1];
                    world.buffer(3, 5, 0, 0, 1, Some(&[section]))?;
                    world.project_route()?;
                    let local = world.buffer(3, 5, 0, 10, 1, None)?[0];
                    let last = world.buffer(3, 0, 0, section as usize * 8, 1, None)?[0];
                    Ok((-last + local) as f32 as f64)
                })();
                world.buffer(3, 5, 0, 0, 128, Some(&io))?;
                result
            })()
            .map_err(err)?;
        }
        self.bound = true;
        Ok(())
    }
    pub fn command(&mut self, world: &mut World, cmd: &Value) -> Result<Value, RuntimeError> {
        self.command_with(&mut crate::race_modes::LegacyModeContext(world), cmd)
    }
    pub(crate) fn command_with<C: crate::race_modes::ModeContext>(
        &mut self,
        world: &mut C,
        c: &Value,
    ) -> Result<Value, RuntimeError> {
        match text_or_empty(&c["op"]) {
            "descriptors" => Ok(self.descriptors()),
            "flags" => Ok(self.snapshot()),
            "bind" => {
                self.bind(world)?;
                Ok(Value::Null)
            }
            "observe-pose" => {
                let t = self
                    .targets
                    .get(
                        crate::json_number::u32(&c["index"])
                            .ok_or_else(|| err("Invalid target index"))?
                            as usize,
                    )
                    .ok_or_else(|| err("Foreign target"))?;
                let q = t.quaternion;
                let rows = openkart_simulation::kart_basis::basis([q[3], q[0], q[1], q[2]]);
                let f = |v: f64| (v as f32) as f64;
                let v = |v: [f64; 3]| json!({"x":v[0],"y":v[1],"z":v[2]});
                Ok(
                    json!({"position":v([t.position[0],t.position[2],f(-t.position[1])]),"right":v([rows[0][0],rows[2][0],f(-rows[1][0])]),"forward":v([f(-rows[0][1]),f(-rows[2][1]),rows[1][1]]),"up":v([rows[0][2],rows[2][2],f(-rows[1][2])])}),
                )
            }
            "query" => {
                self.bind(world)?;
                let index = crate::json_number::u32(&c["index"])
                    .ok_or_else(|| err("Invalid target index"))?
                    as usize;
                Ok(json!(self.observation(index)?))
            }
            "route" => {
                self.bind(world)?;
                let t = self
                    .targets
                    .get(
                        crate::json_number::u32(&c["index"])
                            .ok_or_else(|| err("Invalid target index"))?
                            as usize,
                    )
                    .ok_or_else(|| err("Foreign target"))?;
                Ok(json!({"distance":t.route,"lap":if t.hit{self.total_laps+1}else{0}}))
            }
            "pose" => {
                let t = self
                    .targets
                    .get(
                        crate::json_number::u32(&c["index"])
                            .ok_or_else(|| err("Invalid target index"))?
                            as usize,
                    )
                    .ok_or_else(|| err("Foreign target"))?;
                let q = t.quaternion;
                Ok(
                    json!({"x":t.position[0],"y":t.position[1],"z":t.position[2],"timeMs":number_or_zero(&c["time"]),"status":0,"quaternion":{"x":q[0],"y":q[1],"z":q[2],"w":q[3]}}),
                )
            }
            "matrix" => {
                let t = self
                    .targets
                    .get_mut(
                        crate::json_number::u32(&c["index"])
                            .ok_or_else(|| err("Invalid target index"))?
                            as usize,
                    )
                    .ok_or_else(|| err("Foreign target"))?;
                let scene = number_or_zero(&c["scene"]) as u32;
                let node = number_or_zero(&c["node"]) as u32;
                t.matrix = world
                    .scene_matrix(scene, node)
                    .ok_or_else(|| err("Target scene matrix unavailable"))?;
                t.quaternion = quaternion(t.matrix);
                Ok(Value::Null)
            }
            "strike" => {
                let index = crate::json_number::u32(&c["index"])
                    .ok_or_else(|| err("Invalid target index"))?
                    as usize;
                self.strike(index).map(|()| Value::Null)
            }
            "hit" => {
                let t = self
                    .targets
                    .get_mut(
                        crate::json_number::u32(&c["index"])
                            .ok_or_else(|| err("Invalid target index"))?
                            as usize,
                    )
                    .ok_or_else(|| err("Foreign target"))?;
                t.hit = c["hit"].as_bool().unwrap_or(false);
                Ok(Value::Null)
            }
            "reset" => {
                for t in &mut self.targets {
                    t.hit = false;
                    t.struck = false;
                }
                Ok(Value::Null)
            }
            _ => Err(err("Unknown license target command")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_target_observation_preserves_the_public_query() {
        let mut owner = Owner {
            targets: vec![Target {
                index: 0,
                model: "target".to_owned(),
                damage: true,
                position: [2., -3., 4.],
                matrix: [0.; 16],
                quaternion: [0., 0., 0., 1.],
                hit: true,
                struck: true,
                route: 31.25,
            }],
            bound: true,
            total_laps: 1,
        };
        let mut world = World::new();
        let observed = owner
            .observe(&mut crate::race_modes::LegacyModeContext(&mut world), 0)
            .unwrap();
        let wire = owner
            .command(&mut world, &json!({"op":"query","index":0}))
            .unwrap();
        assert_eq!(json!(observed), wire);
        assert_eq!(
            wire,
            json!({
                "position":[2.,-3.,4.], "right":[1.,0.,0.], "up":[0.,0.,1.],
                "progress":31.25, "finished":true, "damage":true,
            })
        );
    }
}
// PARITY-LOCK(target-Number-quaternion): match existing Three Number arithmetic
// and strict branch order. Candidate f32/glam conversion risks rotated dummies;
// require source transform/quaternion/route and CPU/GPU A/B; NOT_MEASURED.
