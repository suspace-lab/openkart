//! Cached direct ECS read/query context for the actual Drift render phase.
use super::*;
use crate::{
    dynamic::ecs::{Geometry, GeometryIndex},
    kart::{storage::Owner, KartColumns},
    road_columns::RoadColumns,
};
use bevy_ecs::{
    prelude::*,
    system::{SystemParam, SystemState},
    world::WorldId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeline {
    pub state: u32,
    pub mode: u32,
    pub exceed: bool,
    pub team: bool,
}
/// Actual Drift dependencies, embeddable in a scheduled view system. All rays
/// retain the original Step selector and authoritative road query scratch.
#[derive(SystemParam)]
pub struct DriftParams<'w, 's> {
    // The camera follows the primary vehicle even when peers share the scene.
    kart_owner: Option<Res<'w, Owner<KartColumns>>>,
    step_owner: Option<Res<'w, Owner<StepColumns>>>,
    karts: Query<'w, 's, &'static KartColumns>,
    steps: Query<'w, 's, &'static StepColumns>,
    roads: Query<'w, 's, &'static mut RoadColumns>,
    geometry: Query<'w, 's, &'static Geometry>,
    index: Option<Res<'w, GeometryIndex>>,
}
pub(super) struct Context {
    world: WorldId,
    state: SystemState<DriftParams<'static, 'static>>,
}
impl Context {
    pub fn new(world: &mut World) -> Self {
        Self {
            world: world.id(),
            state: SystemState::new(world),
        }
    }
    fn validate(&self, world: &World) -> crate::app_runtime::Result<()> {
        if world.id() != self.world {
            Err("Foreign native drift World")
        } else {
            Ok(())
        }
    }
    pub fn timeline(&mut self, world: &mut World) -> crate::app_runtime::Result<Timeline> {
        self.validate(world)?;
        self.state.get_mut(world).timeline()
    }
    pub fn advance(
        &mut self,
        world: &mut World,
        drift: &mut Drift,
        tick: u32,
        pose: u32,
        visible: bool,
    ) -> crate::app_runtime::Result<()> {
        self.validate(world)?;
        self.state
            .get_mut(world)
            .advance(drift, tick, pose, visible)
    }
}
impl DriftParams<'_, '_> {
    pub fn timeline(&self) -> crate::app_runtime::Result<Timeline> {
        let columns = self
            .karts
            .get(
                self.kart_owner
                    .as_ref()
                    .ok_or("Missing drift kart owner")?
                    .entity(),
            )
            .map_err(|_| "Native drift kart owner rejected")?;
        let kart = columns
            .state
            .as_deref()
            .ok_or("Native drift kart phase active")?;
        let state = crate::app_runtime::number_word(kart.values[RuntimeField::PhysicsState.word()]);
        Ok(Timeline {
            state,
            mode: crate::app_runtime::number_word(
                kart.values[RuntimeField::DualBoosterMode.word()],
            ),
            exceed: kart.flag(Flag::InstantAccelerationActive),
            team: state == 4 || (state == 10 && kart.flag(Flag::DualBoosterTeam)),
        })
    }
    /// Same four ordered Step rays and staged f32 shadow geometry as the ABI.
    pub fn shadow(
        &mut self,
        rect: [f64; 4],
        matrix: [f64; 16],
        contact_only: bool,
    ) -> crate::app_runtime::Result<Option<[f32; 12]>> {
        let columns = self
            .steps
            .get(
                self.step_owner
                    .as_ref()
                    .ok_or("Missing drift step owner")?
                    .entity(),
            )
            .map_err(|_| "Native drift step owner rejected")?;
        let step = columns
            .state
            .as_deref()
            .ok_or("Native drift step phase active")?;
        let mut road = self
            .roads
            .single_mut()
            .map_err(|_| "Native drift road owner rejected")?;
        let Self {
            geometry, index, ..
        } = self;
        super::outer_frame::shadow_with(rect, matrix, contact_only, |origin, direction, walls| {
            step.ray_with(
                origin,
                direction,
                walls,
                |origin, direction, walls| road.ray(origin, direction, walls),
                |handle, origin, direction, walls, latest_tie| {
                    let entity = index
                        .as_deref()
                        .and_then(|index| index.entity(handle))
                        .ok_or(-21)?;
                    let actor = geometry.get(entity).map_err(|_| -21)?;
                    Ok(actor.ray(origin, direction, walls, latest_tie))
                },
            )
        })
    }
    pub fn advance(
        &mut self,
        drift: &mut Drift,
        tick: u32,
        pose: u32,
        visible: bool,
    ) -> crate::app_runtime::Result<()> {
        self.advance_view(drift, tick, pose, visible, None)
    }

    pub fn advance_view(
        &mut self,
        drift: &mut Drift,
        tick: u32,
        pose: u32,
        visible: bool,
        projected: Option<(DriftPose, DriftSurface)>,
    ) -> crate::app_runtime::Result<()> {
        let step = self
            .steps
            .get(
                self.step_owner
                    .as_ref()
                    .ok_or("Missing drift step owner")?
                    .entity(),
            )
            .map_err(|_| "Native drift step owner rejected")?;
        let step = step
            .state
            .as_deref()
            .ok_or("Native drift step phase active")?;
        let mut road = self
            .roads
            .single_mut()
            .map_err(|_| "Native drift road owner rejected")?;
        let Self {
            geometry, index, ..
        } = self;
        let ray = |origin, direction, walls| {
            step.ray_with(
                origin,
                direction,
                walls,
                |origin, direction, walls| road.ray(origin, direction, walls),
                |handle, origin, direction, walls, latest_tie| {
                    let entity = index
                        .as_deref()
                        .and_then(|index| index.entity(handle))
                        .ok_or(-21)?;
                    let actor = geometry.get(entity).map_err(|_| -21)?;
                    Ok(actor.ray(origin, direction, walls, latest_tie))
                },
            )
        };
        if let Some((frame, surface)) = projected {
            return drift.advance_sample(tick, pose, visible, &frame, surface, ray);
        }
        let kart = self
            .karts
            .get(
                self.kart_owner
                    .as_ref()
                    .ok_or("Missing drift kart owner")?
                    .entity(),
            )
            .map_err(|_| "Native drift kart owner rejected")?;
        let kart = kart
            .state
            .as_deref()
            .ok_or("Native drift kart phase active")?;
        drift.advance_physics(tick, pose, visible, kart, step, ray)
    }
}
// Deferred optimization (drift-query-batching): the direct context keeps static,
// moving (<= tie), obstacle (< tie) and per-channel ray/scratch order. A batched
// query can save traversals (not yet measured) but must preserve RNG, road aliases,
// partial failure state, pause/restart/pose changes and geometry bits, followed
// by isolated CPU/GPU/full-frame A/B. The path is single-threaded with no worker callbacks.

#[cfg(test)]
mod parameter_tests {
    use super::*;
    #[test]
    fn typed_shadow_preserves_legacy_projection_and_limits_drift_contact() {
        let mut world = World::new();
        crate::app_runtime::in_world(&mut world, || {
            crate::app_runtime::prepare();
            assert_eq!(crate::configure(2, 2), 0);
            crate::WORLD.with(|owner| {
                let mut road = owner.borrow_mut();
                std::sync::Arc::make_mut(&mut road.as_mut().unwrap().geometry)
                    .triangles
                    .copy_from_slice(&[
                        -10., 0., -10., -10., 0., 10., 10., 0., 10., 0., 1., 0., -10., 0., -10.,
                        10., 0., 10., 10., 0., -10., 0., 1., 0.,
                    ])
            });
            assert_eq!(crate::seal(), 0);
            STEP.with(|owner| {
                let mut step = owner.borrow_mut();
                step.roads = Arc::new(vec![0.; 12]);
                step.triangles = Arc::new(vec![0.; 8]);
                step.io[step_word::OBSTACLE_SNAPSHOT] = -1.;
                step.io[step_word::MOVING_ROAD] = -1.;
            });
        });
        let matrix = [
            1., 0., 0., 0., 0., 0., 1., 0., 0., 1., 0., 0., 0., 1., 0., 1.,
        ];
        let rect = [-1., -1., 1., 1.];
        let old = crate::app_runtime::in_world(&mut world, || {
            crate::app_runtime::kart_shadow(rect, matrix)
        })
        .unwrap()
        .unwrap();
        let scratch = crate::app_runtime::in_world(&mut world, || {
            crate::WORLD.with(|owner| {
                let road = owner.borrow();
                let road = road.as_ref().unwrap();
                (road.input.clone(), road.output.clone())
            })
        });
        let mut state = SystemState::<DriftParams>::new(&mut world);
        let native = state
            .get_mut(&mut world)
            .shadow(rect, matrix, false)
            .unwrap()
            .unwrap();
        assert_eq!(old.map(f32::to_bits), native.map(f32::to_bits));
        let road = world.query::<&RoadColumns>().single(&world).unwrap();
        assert_eq!(road.input().unwrap(), scratch.0);
        assert_eq!(road.output().unwrap(), scratch.1);

        let mut grounded = matrix;
        grounded[13] = 0.4;
        let mut native = state.get_mut(&mut world);
        let contact = native.shadow(rect, grounded, true).unwrap().unwrap();
        assert_eq!(native.shadow(rect, grounded, false).unwrap(), Some(contact));
        assert_eq!(native.shadow(rect, matrix, true).unwrap(), None);
        assert_eq!(native.shadow(rect, grounded, true).unwrap(), Some(contact));
    }
    #[test]
    fn scheduled_drift_uses_resident_columns_without_legacy_scope_or_context() {
        let mut world = World::new();
        crate::app_runtime::in_world(&mut world, || {
            crate::app_runtime::prepare();
            assert_eq!(crate::configure(1, 1), 0);
            KART.with(|owner| {
                let mut k = owner.borrow_mut();
                k.values.fill(0.);
                k.values[kart_word::RIGHT] = 1.;
                k.values[kart_word::FORWARD_Z] = 1.;
                k.values[kart_word::UP_Y] = 1.;
                k.values[5] = 100.;
                k.values[RuntimeField::MotionMode.word()] = 2.;
                k.values[RuntimeField::PhysicsState.word()] = 10.;
                k.values[RuntimeField::DualBoosterMode.word()] = 3.;
                k.flags[Flag::InstantAccelerationActive as usize] = 1;
                k.flags[Flag::DualBoosterTeam as usize] = 1;
            });
            STEP.with(|owner| {
                let mut step = owner.borrow_mut();
                step.roads = Arc::new(vec![0.; 12]);
                step.triangles = Arc::new(vec![0.; 4]);
                step.io[step_word::PRIMARY_WHEEL_TRIANGLE] = -1.;
            });
        });
        let mut legacy = Drift::new(0x12345678, vec![], 0.2, [1., 1.]);
        let mut native = Drift::new(0x12345678, vec![], 0.2, [1., 1.]);
        let addresses = |world: &mut World| {
            let kart = world.query::<&KartColumns>().single(world).unwrap();
            let kart = kart.state.as_deref().unwrap() as *const Kart as usize;
            let step = world.query::<&StepColumns>().single(world).unwrap();
            (kart, step.state.as_deref().unwrap() as *const Step as usize)
        };
        let before = addresses(&mut world);
        let mut state = SystemState::<DriftParams>::new(&mut world);
        for (time, pose, visible) in [
            (0, 0, true),
            (17, 0, true),
            (17, 0, false),
            (1, 1, true),
            (200, 1, true),
        ] {
            crate::app_runtime::in_world(&mut world, || legacy.advance(time, pose, visible))
                .unwrap();
            assert!(!crate::ecs_storage::app_scope_active());
            let mut params = state.get_mut(&mut world);
            assert_eq!(
                params.timeline().unwrap(),
                Timeline {
                    state: 10,
                    mode: 3,
                    exceed: true,
                    team: true
                }
            );
            params.advance(&mut native, time, pose, visible).unwrap();
            assert!(native.context.is_none());
            assert_eq!(native.random, legacy.random);
            assert_eq!(native.mode, legacy.mode);
            for (a, b) in [
                (&native.skid, &legacy.skid),
                (&native.trail, &legacy.trail),
                (&native.second, &legacy.second),
            ] {
                assert_eq!(
                    a.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                    b.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
                );
            }
        }
        assert!(!native.trail.is_empty());
        assert_eq!(before, addresses(&mut world));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn booster_timeline_uses_the_current_activation_before_the_second_stage() {
        let mut world = World::new();
        for (state, flag, team) in [(4, 0, true), (3, 1, false), (10, 1, true), (10, 0, false)] {
            let mut kart = crate::kart::fresh_kart();
            kart.values[RuntimeField::PhysicsState.word()] = state as f64;
            kart.values[RuntimeField::DualBoosterMode.word()] = 1.;
            kart.flags[Flag::DualBoosterTeam as usize] = flag;
            let owner = Owner::<KartColumns>::spawn(&mut world, kart);
            let entity = owner.entity();
            world.insert_resource(owner);
            let _peer = Owner::<KartColumns>::spawn(&mut world, crate::kart::fresh_kart());
            let view = Context::new(&mut world).timeline(&mut world).unwrap();
            assert_eq!((view.state, view.mode, view.team), (state, 1, team));
            world.despawn(entity);
        }
    }
}
