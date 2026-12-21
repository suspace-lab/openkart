//! Host-requested ECS phases. These schedules never attach simulation to the
//! renderer's App.update/FixedUpdate, recovery warmup or an observation read.
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;

mod driving;
#[cfg(feature = "desktop")]
mod view;
pub use driving::{advance, advance_binary, control, control_binary};
#[cfg(feature = "desktop")]
pub use view::prepare_view;

#[derive(Resource, Default)]
struct Counters {
    simulation_requests: u64,
    view_requests: u64,
    completed_simulation: u64,
    completed_views: u64,
    failures: u64,
    phases: [u64; 6],
}

fn error(s: &str) -> RuntimeError {
    RuntimeError::message(s)
}

// A view can be requested before the first driving step. Both schedules
// access the same resident race state, regardless of installation order.
fn initialize_shared(world: &mut World) {
    crate::race_frame::initialize_observation(world);
    crate::race_lifecycle::closed::native_phase::initialize(world);
    world.init_resource::<Counters>();
}

pub fn stats(world: &World) -> String {
    let c = world.get_resource::<Counters>();
    serde_json::json!({"schema":1,"simulationRequests":c.map_or(0,|c|c.simulation_requests),"viewRequests":c.map_or(0,|c|c.view_requests),"completedSimulation":c.map_or(0,|c|c.completed_simulation),"completedViews":c.map_or(0,|c|c.completed_views),"failures":c.map_or(0,|c|c.failures),"phases":c.map_or([0;6],|c|c.phases),"phaseLabels":["input","simulation","observation","view-input","actors","publication"],"simulationAttachedToAppUpdate":false,"executor":"ordered-single-thread"}).to_string()
}
// Optimization note (ecs-phase-executor): native phases declare their typed ECS
// dependencies while retaining original ordered callbacks, partial failures and
// publication barriers. Parallel workers and numerical/layout optimizations
// remain NOT_MEASURED; change these only with independent behavior/performance A/B.

#[cfg(test)]
mod tests {
    use super::*;
    use driving::{install_simulation, SimulationFrame};
    #[cfg(feature = "desktop")]
    use driving::{SimulationOutcome, SimulationWork};
    #[cfg(feature = "desktop")]
    use view::{install_view, ViewEvents, ViewInputs, ViewOutcome, ViewPreparation, ViewWork};
    fn prepared_world() -> World {
        let mut world = World::new();
        world.init_resource::<crate::simulation::Owner>();
        world.init_resource::<crate::race_lifecycle::Sessions>();
        openkart_simulation::app_runtime::prepare_world(&mut world);
        world
    }

    #[cfg(feature = "desktop")]
    fn run_idle_view(world: &mut World) {
        world.run_schedule(ViewInputs);
        world.run_schedule(ViewEvents);
        world.run_schedule(ViewPreparation);
    }

    #[test]
    fn simulation_alone_consumes_each_request_once_without_view_resources() {
        let mut world = prepared_world();
        install_simulation(&mut world);
        world.run_schedule(SimulationFrame);
        assert_eq!(world.resource::<Counters>().phases, [0; 6]);
        // A missing race fails during simulation, after consuming the input.
        let result = advance_binary(&mut world, 1, 1, &[0., 0., 0.], false);
        assert!(result.is_err());
        #[cfg(feature = "desktop")]
        {
            assert!(!world.contains_resource::<ViewWork>());
            assert!(!world.contains_resource::<crate::world_scene::EventWork>());
            assert!(!world.contains_resource::<crate::gpu_publication::Queue>());
            assert!(!world.contains_resource::<crate::actor_model::PoseCollector>());
        }
        let counters = world.resource::<Counters>();
        assert_eq!(counters.simulation_requests, 1);
        assert_eq!(counters.failures, 1);
        assert_eq!(counters.phases, [1, 1, 0, 0, 0, 0]);
        let before = stats(&world);
        install_simulation(&mut world);
        world.run_schedule(SimulationFrame);
        assert_eq!(stats(&world), before);
        openkart_simulation::app_runtime::reset_world(&mut world);
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn either_schedule_can_run_first_and_reinstallation_preserves_state() {
        for view_first in [true, false] {
            let mut world = prepared_world();
            world.init_resource::<crate::views::Handles>();
            if view_first {
                // Exercise the real entry point without needing a window or GPU.
                let err = prepare_view(&mut world, 1, 0., &[]).unwrap_err();
                assert_eq!(err.to_string(), "Stale map");
                assert!(!world.contains_resource::<SimulationWork>());
            } else {
                install_simulation(&mut world);
                world.run_schedule(SimulationFrame);
                assert!(!world.contains_resource::<ViewWork>());
                assert!(!world.contains_resource::<crate::gpu_publication::Queue>());
                assert!(!world.contains_resource::<crate::actor_model::PoseCollector>());
            }
            world.resource_mut::<Counters>().completed_simulation = 7;
            let before = stats(&world);
            for _ in 0..2 {
                install_simulation(&mut world);
                install_view(&mut world);
                world.run_schedule(SimulationFrame);
                run_idle_view(&mut world);
                assert_eq!(stats(&world), before);
                assert!(world.non_send_resource::<SimulationOutcome>().0.is_none());
                assert!(world.non_send_resource::<ViewOutcome>().0.is_none());
            }
            openkart_simulation::app_runtime::reset_world(&mut world);
        }
    }
}
