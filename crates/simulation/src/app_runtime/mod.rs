//! Reusable kernel boundary for a Bevy App. No raw memory escapes this API.
pub use crate::kart::{force_zone_vector, magnet_force};
use bevy_ecs::{system::SystemState, world::World};
pub type Result<T> = std::result::Result<T, &'static str>;
mod course;
mod native_kernel;
pub use crate::kart::substep::outer_frame::FrameOutput;
pub use course::{SharedCourse, SharedRoad};
pub use native_kernel::{fork_vehicle, release_vehicle, Kernel, KernelParams, VehicleBinding};
pub(crate) use native_kernel::{vehicle_seed, VehicleSeed};
mod practice;
pub use practice::{
    capture_practice, restore_practice, validate_practice, GridPhysics, PracticeCheckpoint,
};

#[cfg(any(test, feature = "test-fixtures"))]
pub fn in_world<R>(world: &mut World, action: impl FnOnce() -> R) -> R {
    flush_entity_retirements(world);
    let result = super::ecs_storage::with_fixture_world(world, action);
    flush_entity_retirements(world);
    result
}
/// Typed consumers may access the actual ECS World only inside the checked,
/// synchronous core scope. No pointer escapes and no second World is created.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn with_ecs_world<R>(action: impl FnOnce(&mut World) -> R) -> R {
    super::ecs_storage::with_world(action)
}
/// Spawned actors hold a queue for their own World, allowing Drop to release
/// their handles even while an ECS query holds another component borrow.
#[derive(bevy_ecs::prelude::Resource, Clone, Default)]
pub struct EntityRetirements(std::sync::Arc<std::sync::Mutex<Vec<bevy_ecs::entity::Entity>>>);

impl EntityRetirements {
    pub fn in_world(world: &mut World) -> Self {
        world.get_resource_or_insert_with(Self::default).clone()
    }

    pub fn retire(&self, entities: impl IntoIterator<Item = bevy_ecs::entity::Entity>) {
        self.0.lock().unwrap().extend(entities);
    }
}

/// Drain only the owning World's queue. Release the lock before despawning so
/// destructors can enqueue additional entities.
pub fn flush_entity_retirements(world: &mut World) {
    let Some(queue) = world.get_resource::<EntityRetirements>().cloned() else {
        return;
    };
    loop {
        let entities = std::mem::take(&mut *queue.0.lock().unwrap());
        if entities.is_empty() {
            return;
        }
        for entity in entities {
            world.despawn(entity);
        }
    }
}
/// Shared scaled vector norm; see the `dynamic::hypot` contract.
pub use crate::hypot3;

use crate::kart::{
    self,
    storage::{Columns, Owner},
    substep::{self, StepColumns},
    KartColumns,
};
use crate::{
    road_columns::RoadColumns,
    track::storage::{self as route_storage, Capacities, TrackColumns},
};

#[cfg(any(test, feature = "test-fixtures"))]
pub fn prepare() {
    super::ecs_storage::with_world(prepare_world);
}

/// Cold initialization selects a primary vehicle without entering the
/// compatibility scope. These root components persist across driving leases.
pub fn prepare_world(world: &mut World) {
    practice::prepare_world(world);
    super::WORLD.prepare(world, || None);
    kart::KART.prepare(world, kart::fresh_kart);
    substep::STEP.prepare(world, substep::fresh_step);
    route_storage::Owner::prepare(world);
    world.init_resource::<Capacities>();
    world.init_resource::<super::scene::SceneIndex>();
    super::dynamic::prepare_in_world(world);
}

#[cfg(any(test, feature = "test-fixtures"))]
pub fn matches_world(id: bevy_ecs::world::WorldId) -> bool {
    super::ecs_storage::with_world(|world| world.id() == id)
}

#[cfg(any(test, feature = "test-fixtures"))]
pub fn reset() {
    super::ecs_storage::with_world(reset_world);
}

pub fn reset_world(world: &mut World) {
    reset_driving_world(world);
    super::scene::reset_in_world(world);
}

/// Release a driving lease while authored previews still borrow this App.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn reset_driving() {
    super::ecs_storage::with_world(reset_driving_world);
}

pub fn reset_driving_world(world: &mut World) {
    prepare_world(world);
    practice::invalidate_world_configuration(world);
    let mut forks = world.query_filtered::<bevy_ecs::entity::Entity, bevy_ecs::query::With<native_kernel::ForkedVehicle>>();
    let forks: Vec<_> = forks.iter(world).collect();
    for entity in forks {
        world.despawn(entity);
    }
    super::dynamic::reset_in_world(world);
    let track = route_storage::Owner::entity(world).unwrap();
    let mut columns = world
        .get_mut::<TrackColumns>(track)
        .expect("Stale Track root");
    columns
        .state
        .as_deref_mut()
        .expect("Track phase active")
        .dispose();
    columns.mark_written();
    world.resource_mut::<Capacities>().0.fill(0);
    reset_root::<StepColumns>(world, substep::fresh_step());
    reset_root::<KartColumns>(world, kart::fresh_kart());
    reset_root::<RoadColumns>(world, None);
}

fn reset_root<C: Columns>(world: &mut World, value: C::State) {
    let entity = world.resource::<Owner<C>>().entity();
    let mut columns = world.get_mut::<C>(entity).expect("Stale physics root");
    *columns
        .state_mut()
        .as_deref_mut()
        .expect("Physics phase active") = value;
    columns.written();
}

pub const MAX_LIVE_SCENES: usize = super::scene::MAX_LIVE_SCENES;

pub trait Word: Copy {
    fn decode(value: f64) -> Result<Self>;
    fn encode(self) -> f64;
}
impl Word for f64 {
    fn decode(value: f64) -> Result<Self> {
        Ok(value)
    }
    fn encode(self) -> f64 {
        self
    }
}
macro_rules! integer_word {
    ($kind:ty) => {
        impl Word for $kind {
            fn decode(v: f64) -> Result<Self> {
                if !v.is_finite()
                    || v.fract() != 0.
                    || v < <$kind>::MIN as f64
                    || v > <$kind>::MAX as f64
                {
                    Err("Invalid integer buffer value")
                } else {
                    Ok(v as Self)
                }
            }
            fn encode(self) -> f64 {
                self as f64
            }
        }
    };
}
integer_word!(u8);
integer_word!(u32);
integer_word!(i32);
pub(crate) trait BufferAccess {
    type Output;

    fn access<T: Word>(&self, buffer: &mut [T]) -> Result<Self::Output>;

    fn read<T: Word>(&self, buffer: &[T]) -> Result<Self::Output>;

    fn shared<T: Word, D: Clone>(
        &self,
        owner: &mut std::sync::Arc<D>,
        read: impl FnOnce(&D) -> &[T],
        write: impl FnOnce(&mut D) -> &mut [T],
    ) -> Result<Self::Output> {
        if self.written_range().is_some() {
            self.access(write(std::sync::Arc::make_mut(owner)))
        } else {
            self.read(read(owner))
        }
    }

    fn written_range(&self) -> Option<(usize, usize)> {
        None
    }
}

pub(crate) struct BufferExchange<'a> {
    pub offset: usize,
    pub count: usize,
    pub input: Option<&'a [f64]>,
}

impl BufferAccess for BufferExchange<'_> {
    type Output = Vec<f64>;

    fn access<T: Word>(&self, buffer: &mut [T]) -> Result<Vec<f64>> {
        exchange(buffer, self.offset, self.count, self.input)
    }

    fn read<T: Word>(&self, buffer: &[T]) -> Result<Vec<f64>> {
        if let Some(input) = self.input {
            if self.offset > buffer.len() {
                return Err("Buffer range rejected");
            }
            if input.len() != self.count {
                return Err("Buffer length mismatch");
            }
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        read_into(buffer, self.offset, self.count, &mut out)?;
        Ok(out)
    }

    fn written_range(&self) -> Option<(usize, usize)> {
        (self.input.is_some() && self.count != 0).then_some((self.offset, self.count))
    }
}

struct BufferLength;

impl BufferAccess for BufferLength {
    type Output = usize;

    fn access<T: Word>(&self, buffer: &mut [T]) -> Result<usize> {
        Ok(buffer.len())
    }
    fn read<T: Word>(&self, buffer: &[T]) -> Result<usize> {
        Ok(buffer.len())
    }
}

/// Reads return owned copies. Validate all values before applying a write.
pub(crate) fn exchange<T: Word>(
    buffer: &mut [T],
    offset: usize,
    count: usize,
    input: Option<&[f64]>,
) -> Result<Vec<f64>> {
    if count > 2_000_000 || offset > buffer.len() || count > buffer.len() - offset {
        return Err("Buffer range rejected");
    }
    let slice = &mut buffer[offset..offset + count];
    if let Some(input) = input {
        if input.len() != count {
            return Err("Buffer length mismatch");
        }
        for &value in input {
            T::decode(value)?;
        }
        for (target, &value) in slice.iter_mut().zip(input) {
            *target = T::decode(value)?;
        }
        Ok(Vec::new())
    } else {
        Ok(slice.iter().map(|value| value.encode()).collect())
    }
}
/// Read a validated snapshot into caller-owned storage; no borrowed core memory escapes.
pub(crate) fn read_into<T: Word>(
    buffer: &[T],
    offset: usize,
    count: usize,
    out: &mut Vec<f64>,
) -> Result<()> {
    if count > 2_000_000 || offset > buffer.len() || count > buffer.len() - offset {
        return Err("Buffer range rejected");
    }
    out.clear();
    out.extend(
        buffer[offset..offset + count]
            .iter()
            .map(|value| value.encode()),
    );
    Ok(())
}
/// Retained scene snapshot transport for resident render preparation. Error and
/// scene-selection order match buffer(4, .., None); the allocation belongs to
/// the caller rather than a newly allocated return vector.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn scene_buffer_into(
    kind: u32,
    id: u32,
    offset: usize,
    count: usize,
    out: &mut Vec<f64>,
) -> Result<()> {
    super::scene::app_read_into(kind, id, offset, count, out)
}
pub use super::scene::native::{
    SceneFrameInput, SceneHierarchyStep, SceneInstance, ScenePose, SceneViewVisibility,
};
pub use super::scene::{SceneColumns, SceneIndex};
/// Authored scenes owned by an explicitly borrowed App World.
pub mod scenes {
    pub use crate::scene::app_world::{
        client_matrix, clone_template, create, dispose, matrix, seal, with_instance,
    };
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn with_scene_instance<R>(
    scene: u32,
    run: impl FnOnce(&mut SceneInstance<'_>) -> Result<R>,
) -> Result<R> {
    super::scene::app_with_scene_instance(scene, run)
}
/// Typed resident instance/view publication. Legacy ABI readers and commands
/// continue to use the same Scene storage and arithmetic implementation.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn scene_prepare_frame(
    scene: u32,
    nodes: usize,
    enabled: Option<&[f64]>,
    input: &SceneFrameInput,
) -> Result<()> {
    super::scene::app_prepare_frame(scene, nodes, enabled, input)
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn scene_hierarchy(scene: u32) -> SceneHierarchyStep {
    super::scene::app_hierarchy(scene)
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn scene_continue_hierarchy(scene: u32, trig: [f64; 2]) -> Result<SceneHierarchyStep> {
    super::scene::app_continue_hierarchy(scene, trig)
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn scene_cull_collect(
    scene: u32,
    occlusion: Option<f64>,
    events: Option<&mut Vec<u32>>,
) -> Result<i32> {
    super::scene::app_cull_collect(scene, occlusion, events)
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn scene_publish_view_into(
    scene: u32,
    view: SceneViewVisibility<'_>,
    visible: &mut Vec<bool>,
    matrices: &mut Vec<f64>,
) -> Result<()> {
    super::scene::app_publish_view_into(scene, view, visible, matrices)
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn scene_graphics_refresh(scene: u32, count: usize, parent: Option<[f64; 16]>) -> Result<()> {
    super::scene::app_graphics_refresh(scene, count, parent)
}
/// Domain 0 road, 1 kart, 2 substep, 3 track, 4 scene, 5 dynamic,
/// 6 obstacle coordinator, 7 dynamic capacities, 8 track event capacities.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn buffer(
    domain: u32,
    kind: u32,
    id: u32,
    offset: usize,
    count: usize,
    input: Option<&[f64]>,
) -> Result<Vec<f64>> {
    let result = access_buffer(
        domain,
        kind,
        id,
        &BufferExchange {
            offset,
            count,
            input,
        },
    );
    if result.is_ok()
        && input.is_some()
        && count != 0
        && matches!(
            (domain, kind),
            (0, 0 | 1) | (2, 1 | 2) | (3, 0..=3) | (7 | 8, _)
        )
    {
        practice::invalidate_configuration();
    }
    result
}

/// Resource uploads and compatibility reads use the owning App World.
pub fn buffer_in_world(
    world: &mut World,
    domain: u32,
    kind: u32,
    id: u32,
    offset: usize,
    count: usize,
    input: Option<&[f64]>,
) -> Result<Vec<f64>> {
    let access = BufferExchange {
        offset,
        count,
        input,
    };
    let result = access_buffer_in_world(world, domain, kind, id, &access);
    if result.is_ok()
        && input.is_some()
        && count != 0
        && matches!(
            (domain, kind),
            (0, 0 | 1) | (2, 1 | 2) | (3, 0..=3) | (7 | 8, _)
        )
    {
        practice::invalidate_world_configuration(world);
    }
    result
}

pub fn buffer_len_in_world(world: &mut World, domain: u32, kind: u32, id: u32) -> Result<usize> {
    access_buffer_in_world(world, domain, kind, id, &BufferLength)
}

fn access_buffer_in_world<A: BufferAccess>(
    world: &mut World,
    domain: u32,
    kind: u32,
    id: u32,
    access: &A,
) -> Result<A::Output> {
    match domain {
        0 => access_primary::<RoadColumns, _>(world, |road| {
            road.as_mut()
                .ok_or("Road not configured")?
                .access_buffer(kind, access)
        }),
        1 => access_primary::<KartColumns, _>(world, |kart| kart.access_buffer(kind, access)),
        2 => access_primary::<StepColumns, _>(world, |step| step.access_buffer(kind, access)),
        3 => {
            let track = route_storage::Owner::entity(world).ok_or("Stale Track root")?;
            let mut columns = world
                .get_mut::<TrackColumns>(track)
                .ok_or("Stale Track root")?;
            let result = super::track::access_buffer_state(
                columns
                    .state
                    .as_deref_mut()
                    .ok_or("Reentrant Track phase")?,
                kind,
                id,
                access,
            );
            columns.mark_written();
            result
        }
        4 => super::scene::app_world::access_buffer(world, kind, id, access),
        5..=7 => super::dynamic::access_buffer_in_world(world, domain, kind, id, access),
        8 => access.access(&mut world.get_resource_or_insert_with(Capacities::default).0),
        _ => Err("Unknown buffer domain"),
    }
}

fn access_primary<C: Columns, R>(
    world: &mut World,
    access: impl FnOnce(&mut C::State) -> Result<R>,
) -> Result<R> {
    let entity = world
        .get_resource::<Owner<C>>()
        .ok_or("Native physics root missing")?
        .entity();
    let mut columns = world
        .get_mut::<C>(entity)
        .ok_or("Stale native physics root")?;
    let result = access(
        columns
            .state_mut()
            .as_deref_mut()
            .ok_or("Native physics phase active")?,
    );
    columns.written();
    result
}

#[cfg(any(test, feature = "test-fixtures"))]
pub fn buffer_len(domain: u32, kind: u32, id: u32) -> Result<usize> {
    access_buffer(domain, kind, id, &BufferLength)
}

#[cfg(any(test, feature = "test-fixtures"))]
fn access_buffer<A: BufferAccess>(
    domain: u32,
    kind: u32,
    id: u32,
    access: &A,
) -> Result<A::Output> {
    match domain {
        0 => super::app_access_buffer(kind, access),
        1 => super::kart::app_access_buffer(kind, access),
        2 => super::kart::substep::app_access_buffer(kind, access),
        3 | 8 => super::track::app_access_buffer(domain, kind, id, access),
        4 => super::scene::app_access_buffer(kind, id, access),
        5 | 6 | 7 => super::dynamic::app_access_buffer(domain, kind, id, access),
        _ => Err("Unknown buffer domain"),
    }
}

/// Array indices are batch IDs. A null entry reserves a retired ID so the
/// remaining scene, track and physics operations never change position.
pub const OPERATIONS: &str = r#"[{"name":"abi_version","arity":0},{"name":"configure","arity":2},{"name":"dispose","arity":0},{"name":"dynamic_abi_version","arity":0},{"name":"dynamic_active","arity":2},{"name":"dynamic_bind_scene","arity":4},{"name":"dynamic_configure","arity":1},{"name":"dynamic_contact_center","arity":2},{"name":"dynamic_dispose","arity":1},{"name":"dynamic_ecs_stat","arity":1},{"name":"dynamic_ecs_version","arity":0},{"name":"dynamic_obb","arity":1},{"name":"dynamic_ray","arity":3},{"name":"dynamic_ready","arity":2},{"name":"dynamic_seed","arity":1},{"name":"dynamic_update","arity":4},{"name":"dynamic_world_dispose","arity":0},{"name":"ecs_domain_records","arity":1},{"name":"ecs_registry_stat","arity":1},{"name":"ecs_runtime_version","arity":0},{"name":"index_stats","arity":0},{"name":"kart_abi_version","arity":0},{"name":"kart_flags_len","arity":0},null,{"name":"kart_runtime_layout","arity":0},{"name":"kart_runtime_len","arity":0},{"name":"kart_values_len","arity":0},{"name":"obb","arity":0},{"name":"obstacle_world_commit","arity":0},{"name":"obstacle_world_configure","arity":3},{"name":"obstacle_world_pair","arity":0},{"name":"obstacle_world_prepare","arity":2},{"name":"obstacle_world_update","arity":1},{"name":"rays","arity":1},{"name":"scene_abi_version","arity":0},{"name":"scene_command","arity":1},{"name":"scene_command_for","arity":2},{"name":"scene_configure","arity":5},{"name":"scene_configure_compact","arity":5},{"name":"scene_create","arity":6},{"name":"scene_dispose","arity":0},{"name":"scene_seal","arity":0},{"name":"scene_select","arity":1},{"name":"seal","arity":0},{"name":"simulation_abi_version","arity":0},{"name":"simulation_cancel","arity":0},{"name":"simulation_configure","arity":3},{"name":"simulation_dispose","arity":0},{"name":"simulation_frame","arity":2},{"name":"simulation_step","arity":2},{"name":"track_abi_version","arity":0},{"name":"track_configure","arity":6},{"name":"track_dispose","arity":0},{"name":"track_event","arity":2},{"name":"track_event_geometry_count","arity":2},{"name":"track_map","arity":2},{"name":"track_prefix_mode","arity":1},{"name":"track_prepare_prefixes","arity":0},{"name":"track_query","arity":2},{"name":"track_route_begin","arity":2},{"name":"track_route_cancel","arity":1},{"name":"track_route_step","arity":1},{"name":"wheel_rays","arity":0},{"name":"world_abi_version","arity":0},{"name":"dynamic_obstacle_prepare","arity":3},{"name":"dynamic_obstacle_throttle","arity":3},{"name":"dynamic_obstacle_update","arity":2}]"#;

fn validate(op: u32, args: &[f64]) -> Result<()> {
    match op {
        0 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        1 => {
            if args.len() != 2 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
        }
        2 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        3 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        4 => {
            if args.len() != 2 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
        }
        5 => {
            if args.len() != 4 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
            <u32 as Word>::decode(args[2])?;
            <u32 as Word>::decode(args[3])?;
        }
        6 => {
            if args.len() != 1 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
        }
        7 => {
            if args.len() != 2 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
        }
        8 => {
            if args.len() != 1 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
        }
        9 => {
            if args.len() != 1 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
        }
        10 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        11 => {
            if args.len() != 1 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
        }
        12 => {
            if args.len() != 3 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
            <u32 as Word>::decode(args[2])?;
        }
        13 => {
            if args.len() != 2 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
        }
        14 => {
            if args.len() != 1 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
        }
        15 => {
            if args.len() != 4 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
            <u32 as Word>::decode(args[2])?;
            <u32 as Word>::decode(args[3])?;
        }
        16 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        17 => {
            if args.len() != 1 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
        }
        18 => {
            if args.len() != 1 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
        }
        19 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        20 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        21 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        22 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        24 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        25 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        26 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        27 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        28 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        29 => {
            if args.len() != 3 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
            <u32 as Word>::decode(args[2])?;
        }
        30 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        31 => {
            if args.len() != 2 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
        }
        32 => {
            if args.len() != 1 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
        }
        33 => {
            if args.len() != 1 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
        }
        34 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        35 => {
            if args.len() != 1 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
        }
        36 => {
            if args.len() != 2 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
        }
        37 => {
            if args.len() != 5 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
            <u32 as Word>::decode(args[2])?;
            <u32 as Word>::decode(args[3])?;
            <u32 as Word>::decode(args[4])?;
        }
        38 => {
            if args.len() != 5 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
            <u32 as Word>::decode(args[2])?;
            <u32 as Word>::decode(args[3])?;
            <u32 as Word>::decode(args[4])?;
        }
        39 => {
            if args.len() != 6 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
            <u32 as Word>::decode(args[2])?;
            <u32 as Word>::decode(args[3])?;
            <u32 as Word>::decode(args[4])?;
            <u32 as Word>::decode(args[5])?;
        }
        40 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        41 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        42 => {
            if args.len() != 1 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
        }
        43 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        44 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        45 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        46 => {
            if args.len() != 3 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
            <u32 as Word>::decode(args[2])?;
        }
        47 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        48 => {
            if args.len() != 2 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[1])?;
        }
        49 => {
            if args.len() != 2 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[1])?;
        }
        50 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        51 => {
            if args.len() != 6 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
            <u32 as Word>::decode(args[2])?;
            <u32 as Word>::decode(args[3])?;
            <u32 as Word>::decode(args[4])?;
            <u32 as Word>::decode(args[5])?;
        }
        52 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        53 => {
            if args.len() != 2 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
        }
        54 => {
            if args.len() != 2 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
        }
        55 => {
            if args.len() != 2 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
        }
        56 => {
            if args.len() != 1 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
        }
        57 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        58 => {
            if args.len() != 2 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
        }
        59 => {
            if args.len() != 2 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
            <u32 as Word>::decode(args[1])?;
        }
        60 => {
            if args.len() != 1 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
        }
        61 => {
            if args.len() != 1 {
                return Err("Command arity mismatch");
            }
            <u32 as Word>::decode(args[0])?;
        }
        62 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        63 => {
            if args.len() != 0 {
                return Err("Command arity mismatch");
            }
        }
        _ => return Err("Unknown simulation command"),
    }
    Ok(())
}

const ARITIES: [usize; 67] = [
    0, 2, 0, 0, 2, 4, 1, 2, 1, 1, 0, 1, 3, 2, 1, 4, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 2,
    1, 1, 0, 1, 2, 5, 5, 6, 0, 0, 1, 0, 0, 0, 3, 0, 2, 2, 0, 6, 0, 2, 2, 2, 1, 0, 2, 2, 1, 1, 0, 0,
    3, 3, 2,
];

pub fn validate_batch(ops: &[u32], args: &[f64]) -> Result<()> {
    if ops.len() > 256 || args.len() > 2048 {
        return Err("Command batch budget exceeded");
    }
    let mut cursor = 0;
    for &op in ops {
        let count = *ARITIES
            .get(op as usize)
            .ok_or("Unknown simulation command")?;
        let end = cursor + count;
        validate(
            op,
            args.get(cursor..end).ok_or("Missing command arguments")?,
        )?;
        cursor = end;
    }
    if cursor != args.len() {
        return Err("Extra command arguments");
    }
    Ok(())
}

#[cfg(any(test, feature = "test-fixtures"))]
pub fn batch(ops: &[u32], args: &[f64]) -> Result<Vec<f64>> {
    dispatch_batch(ops, args, |op, a| {
        let result = legacy_command(op, a);
        if changes_configuration(op) {
            practice::invalidate_configuration();
        }
        result
    })
}

pub fn batch_in_world(world: &mut World, ops: &[u32], args: &[f64]) -> Result<Vec<f64>> {
    flush_entity_retirements(world);
    let result = dispatch_batch(ops, args, |op, a| command_in_world(world, op, a));
    flush_entity_retirements(world);
    result
}

pub fn repeat_command_in_world(
    world: &mut World,
    op: u32,
    args: &[f64],
    iterations: u32,
) -> Result<f64> {
    validate_batch(&[op], args)?;
    flush_entity_retirements(world);
    let mut sum = 0.;
    for _ in 0..iterations {
        sum += command_in_world(world, op, args);
    }
    flush_entity_retirements(world);
    Ok(sum)
}

fn command_in_world(world: &mut World, op: u32, a: &[f64]) -> f64 {
    let result = match op {
        0 | 3 | 21 | 34 | 44 | 50 => {
            prepare_world(world);
            match op {
                0 => 4.,
                3 | 21 => 3.,
                34 | 44 => 2.,
                50 => 1.,
                _ => unreachable!(),
            }
        }
        1 | 2 | 20 | 27 | 33 | 43 | 62 => road_command(world, op, a) as f64,
        17 => domain_records(world, a[0] as u32) as f64,
        18 => match a[0] as u32 {
            0 => 1.,
            1 => world.entities().len() as f64,
            _ => 0.,
        },
        19 => super::ecs_runtime_version() as f64,
        22 => kart::kart_flags_len() as f64,
        24 => kart::kart_runtime_layout() as f64,
        25 => kart::kart_runtime_len() as f64,
        26 => kart::kart_values_len() as f64,
        35..=42 => super::scene::app_world::command(world, op, a) as f64,
        45..=47 => access_primary::<StepColumns, _>(world, |step| {
            Ok(match op {
                45 => {
                    step.cancel();
                    0
                }
                46 => step.configure(a[0] as u32, a[1] as u32, a[2] as u32),
                47 => {
                    step.dispose();
                    0
                }
                _ => unreachable!(),
            })
        })
        .map_or(-1., f64::from),
        48 | 49 => with_kernel(world, |kernel| {
            kernel.wire_advance(op == 48, a[0], a[1] as u32)
        })
        .map_or(-20., f64::from),
        51..=61 => super::track::command_in_world(world, op, a) as f64,
        63 => super::scene::world_abi_version() as f64,
        10 => super::dynamic::dynamic_ecs_version() as f64,
        4..=9 | 11..=16 | 28..=32 | 64..=66 => super::dynamic::command_in_world(world, op, a),
        _ => unreachable!(),
    };
    if changes_configuration(op) {
        practice::invalidate_world_configuration(world);
    }
    result
}

/// Access just the resident route without constructing a full vehicle, scene
/// and obstacle SystemState for a read of the local driver's lookahead.
pub fn with_route<R>(
    world: &mut World,
    run: impl FnOnce(&mut route::TrackPhase<'_>) -> Result<R>,
) -> Result<R> {
    route_storage::with_phase_in(world, run)
}

pub fn with_kernel<R>(
    world: &mut World,
    run: impl FnOnce(&mut KernelParams<'_, '_>) -> Result<R>,
) -> Result<R> {
    let mut state = SystemState::<KernelParams>::new(world);
    run(&mut state.get_mut(world))
}

fn road_command(world: &mut World, op: u32, args: &[f64]) -> i32 {
    let grid = if op == 43 {
        world.remove_resource::<SharedRoad>()
    } else {
        None
    };
    access_primary::<RoadColumns, _>(world, |road| {
        let status = match op {
            1 => super::World::configure(road, args[0] as u32, args[1] as u32),
            2 => {
                *road = None;
                0
            }
            _ => road.as_mut().map_or(-1, |road| match op {
                20 => road.index_stats(),
                27 => road.obb(),
                33 => road.rays(args[0] as usize),
                43 => match grid {
                    Some(ref grid) => grid.seal(road),
                    None => road.build_index(),
                },
                62 => road.wheel_rays(),
                _ => unreachable!(),
            }),
        };
        Ok(status)
    })
    .unwrap_or(-1)
}

pub fn road_rays(world: &mut World, count: u32) -> i32 {
    road_command(world, 33, &[f64::from(count)])
}

fn primary_count<C: Columns>(world: &World) -> u32 {
    u32::from(
        world
            .get_resource::<Owner<C>>()
            .is_some_and(|owner| world.get::<C>(owner.entity()).is_some()),
    )
}

pub fn domain_records(world: &mut World, kind: u32) -> u32 {
    match kind {
        0 => primary_count::<RoadColumns>(world),
        1 => primary_count::<KartColumns>(world),
        2 => primary_count::<StepColumns>(world),
        3 => route_storage::root_count(world) as u32,
        8 => world
            .query::<&super::scene::SceneColumns>()
            .iter(world)
            .count() as u32,
        _ => 0,
    }
}

pub fn owned_roots_in_world(world: &World) -> [u32; 7] {
    [
        primary_count::<RoadColumns>(world),
        primary_count::<KartColumns>(world),
        primary_count::<StepColumns>(world),
        route_storage::root_count(world) as u32,
        u32::from(world.contains_resource::<super::scene::SceneIndex>()),
        super::dynamic::root_count(world),
        u32::from(world.contains_resource::<Capacities>()),
    ]
}

fn changes_configuration(op: u32) -> bool {
    // Attempts can leave a partially configured owner even when rejected.
    matches!(op, 1 | 2 | 6 | 8 | 16 | 29 | 43 | 46 | 47 | 51 | 52 | 57)
}

fn dispatch_batch(
    ops: &[u32],
    args: &[f64],
    mut dispatch: impl FnMut(u32, &[f64]) -> f64,
) -> Result<Vec<f64>> {
    validate_batch(ops, args)?;
    let mut remaining = args;
    let mut results = Vec::with_capacity(ops.len());
    for &op in ops {
        let (operation_args, tail) = remaining.split_at(ARITIES[op as usize]);
        results.push(dispatch(op, operation_args));
        remaining = tail;
    }
    Ok(results)
}

#[cfg(any(test, feature = "test-fixtures"))]
fn legacy_command(op: u32, a: &[f64]) -> f64 {
    match op {
        0 => super::abi_version() as f64,
        1 => super::configure(a[0] as u32, a[1] as u32) as f64,
        2 => {
            super::dispose();
            0.
        }
        3 => super::dynamic::dynamic_abi_version() as f64,
        4 => super::dynamic::dynamic_active(a[0] as u32, a[1] as u32) as f64,
        5 => super::dynamic::dynamic_bind_scene(a[0] as u32, a[1] as u32, a[2] as u32, a[3] as u32)
            as f64,
        6 => super::dynamic::dynamic_configure(a[0] as u32) as f64,
        7 => super::dynamic::dynamic_contact_center(a[0] as u32, a[1] as u32) as f64,
        8 => super::dynamic::dynamic_dispose(a[0] as u32) as f64,
        9 => super::dynamic::dynamic_ecs_stat(a[0] as u32) as f64,
        10 => super::dynamic::dynamic_ecs_version() as f64,
        11 => super::dynamic::dynamic_obb(a[0] as u32) as f64,
        12 => super::dynamic::dynamic_ray(a[0] as u32, a[1] as u32, a[2] as u32) as f64,
        13 => super::dynamic::dynamic_ready(a[0] as u32, a[1] as u32) as f64,
        14 => super::dynamic::dynamic_seed(a[0] as u32) as f64,
        15 => super::dynamic::dynamic_update(a[0] as u32, a[1] as u32, a[2] as u32, a[3] as u32)
            as f64,
        16 => super::dynamic::dynamic_world_dispose() as f64,
        17 => super::ecs_domain_records(a[0] as u32) as f64,
        18 => super::ecs_registry_stat(a[0] as u32) as f64,
        19 => super::ecs_runtime_version() as f64,
        20 => super::index_stats() as f64,
        21 => super::kart::kart_abi_version() as f64,
        22 => super::kart::kart_flags_len() as f64,
        24 => super::kart::kart_runtime_layout() as f64,
        25 => super::kart::kart_runtime_len() as f64,
        26 => super::kart::kart_values_len() as f64,
        27 => super::obb() as f64,
        28 => super::dynamic::obstacle_world_commit() as f64,
        29 => {
            super::dynamic::obstacle_world_configure(a[0] as u32, a[1] as u32, a[2] as u32) as f64
        }
        30 => super::dynamic::obstacle_world_pair() as f64,
        31 => super::dynamic::obstacle_world_prepare(a[0] as u32, a[1] as u32) as f64,
        32 => super::dynamic::obstacle_world_update(a[0] as u32) as f64,
        33 => super::rays(a[0] as u32) as f64,
        34 => super::scene::scene_abi_version() as f64,
        35 => super::scene::scene_command(a[0] as u32) as f64,
        36 => super::scene::scene_command_for(a[0] as u32, a[1] as u32) as f64,
        37 => super::scene::scene_configure(
            a[0] as u32,
            a[1] as u32,
            a[2] as u32,
            a[3] as u32,
            a[4] as u32,
        ) as f64,
        38 => super::scene::scene_configure_compact(
            a[0] as u32,
            a[1] as u32,
            a[2] as u32,
            a[3] as u32,
            a[4] as u32,
        ) as f64,
        39 => super::scene::scene_create(
            a[0] as u32,
            a[1] as u32,
            a[2] as u32,
            a[3] as u32,
            a[4] as u32,
            a[5] as u32,
        ) as f64,
        40 => {
            super::scene::scene_dispose();
            0.
        }
        41 => super::scene::scene_seal() as f64,
        42 => super::scene::scene_select(a[0] as u32) as f64,
        43 => super::seal() as f64,
        44 => super::kart::substep::simulation_abi_version() as f64,
        45 => {
            super::kart::substep::simulation_cancel();
            0.
        }
        46 => {
            super::kart::substep::simulation_configure(a[0] as u32, a[1] as u32, a[2] as u32) as f64
        }
        47 => {
            super::kart::substep::simulation_dispose();
            0.
        }
        48 => super::kart::substep::simulation_frame(a[0] as f64, a[1] as u32) as f64,
        49 => super::kart::substep::simulation_step(a[0] as f64, a[1] as u32) as f64,
        50 => super::track::track_abi_version() as f64,
        51 => super::track::track_configure(
            a[0] as u32,
            a[1] as u32,
            a[2] as u32,
            a[3] as u32,
            a[4] as u32,
            a[5] as u32,
        ) as f64,
        52 => {
            super::track::track_dispose();
            0.
        }
        53 => super::track::track_event(a[0] as u32, a[1] as u32) as f64,
        54 => super::track::track_event_geometry_count(a[0] as u32, a[1] as u32) as f64,
        55 => super::track::track_map(a[0] as u32, a[1] as u32) as f64,
        56 => super::track::track_prefix_mode(a[0] as u32) as f64,
        57 => super::track::track_prepare_prefixes() as f64,
        58 => super::track::track_query(a[0] as u32, a[1] as u32) as f64,
        59 => super::track::track_route_begin(a[0] as u32, a[1] as u32) as f64,
        60 => {
            super::track::track_route_cancel(a[0] as u32);
            0.
        }
        61 => super::track::track_route_step(a[0] as u32) as f64,
        62 => super::wheel_rays() as f64,
        63 => super::scene::world_abi_version() as f64,
        64 => super::dynamic::dynamic_obstacle_prepare(a[0] as u32, a[1], a[2] as u32) as f64,
        65 => super::dynamic::dynamic_obstacle_throttle(a[0] as u32, a[1], a[2] as u32) as f64,
        66 => super::dynamic::dynamic_obstacle_update(a[0] as u32, a[1]) as f64,
        _ => unreachable!(),
    }
}

/// Resident graphics matrix, copied only inside Rust; never published as an alias.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn scene_matrix_changed(
    scene: u32,
    node: u32,
    known: Option<u64>,
) -> Option<(u64, Option<[f64; 16]>)> {
    super::scene::app_matrix_changed(scene, node, known)
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn scene_matrix(scene: u32, node: u32) -> Option<[f64; 16]> {
    super::scene::app_matrix(scene, node)
}

#[cfg(any(test, feature = "test-fixtures"))]
pub fn owned_roots() -> [u32; 7] {
    [
        super::ecs_domain_records(0),
        super::ecs_domain_records(1),
        super::ecs_domain_records(2),
        super::ecs_domain_records(3),
        super::scene::app_root_records(),
        super::dynamic::app_root_records(),
        super::track::app_caps_records(),
    ]
}

/// Shared f64-order matrix and controller primitives for App render consumers.
pub fn matrix_multiply(a: [f64; 16], b: [f64; 16]) -> [f64; 16] {
    super::scene_math::multiply(a, b)
}
pub fn matrix_inverse(a: [f64; 16]) -> [f64; 16] {
    super::scene_math::inverse(a)
}
pub fn controller_time(
    base: &[f64],
    state: &mut [f64],
    time: u32,
    start: f64,
    stop: f64,
) -> Result<f64> {
    super::scene_prs::sample_time(base, state, time, start, stop, false)
        .map_err(|_| "Controller time rejected")
}

pub fn number_word(v: f64) -> u32 {
    super::scene_prs::word(v)
}

pub use crate::kart::substep::outer_frame::ModeFrame;
/// Native numerical phases borrow the existing Kart/Step SoA directly. The
/// compatibility domain/kind ABI is not used by these operations.
pub mod physics {
    pub use crate::dynamic::ecs::{Geometry, GeometryIndex};
    pub use crate::dynamic::NativeContact as Contact;
    pub use crate::kart::read::{
        AudioContext, AudioInput, ChargerPresentation, DrivingFeedback, DrivingFxInput,
        DrivingFxParams, PhysicsAudioParams, PhysicsRead, PhysicsReadParams, ReadContext,
        SlotPresentation, WheelSample, WheelSnapshot,
    };
    #[cfg(any(test, feature = "test-fixtures"))]
    pub use crate::kart::substep::native::{
        dynamic_contacts, dynamic_ray, obstacle_bounds, static_contacts, static_ray, with_phase,
    };
    pub use crate::kart::substep::native::{Body, PhysicsPhase, PresentationHit, RayHit};
    pub use crate::kart::substep::StepColumns;
    pub use crate::kart::{BoosterHudEvent, KartColumns};
    pub use crate::road_columns::RoadColumns;
    /// Persistent typed physics roots. Call prepare() before taking an entity
    /// baseline; these replace two formerly opaque non-send resources.
    pub fn root_count(world: &bevy_ecs::world::World) -> usize {
        let Some(mut query) = world.try_query::<bevy_ecs::world::EntityRef>() else {
            return 0;
        };
        query
            .iter(world)
            .filter(|entity| {
                entity.contains::<KartColumns>()
                    || entity.contains::<StepColumns>()
                    || entity.contains::<RoadColumns>()
            })
            .count()
    }
}
pub use crate::track::native as route;
#[cfg(any(test, feature = "test-fixtures"))]
pub fn kart_outer_frame_with_policy(
    packet: &[f64],
    policy: impl FnMut(ModeFrame<'_>) -> Result<()>,
) -> Result<Vec<f64>> {
    super::kart::substep::outer_frame::advance_with_policy(packet, policy)
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn kart_outer_frame(packet: &[f64]) -> Result<Vec<f64>> {
    super::kart::substep::outer_frame::advance(packet)
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn scene_sample(scene: u32, node: u32, time: f64) -> Result<[f64; 16]> {
    super::scene::app_sample(scene, node, time)
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn scene_sample_authored_motion(scene: u32, node: u32, age: f64) -> Result<[f64; 16]> {
    super::scene::app_with_scene_instance(scene, |instance| {
        instance.sample_authored_motion(node, age)
    })
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn scene_play(scene: u32, time: f64) -> Result<()> {
    super::scene::app_play(scene, time)
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn kart_shadow(rect: [f64; 4], matrix: [f64; 16]) -> Result<Option<[f32; 12]>> {
    super::kart::substep::outer_frame::shadow(rect, matrix)
}
pub use super::kart::substep::drift_frame::{
    Drift, DriftParams, DriftPose, DriftSurface, Timeline as DriftTimeline,
};

/// Shared KSV status packing. Motion requests retain f64 truncation and
/// modulo-2^32 wrapping of encoded values; no f32 conversion occurs.
pub fn runtime_status(state: u32, drifting: bool, accelerating: bool, motion: Option<f64>) -> u32 {
    let mut result = match state {
        1 => 7,
        2 => 3,
        3 => 1,
        4 => 2,
        5..=8 => 1,
        13 => 5,
        14 => 6,
        18 => 4,
        _ => 0,
    };
    result |= motion.map_or(0, ksv_motion_bits);
    if drifting {
        result |= 128;
    }
    if state == 10 {
        result |= 8192;
    }
    if accelerating {
        result |= 32768;
    }
    result & 65535
}

pub(crate) fn ksv_motion_bits(motion: f64) -> u32 {
    let motion = motion.trunc();
    if motion.is_finite() && motion >= 3. {
        (number_word(motion - 3.) & 15) << 3
    } else {
        0
    }
}

pub use super::kart::drift_infinite::Charge as DriftInfinite;
#[cfg(any(test, feature = "test-fixtures"))]
pub fn drift_infinite_initialize() {
    super::kart::app_drift_initialize();
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn drift_infinite_command(command: &serde_json::Value) -> Result<serde_json::Value> {
    super::kart::app_drift_command(command)
}

#[cfg(any(test, feature = "test-fixtures"))]
pub fn update_moving_road(handle: u32, elapsed: u32, rebase: bool) -> Result<()> {
    super::dynamic::app_update_road(handle, elapsed, rebase)
}

/// Original source-model client matrix (Z-up), used by event/road animators.
/// scene_matrix intentionally returns the renderer's course graphics matrix.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn scene_client_matrix(scene: u32, node: u32) -> Option<[f64; 16]> {
    super::scene::client_matrix(scene, node)
}

#[cfg(any(test, feature = "test-fixtures"))]
pub fn scene_clone(scene: u32) -> Result<u32> {
    super::scene::app_clone(scene)
}

#[cfg(test)]
mod retained_read_tests {
    use super::{exchange, read_into, Word};
    fn compare<T: Word>(mut source: Vec<T>, offset: usize, count: usize) {
        let old = exchange(&mut source, offset, count, None).unwrap();
        let mut retained = vec![99.; source.len() + 8];
        let capacity = retained.capacity();
        read_into(&source, offset, count, &mut retained).unwrap();
        assert_eq!(
            old.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            retained.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );
        assert_eq!(retained.capacity(), capacity);
    }
    #[test]
    fn retained_read_matches_original_snapshot_bits_and_numeric_widths() {
        compare(
            vec![
                -0.,
                0.,
                f64::from_bits(0x7ff8000000000042),
                f64::INFINITY,
                1.25,
            ],
            0,
            5,
        );
        compare(vec![0u8, 255, 3], 1, 2);
        compare(vec![0u32, u32::MAX, 7], 0, 3);
    }
    #[test]
    fn retained_read_preserves_errors_and_destination_on_invalid_range() {
        let mut original = vec![1., 2.];
        for (offset, count) in [
            (3, 0),
            (1, 2),
            (0, 2_000_001),
            (usize::MAX, 1),
            (1, usize::MAX),
        ] {
            let expected = exchange(&mut original, offset, count, None).unwrap_err();
            let mut destination = vec![-0., 17.];
            assert_eq!(
                read_into(&original, offset, count, &mut destination),
                Err(expected)
            );
            assert_eq!(destination[0].to_bits(), (-0f64).to_bits());
            assert_eq!(destination[1], 17.);
        }
        let mut destination = vec![3.];
        read_into(&original, 2, 0, &mut destination).unwrap();
        assert!(destination.is_empty());
    }
}

#[cfg(test)]
mod world_command_tests {
    use super::*;

    fn bits(values: Vec<f64>) -> Vec<u64> {
        values.into_iter().map(f64::to_bits).collect()
    }

    #[test]
    fn retired_vehicle_dispatch_rejects_the_whole_batch_without_shifting_ids() {
        let mut world = World::new();
        let ops: Vec<serde_json::Value> = serde_json::from_str(OPERATIONS).unwrap();
        assert_eq!(ops.len(), ARITIES.len());
        assert!(ops[23].is_null());
        for (id, spec) in ops.iter().enumerate().filter(|(_, spec)| !spec.is_null()) {
            assert_eq!(spec["arity"].as_u64(), Some(ARITIES[id] as u64));
        }
        assert_eq!(ops[24]["name"], "kart_runtime_layout");
        assert_eq!(ops[51]["name"], "track_configure");
        let before = owned_roots_in_world(&world);
        assert_eq!(
            batch_in_world(&mut world, &[0, 23], &[77., 7., 1.]),
            Err("Unknown simulation command")
        );
        assert_eq!(owned_roots_in_world(&world), before);
        assert_eq!(
            validate_batch(&[23], &[]),
            Err("Unknown simulation command")
        );
        assert_eq!(
            batch_in_world(&mut world, &[24], &[]).unwrap(),
            [kart::kart_runtime_layout() as f64]
        );
    }

    #[test]
    fn one_face_road_exports_complete_diagnostics_and_wheel_hits() {
        let mut world = World::new();
        prepare_world(&mut world);
        for (batch_size, op, count) in [(1., 20, 4), (4., 62, 20)] {
            // Configure one triangle, seal and invoke the public operation.
            assert_eq!(
                batch_in_world(&mut world, &[1, 43, op], &[1., batch_size]).unwrap(),
                [0.; 3]
            );
            let result = buffer_in_world(&mut world, 0, 3, 0, 0, count, None).unwrap();
            if op == 20 {
                assert_eq!(result[..2], [1., 1.]);
            } else {
                // A zero-area face produces four complete miss records.
                assert_eq!(result, [-1., f64::INFINITY, 0., 0., 0.].repeat(4));
            }
            assert_eq!(batch_in_world(&mut world, &[2], &[]).unwrap(), [0.]);
        }
    }

    #[test]
    fn native_batches_and_buffers_match_legacy_and_isolate_worlds() {
        let mut first = World::new();
        let mut second = World::new();
        let mut legacy = World::new();
        in_world(&mut legacy, prepare);
        prepare_world(&mut first);
        prepare_world(&mut second);

        let initial = [1, 46, 51, 39];
        let args = [
            1., 4., // Road
            1., 1., 0., // Step
            1., 1., 0., 0., 0., 0., // Track
            1., 0., 0., 0., 0., 1., // Compact scene
        ];
        let expected = in_world(&mut legacy, || batch(&initial, &args).unwrap());
        assert_eq!(expected[..3], [0.; 3]);
        assert_eq!(
            batch_in_world(&mut first, &initial, &args).unwrap(),
            expected
        );
        assert_eq!(
            batch_in_world(&mut second, &initial, &args).unwrap(),
            expected
        );
        let scene = expected[3] as u32;

        for (domain, kind, owner, input) in [
            (1, 0, 0, &[-0., 2.][..]),
            (3, 0, 0, &[-0., 0., 1.][..]),
            (
                4,
                4,
                scene,
                &[1., -0., f64::from_bits(0x7ff8000000000042)][..],
            ),
            (7, 0, 0, &[2., 1.][..]),
        ] {
            buffer_in_world(&mut first, domain, kind, owner, 0, input.len(), Some(input)).unwrap();
            in_world(&mut legacy, || {
                buffer(domain, kind, owner, 0, input.len(), Some(input)).unwrap();
                assert_eq!(
                    buffer_len(domain, kind, owner).unwrap(),
                    buffer_len_in_world(&mut first, domain, kind, owner).unwrap()
                );
                assert_eq!(
                    bits(buffer(domain, kind, owner, 0, input.len(), None).unwrap()),
                    bits(
                        buffer_in_world(&mut first, domain, kind, owner, 0, input.len(), None)
                            .unwrap()
                    )
                );
            });
            assert_ne!(
                bits(
                    buffer_in_world(&mut second, domain, kind, owner, 0, input.len(), None)
                        .unwrap()
                ),
                input.iter().copied().map(f64::to_bits).collect::<Vec<_>>(),
            );
        }

        for (ops, args) in [
            (
                &[6, 29, 4, 13, 14, 15, 12, 11, 7, 9][..],
                &[
                    2., 0., 1., 1., 1., 1., 1., 0., 1., 1., 0., 0., 0., 1., 0., 0., 1., 1., 0., 0.,
                ][..],
            ),
            (
                &[33, 57, 56, 58, 48, 45, 49][..],
                &[1., 1., 0., 0., 0., 0., 0., 0.][..],
            ),
            (
                &[42, 35, 40, 42, 8, 8, 16][..],
                &[scene as f64, 0., scene as f64, 0., 1.][..],
            ),
        ] {
            let expected = in_world(&mut legacy, || batch(ops, args).unwrap());
            assert_eq!(
                bits(batch_in_world(&mut first, ops, args).unwrap()),
                bits(expected)
            );
        }
        assert!(scenes::matrix(&first, scene, 0).is_none());
        assert!(scenes::matrix(&second, scene, 0).is_some());
        assert_eq!(batch_in_world(&mut second, &[9], &[0.]), Ok(vec![0.]));
    }
}
