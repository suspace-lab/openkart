//! Lazy CPU ownership before graphics initialization. The renderer takes this
//! exact App (including entity IDs and Resources); no state is copied/mirrored.
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
use std::cell::RefCell;

use std::{
    cell::{Ref, RefMut},
    ops::{Deref, DerefMut},
    rc::{Rc, Weak},
};
/// One MainWorld, shared only by external capabilities and its renderer. Internal
/// entity leases never retain this route, so component graphs cannot form cycles.
#[derive(Clone)]
pub(crate) struct AppRoute(Rc<RefCell<App>>);
enum ColdState {
    Empty,
    Resident(AppRoute),
    Taken(Weak<RefCell<App>>),
}
thread_local! { static COLD:RefCell<ColdState>=const { RefCell::new(ColdState::Empty) }; }
fn error(message: &str) -> RuntimeError {
    RuntimeError::message(message)
}
pub(crate) struct WorldGuard<'a>(RefMut<'a, World>);
impl Deref for WorldGuard<'_> {
    type Target = World;
    fn deref(&self) -> &World {
        &self.0
    }
}
impl DerefMut for WorldGuard<'_> {
    fn deref_mut(&mut self) -> &mut World {
        &mut self.0
    }
}
impl Drop for WorldGuard<'_> {
    fn drop(&mut self) {
        drain(&mut self.0);
    }
}
fn drain(world: &mut World) {
    crate::asset_core_scene::bank::drain_retired(world);
    crate::actor_animation_owner::drain_retired(world);
}
impl AppRoute {
    pub(crate) fn app_mut(&self) -> Result<RefMut<'_, App>, RuntimeError> {
        self.0
            .try_borrow_mut()
            .map_err(|_| error("Reentrant native App access"))
    }
    pub(crate) fn app(&self) -> Result<Ref<'_, App>, RuntimeError> {
        self.0
            .try_borrow()
            .map_err(|_| error("Reentrant native App access"))
    }
    pub(crate) fn world(&self) -> Result<WorldGuard<'_>, RuntimeError> {
        let mut app = self.app_mut()?;
        drain(app.world_mut());
        Ok(WorldGuard(RefMut::map(app, App::world_mut)))
    }
    #[cfg(test)]
    pub(crate) fn strong_count(&self) -> usize {
        Rc::strong_count(&self.0)
    }
}
pub(crate) fn route() -> Result<AppRoute, RuntimeError> {
    COLD.with(|slot| {
        let mut state = slot
            .try_borrow_mut()
            .map_err(|_| error("Reentrant cold native runtime"))?;
        match &*state {
            ColdState::Resident(route) => return Ok(route.clone()),
            ColdState::Taken(route) => {
                return route
                    .upgrade()
                    .map(AppRoute)
                    .ok_or_else(|| error("Native App disposed"))
            }
            ColdState::Empty => {}
        }
        let route = AppRoute(Rc::new(RefCell::new(App::new())));
        *state = ColdState::Resident(route.clone());
        Ok(route)
    })
}
pub(crate) fn with_world<T>(
    run: impl FnOnce(&mut World) -> Result<T, RuntimeError>,
) -> Result<T, RuntimeError> {
    let route = route()?;
    let mut world = route.world()?;
    if world.contains_resource::<crate::actor_animation_owner::GraphicsRetired>() {
        return Err(error("Graphics World retired"));
    };
    run(&mut world)
}
// Counter reads use a plain borrow so taking a diagnostic snapshot never
// drains a retired owner or processes pending HUD work.
fn inspect_world<T>(read: impl FnOnce(&World) -> T) -> Result<T, RuntimeError> {
    let route = route()?;
    let app = route.app()?;
    let world = app.world();
    if world.contains_resource::<crate::actor_animation_owner::GraphicsRetired>() {
        return Err(error("Graphics World retired"));
    }
    Ok(read(world))
}
/// Graphics adopts the same route. TLS retains only Weak after adoption; live
/// external CPU capabilities survive renderer disposal without retaining GPU.
pub(crate) fn take_app() -> Result<AppRoute, RuntimeError> {
    let route = route()?;
    COLD.with(|slot| {
        let mut state = slot
            .try_borrow_mut()
            .map_err(|_| error("Cold native runtime is borrowed"))?;
        if matches!(*state, ColdState::Taken(_)) {
            return Err(error("Native App already transferred"));
        }
        *state = ColdState::Taken(Rc::downgrade(&route.0));
        Ok(route)
    })
}
pub fn replay_ksv(op: u32, words: &[f64], text: &str) -> Result<String, RuntimeError> {
    encode_replay_reply(crate::replay_runtime::ksv_command(op, words, text))
}

pub fn replay_rank(op: u32, config: &str, text: &str) -> Result<String, RuntimeError> {
    encode_replay_reply(crate::replay_runtime::rank_utility(op, config, text))
}

pub fn replay_newer_sequence(sequence: f64, previous: f64) -> bool {
    crate::replay_runtime::newer(sequence, previous)
}

fn encode_replay_reply(reply: Result<serde_json::Value, String>) -> Result<String, RuntimeError> {
    let value = reply.map_err(|error| RuntimeError::message(&error))?;
    serde_json::to_string(&value).map_err(|_| error("Replay/network output error"))
}

pub fn motion_identities(bytes: &[u8]) -> Result<String, RuntimeError> {
    encode_replay_reply(crate::replay_runtime::motion_identities(bytes))
}

pub fn motion_decode(bytes: &[u8], header_only: bool) -> Result<String, RuntimeError> {
    encode_replay_reply(Ok(crate::replay_runtime::motion_decode(bytes, header_only)))
}

pub fn fleet_receive_bytes(id: u32, time: f64, bytes: &[u8]) -> Result<String, RuntimeError> {
    with_world(|world| {
        encode_replay_reply(Ok(crate::replay_runtime::fleet_receive_bytes(
            world, id, time, bytes,
        )?))
    })
}

pub fn replay_runtime_create(kind: u32, values: &[f64], text: &str) -> Result<u32, RuntimeError> {
    with_world(|world| crate::replay_runtime::create(world, kind, values, text))
}
pub fn replay_runtime_command(
    id: u32,
    op: u32,
    values: &[f64],
    text: &str,
) -> Result<String, RuntimeError> {
    with_world(|world| crate::replay_runtime::command(world, id, op, values, text))
}
pub fn replay_runtime_remove(id: u32) -> Result<bool, RuntimeError> {
    with_world(|world| Ok(crate::replay_runtime::remove(world, id)))
}
pub fn race_mode_create(kind: &str, source: &str, routes: &[f64]) -> Result<u32, RuntimeError> {
    with_world(|world| crate::race_modes::create_packed(world, kind, source, routes))
}
pub fn race_mode_command(id: u32, source: &str) -> Result<String, RuntimeError> {
    with_world(|world| crate::race_modes::command(world, id, source))
}
pub fn race_mode_drop(id: u32) -> Result<(), RuntimeError> {
    with_world(|world| {
        crate::race_modes::drop_owner(world, id);
        Ok(())
    })
}
pub fn ui_rules(op: u32, values: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    with_world(|world| {
        crate::session_api::ui_and_hud::flush_pending_hud(world)?;
        crate::presentation_rules::ui(world, op, values)
    })
}
pub fn ui_compute_bytes(
    op: u32,
    id: u32,
    values: &[f64],
    bytes: &[u8],
) -> Result<Vec<u8>, RuntimeError> {
    with_world(|world| {
        crate::session_api::ui_and_hud::flush_pending_hud(world)?;
        crate::ui_completion::bytes(world, op, id, values, bytes)
    })
}

/// The CPU clients use the same UI owners and packet rules as BevyRenderer.
/// Commands run in the original App, including if graphics adopts it later.
pub fn cold_ui_tree(
    operation: &str,
    tree: u32,
    node: u32,
    source: &str,
    values: &[f64],
    fields: &[u32],
    text: &[u16],
) -> Result<Vec<f64>, RuntimeError> {
    use crate::ui_tree as ui;
    with_world(|world| match operation {
        "create" => ui::create(world, source).map(|id| vec![f64::from(id)]),
        "patch" => ui::patch(world, tree, source).map(|revision| vec![f64::from(revision)]),
        "patchFields" => ui::patch_fields(world, tree, source, fields, text)
            .map(|revision| vec![f64::from(revision)]),
        "geometry" => ui::geometry(world, tree),
        "surfaceClients" => ui::surface_clients(world, tree),
        "rectangle" => ui::rectangle(world, tree, node, values, source),
        "arrangement" => ui::arrangement(world, tree, node),
        "slider" => ui::slider(world, tree, node),
        "sliderValue" => match values {
            [x, y] => ui::slider_value(world, tree, node, *x, *y).map(|value| vec![value]),
            _ => Err(error("Invalid UI slider coordinates")),
        },
        "hit" => match values {
            [x, y] => ui::hit(world, tree, *x, *y, node).map(|id| vec![f64::from(id)]),
            _ => Err(error("Invalid UI hit coordinates")),
        },
        "menu" => match values {
            [op, x, y] if (0. ..=3.).contains(op) && op.fract() == 0. => {
                ui::menu(world, tree, *op as u32, node, *x, *y)
                    .map(|result| result.into_iter().map(f64::from).collect())
            }
            _ => Err(error("Invalid UI menu command")),
        },
        "remove" => ui::remove(world, tree).map(|()| Vec::new()),
        _ => Err(error("Unknown CPU UI tree operation")),
    })
}

pub fn cold_ui_tree_choice(
    tree: u32,
    node: u32,
    operation: u32,
    argument: f64,
    time: f64,
) -> Result<String, RuntimeError> {
    with_world(|world| crate::ui_choices::command(world, tree, node, operation, argument, time))
}

pub fn cold_ui_tree_frame(
    tree: u32,
    time: f64,
    viewport: &[f64],
    input: &[u32],
    events: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    with_world(|world| crate::ui_tree_paint::advance(world, tree, time, viewport, input, events))
}

pub fn cold_ui_tree_requests(tree: u32) -> Result<String, RuntimeError> {
    with_world(|world| crate::ui_tree_paint::requests(world, tree))
}
pub fn recording_command(id: u32, op: u32, values: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    with_world(|world| crate::recording::command(world, id, op, values))
}
// Optimization note (cold-app-transfer): retain ownership by moving the original App,
// rather than allocating a parallel CPU World or serializing live owners. A
// split immutable asset arena is NOT_MEASURED; require pre/post-graphics handle,
// pause/seek/cache/release/reentry, failed GPU startup retry and memory/CPU A/B.
pub fn audio_spatial_create(source: &str) -> Result<u32, RuntimeError> {
    with_world(|world| crate::spatial_audio::create(world, source))
}
pub fn audio_spatial_update(id: u32, values: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    with_world(|world| crate::spatial_audio::update(world, id, values))
}
pub fn audio_spatial_ack(id: u32, index: u32, success: bool) -> Result<(), RuntimeError> {
    with_world(|world| crate::spatial_audio::acknowledge(world, id, index, success))
}
pub fn audio_spatial_control(id: u32, op: u32) -> Result<(), RuntimeError> {
    with_world(|world| crate::spatial_audio::control(world, id, op))
}
pub fn audio_spatial_count() -> Result<u32, RuntimeError> {
    inspect_world(|world| crate::spatial_audio::count(world) as u32)
}
pub fn process_fx_create(kind: &str, values: &[f64], text: &str) -> Result<u32, RuntimeError> {
    with_world(|world| crate::process_fx::create(world, kind, values, text))
}
pub fn process_fx_command(
    id: u32,
    op: u32,
    values: &[f64],
    text: &str,
) -> Result<Vec<f64>, RuntimeError> {
    with_world(|world| crate::process_fx::command(world, id, op, values, text))
}
pub fn process_fx_read_text(id: u32, op: u32) -> Result<String, RuntimeError> {
    inspect_world(|world| crate::process_fx::read_text(world, id, op))?
}
pub fn process_fx_drop(id: u32) -> Result<bool, RuntimeError> {
    with_world(|world| Ok(crate::process_fx::drop_owner(world, id)))
}
pub fn process_fx_count() -> Result<u32, RuntimeError> {
    inspect_world(|world| crate::process_fx::count(world) as u32)
}

#[cfg(test)]
mod route_tests {
    use super::*;
    #[derive(Component)]
    struct Marker(u32);
    #[test]
    fn cold_transfer_keeps_one_world_and_weak_tls_does_not_retain_it() {
        let cold = route().unwrap();
        let (id, entity) = {
            let mut world = cold.world().unwrap();
            (world.id(), world.spawn(Marker(1)).id())
        };
        let graphics = take_app().unwrap();
        assert_eq!(cold.strong_count(), 2);
        {
            let mut world = graphics.world().unwrap();
            assert_eq!(world.id(), id);
            world.get_mut::<Marker>(entity).unwrap().0 = 7;
        }
        assert_eq!(cold.world().unwrap().get::<Marker>(entity).unwrap().0, 7);
        {
            let _guard = cold.app_mut().unwrap();
            assert!(cold.0.try_borrow_mut().is_err());
        }
        let weak = Rc::downgrade(&cold.0);
        drop(graphics);
        assert_eq!(cold.strong_count(), 1);
        drop(cold);
        assert!(weak.upgrade().is_none());
    }
}

// Last external capability release can happen before graphics and without a
// following frame. Drain on the same thread only when no App/phase is borrowed.
// Worker or nested drops merely enqueue; the owning World guard drains later.
pub(crate) fn try_drain_animations(id: bevy::ecs::world::WorldId) {
    let _ = COLD.try_with(|slot| {
        let route = {
            let Ok(state) = slot.try_borrow() else { return };
            match &*state {
                ColdState::Empty => None,
                ColdState::Resident(route) => Some(route.clone()),
                ColdState::Taken(route) => route.upgrade().map(AppRoute),
            }
        };
        if let Some(route) = route {
            if let Ok(mut app) = route.0.try_borrow_mut() {
                if app.world().id() == id {
                    crate::actor_animation_owner::drain_retired(app.world_mut());
                }
            }
        }
    });
}
