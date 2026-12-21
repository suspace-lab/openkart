//! ABI 3 geometry arena; world ABI1 may borrow resident scene matrices/bounds.
//! Fixed buffers are allocated at configuration, never during update/query.
use super::{cross, f, intersects, ray, sub, triangle_center, v, V};
#[cfg(all(feature = "bevy-ecs", not(feature = "app-world")))]
mod obstacle_ecs;
#[cfg(any(feature = "app-world", not(feature = "bevy-ecs")))]
pub(crate) mod owned;
#[cfg(all(feature = "bevy-ecs", not(feature = "app-world")))]
use obstacle_ecs as ecs;
#[cfg(feature = "app-world")]
pub(crate) mod native_ecs;
#[cfg(feature = "bevy-ecs")]
use ecs::Owners;
#[cfg(feature = "app-world")]
pub(crate) use native_ecs as ecs;
#[cfg(not(feature = "bevy-ecs"))]
type Owners = Vec<Option<Dynamic>>;
// Obstacle actor words mirror the standalone ABI.
mod obstacle_word {
    use std::ops::Range;

    pub(super) const WORDS: usize = 24;
    pub(super) const GEOMETRY_TIME: usize = 0;
    pub(super) const RADIUS: usize = 1;
    pub(super) const POSITION_X: usize = 2;
    pub(super) const POSITION_Y: usize = 3;
    pub(super) const POSITION_Z: usize = 4;
    pub(super) const POSITION: Range<usize> = 2..5;
    pub(super) const UPDATE_REQUIRED: usize = 5;
    pub(super) const PREPARED: usize = 6;
    pub(super) const REVISION: usize = 7;
    pub(super) const VELOCITY_FACTOR: usize = 8;
    pub(super) const PRESS_MODE: usize = 9;
    pub(super) const BOUNDS_KIND: usize = 10;
    pub(super) const BOUNDS: Range<usize> = 11..17;
    pub(super) const BOUNDS_MIN: usize = 11;
    pub(super) const BOUNDS_MAX: usize = 14;
    pub(super) const REQUEST_TIME: usize = 17;
}

#[derive(Clone, Default)]
struct Dynamic {
    /// Committed (exclusive triangle end, placement handle) ranges for native audio.
    #[cfg(feature = "app-world")]
    placements: [(usize, usize); 8],
    source: Vec<f64>,
    properties: Vec<f64>,
    geometry: Vec<f64>,
    previous: Vec<f64>,
    ready: Vec<bool>,
    query: [f64; 16],
    ids: Vec<u32>,
    matrix_ids: Vec<u32>,
    scene: Option<(u32, u32, bool)>,
    changes: Vec<u8>,
    obstacle: [f64; obstacle_word::WORDS],
    count: usize,
    active: usize,
}
struct Arena {
    capacities: [u32; 512],
    owners: Owners,
    configured: bool,
    obstacles: Option<ObstacleOwner>,
}
#[cfg(all(feature = "bevy-ecs", not(feature = "app-world")))]
type ObstacleOwner = std::sync::Arc<std::sync::RwLock<Box<ObstacleWorld>>>;
#[cfg(feature = "app-world")]
type ObstacleOwner = ecs::SnapshotHandle;
#[cfg(not(feature = "bevy-ecs"))]
type ObstacleOwner = Box<ObstacleWorld>;
#[derive(Clone)]
struct ObstacleWorld {
    #[cfg(not(feature = "bevy-ecs"))]
    snapshot: usize,
    #[cfg(not(feature = "bevy-ecs"))]
    first: usize,
    #[cfg(not(feature = "bevy-ecs"))]
    count: usize,
    io: [f64; 32],
    pending: Vec<f64>,
    properties: Vec<f64>,
    pending_count: usize,
}
impl ObstacleWorld {
    const POSITION: std::ops::Range<usize> = 0..3;
    const SELECTED_COUNT: usize = 3;
    const HANDLES: usize = 4;
    const REVISIONS: usize = 12;
    const TRIANGLE_COUNTS: usize = 20;

    fn position(&self) -> V {
        self.io[Self::POSITION].try_into().unwrap()
    }

    #[cfg(feature = "app-world")]
    fn set_position(&mut self, position: V) {
        self.io[Self::POSITION].copy_from_slice(&position);
    }

    fn set_selected_count(&mut self, count: usize) {
        self.io[Self::SELECTED_COUNT] = count as f64;
    }

    fn set_selected(&mut self, index: usize, handle: usize, revision: f64, triangles: usize) {
        self.io[Self::HANDLES + index] = handle as f64;
        self.io[Self::REVISIONS + index] = revision;
        self.io[Self::TRIANGLE_COUNTS + index] = triangles as f64;
    }
}

// Preserve the standalone ABI's allocation order; App-owned metadata is a
// registered root only in the new runtime, alongside the same ECS row storage.
fn empty_arena() -> Arena {
    Arena {
        capacities: [0; 512],
        owners: Owners::new(),
        configured: false,
        obstacles: None,
    }
}
#[cfg(not(feature = "app-world"))]
thread_local! { static DYNAMIC: std::cell::RefCell<Arena> = std::cell::RefCell::new(empty_arena()); }
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
struct AppArena;
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
static DYNAMIC: AppArena = AppArena;
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
impl AppArena {
    fn with<R>(&self, action: impl FnOnce(&super::OwnerCell<Arena>) -> R) -> R {
        let cell =
            super::ecs_storage::with_world(|world| super::OwnerCell::in_world(world, empty_arena));
        action(&cell)
    }
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
fn with_dynamic<R>(handle: u32, invalid: R, action: impl FnOnce(&mut Dynamic) -> R) -> R {
    DYNAMIC.with(|arena| {
        let mut arena = arena.borrow_mut();
        #[cfg(feature = "app-world")]
        {
            arena.owners.with_mut(handle as usize, invalid, action)
        }
        #[cfg(not(feature = "app-world"))]
        {
            let mut slot = arena.owners.get_mut(handle as usize);
            match slot.as_mut().and_then(|v| v.as_mut()) {
                Some(owner) => action(owner),
                None => invalid,
            }
        }
    })
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
fn owner_capacity(owners: &Owners, id: usize) -> Option<usize> {
    #[cfg(feature = "app-world")]
    {
        owners.capacity(id)
    }
    #[cfg(not(feature = "app-world"))]
    {
        owners.get(id)?.as_ref().map(|d| d.ready.len())
    }
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_abi_version() -> u32 {
    super::prepare_ecs_domains();
    3
}
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_ecs_version() -> u32 {
    if cfg!(feature = "bevy-ecs") {
        1
    } else {
        0
    }
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_ecs_stat(kind: u32) -> u32 {
    #[cfg(feature = "bevy-ecs")]
    {
        DYNAMIC.with(|a| a.borrow().owners.stat(kind))
    }
    #[cfg(not(feature = "bevy-ecs"))]
    {
        let _ = kind;
        0
    }
}
#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_capacities_ptr() -> usize {
    DYNAMIC.with(|arena| arena.borrow().capacities.as_ptr() as usize)
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_configure(owners: u32) -> i32 {
    DYNAMIC.with(|arena| {
        let mut arena = arena.borrow_mut();
        let Some(counts) = arena.allocation_counts(owners) else {
            return -1;
        };
        arena.owners = allocate_rows(counts).collect();
        arena.configured = true;
        0
    })
}

impl Arena {
    fn allocation_counts(&self, owners: u32) -> Option<&[u32]> {
        if self.configured || owners == 0 || owners > 512 {
            return None;
        }
        let counts = &self.capacities[..owners as usize];
        if counts.iter().any(|count| *count > 32768)
            || counts.iter().map(|count| *count as u64).sum::<u64>() > 131072
        {
            return None;
        }
        Some(counts)
    }
}

fn allocate_rows(counts: &[u32]) -> impl Iterator<Item = Option<Dynamic>> + '_ {
    // Allocate every owner before publishing views. No later creation,
    // growth, ID reuse or per-query allocation can invalidate another owner.
    // Deferred optimization (dynamic-arena-layout): retain disjoint per-owner arrays
    // and query scratch. One contiguous SoA slab could reduce configuration
    // allocations/pointer overhead (gain not yet measured); require handle/range
    // isolation, disposal, nested-query order and initialization timing A/B.
    counts.iter().map(|count| {
        let count = *count as usize;
        Some(Dynamic {
            #[cfg(feature = "app-world")]
            placements: Default::default(),
            source: vec![0.0; count * 25],
            properties: vec![0.0; count * 2],
            geometry: vec![0.0; count * 18],
            previous: vec![0.0; count * 9],
            ready: vec![false; count],
            query: [0.0; 16],
            ids: vec![0; count],
            matrix_ids: vec![0; count],
            scene: None,
            changes: vec![0; count],
            obstacle: [0.0; obstacle_word::WORDS],
            count: 0,
            active: count,
        })
    })
}

/// Bind stable scene/node IDs from this instance; scene zero is a valid handle.
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_bind_scene(
    handle: u32,
    scene: u32,
    bounds_node: u32,
    convert: u32,
) -> i32 {
    if scene == u32::MAX {
        return with_dynamic(handle, -1, |d| {
            d.scene = None;
            0
        });
    }
    if convert > 1 || super::scene::client_matrix(scene, bounds_node).is_none() {
        return -1;
    }
    with_dynamic(handle, -1, |d| {
        d.scene = Some((scene, bounds_node, convert != 0));
        0
    })
}
#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_source_ptr(handle: u32) -> usize {
    with_dynamic(handle, 0, |d| d.source.as_ptr() as usize)
}
#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_geometry_ptr(handle: u32) -> usize {
    with_dynamic(handle, 0, |d| d.geometry.as_ptr() as usize)
}
#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_query_ptr(handle: u32) -> usize {
    with_dynamic(handle, 0, |d| d.query.as_ptr() as usize)
}
#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_ids_ptr(handle: u32) -> usize {
    with_dynamic(handle, 0, |d| d.ids.as_ptr() as usize)
}
#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn obstacle_state_ptr(handle: u32) -> usize {
    with_dynamic(handle, 0, |d| d.obstacle.as_ptr() as usize)
}
#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_matrix_ids_ptr(handle: u32) -> usize {
    with_dynamic(handle, 0, |d| d.matrix_ids.as_ptr() as usize)
}
#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_changes_ptr(handle: u32) -> usize {
    with_dynamic(handle, 0, |d| d.changes.as_ptr() as usize)
}
// Configure before publishing any views: staging allocations may grow memory.
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn obstacle_world_configure(snapshot: u32, first: u32, count: u32) -> i32 {
    DYNAMIC.with(|arena| {
        let mut a = arena.borrow_mut();
        let (snapshot, first, count) = (snapshot as usize, first as usize, count as usize);
        let Some(state) =
            a.snapshot_state(snapshot, first, count, |id| owner_capacity(&a.owners, id))
        else {
            return -1;
        };
        #[cfg(all(feature = "bevy-ecs", not(feature = "app-world")))]
        let state = std::sync::Arc::new(std::sync::RwLock::new(state));
        #[cfg(all(feature = "bevy-ecs", not(feature = "app-world")))]
        if a.owners
            .configure_actors(snapshot, first, count, state.clone())
            .is_err()
        {
            return -1;
        }
        #[cfg(feature = "app-world")]
        let state = match a.owners.configure_actors(snapshot, first, count, state) {
            Ok(state) => state,
            Err(()) => return -1,
        };
        a.obstacles = Some(state);
        0
    })
}
impl Arena {
    fn snapshot_state(
        &self,
        snapshot: usize,
        first: usize,
        count: usize,
        capacity_of: impl Fn(usize) -> Option<usize>,
    ) -> Option<Box<ObstacleWorld>> {
        if !self.configured
            || self.obstacles.is_some()
            || count == 0
            || first > self.owners.len()
            || count > self.owners.len().saturating_sub(first)
            || snapshot >= first
            || capacity_of(snapshot).is_none()
            || (first..first + count).any(|id| capacity_of(id).is_none())
        {
            return None;
        }
        let capacity = capacity_of(snapshot).unwrap();
        if (first..first + count)
            .map(|id| capacity_of(id).unwrap())
            .sum::<usize>()
            > capacity
        {
            return None;
        }
        Some(Box::new(ObstacleWorld {
            #[cfg(not(feature = "bevy-ecs"))]
            snapshot,
            #[cfg(not(feature = "bevy-ecs"))]
            first,
            #[cfg(not(feature = "bevy-ecs"))]
            count,
            io: [0.0; 32],
            pending: vec![0.0; capacity * 18],
            properties: vec![0.0; capacity * 2],
            pending_count: 0,
        }))
    }
}

#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn obstacle_world_ptr(kind: u32) -> usize {
    DYNAMIC.with(|arena| {
        let a = arena.borrow();
        let Some(w) = a.obstacles.as_ref() else {
            return 0;
        };
        #[cfg(feature = "bevy-ecs")]
        let guard = w.try_read().expect("Reentrant obstacle IO");
        #[cfg(feature = "bevy-ecs")]
        let w = &**guard;
        match kind {
            0 => w.io.as_ptr() as usize,
            1 => w.pending.as_ptr() as usize,
            2 => w.properties.as_ptr() as usize,
            _ => 0,
        }
    })
}
#[cfg(not(feature = "app-world"))]
fn valid_bounds(d: &Dynamic) -> bool {
    d.scene.is_none_or(|(scene, node, convert)| {
        super::scene::client_bounds(scene, node, convert).is_some()
    })
}
#[cfg(any(not(feature = "app-world"), test))]
fn prepare_actor(d: &mut Dynamic, time: u32, paired: u32, position: &[f64]) -> bool {
    let bounds = d
        .scene
        .map(|(scene, node, convert)| super::scene::client_bounds(scene, node, convert).unwrap());
    prepare_actor_with_bounds(d, time, paired, position, bounds)
}
fn prepare_actor_with_bounds(
    d: &mut Dynamic,
    time: u32,
    paired: u32,
    position: &[f64],
    bounds: Option<[f64; 7]>,
) -> bool {
    if let Some(b) = bounds {
        d.obstacle[obstacle_word::BOUNDS_KIND] = b[0] - 1.0;
        d.obstacle[obstacle_word::BOUNDS].copy_from_slice(&b[1..7]);
    }
    let s = &mut d.obstacle;
    // Keep f32 rounding at the bounds and distance boundaries, the x/z/y
    // distance order and strict comparisons; fusion or reassociation changes
    // NaN/Infinity handling, wrap behavior and threshold trajectories.
    s[obstacle_word::RADIUS] = match s[obstacle_word::BOUNDS_KIND] as u32 {
        0 => {
            let mut half = [0.0; 3];
            for axis in 0..3 {
                let max = s[obstacle_word::BOUNDS_MAX + axis];
                half[axis] = f(max - f(f(s[obstacle_word::BOUNDS_MIN + axis] + max) * 0.5));
            }
            f(f(f(f(half[0] * half[0]) + f(half[1] * half[1])) + f(half[2] * half[2])).sqrt())
        }
        1 => 0.0,
        2 => f64::INFINITY,
        _ => f64::NAN,
    };
    if s[obstacle_word::GEOMETRY_TIME] == 0.0 {
        s[obstacle_word::GEOMETRY_TIME] = time as f64;
    }
    s[obstacle_word::REQUEST_TIME] = time as f64;
    let throttle = throttle_actor(s, time as f64, paired, position);
    s[obstacle_word::UPDATE_REQUIRED] = if throttle { 0.0 } else { 1.0 };
    !throttle
}
fn throttle_actor(
    s: &[f64; obstacle_word::WORDS],
    time: f64,
    paired: u32,
    position: &[f64],
) -> bool {
    let distance = f(f(s[obstacle_word::RADIUS] * 4.0) + 10.0);
    let x = f(s[obstacle_word::POSITION_X] - position[0]);
    let y = f(s[obstacle_word::POSITION_Y] - position[1]);
    let z = f(s[obstacle_word::POSITION_Z] - position[2]);
    paired != 0
        && super::kart::uint(time - s[obstacle_word::GEOMETRY_TIME]) < 333
        && f(f(f(x * x) + f(z * z)) + f(y * y)) > f(distance * distance)
}
#[cfg(not(feature = "app-world"))]
fn valid_matrices(d: &Dynamic) -> bool {
    d.obstacle[obstacle_word::UPDATE_REQUIRED] == 0.0
        || d.matrix_ids.iter().all(|id| match d.scene {
            Some((scene, _, _)) => super::scene::client_matrix(scene, *id).is_some(),
            None => (*id as usize) < d.ready.len(),
        })
}
#[cfg(any(not(feature = "app-world"), test))]
fn update_actor(d: &mut Dynamic, time: u32) {
    if d.obstacle[obstacle_word::UPDATE_REQUIRED] == 0.0 {
        return;
    }
    update_geometry(
        d,
        1,
        time.wrapping_sub(d.obstacle[obstacle_word::GEOMETRY_TIME] as u32),
        0,
        true,
    );
    finish_actor(d, time as f64);
}
fn finish_actor(d: &mut Dynamic, time: f64) {
    d.obstacle[obstacle_word::GEOMETRY_TIME] = time;
    d.obstacle[obstacle_word::POSITION].copy_from_slice(&d.query[..3]);
    d.obstacle[obstacle_word::PREPARED] = 1.0;
    d.obstacle[obstacle_word::REVISION] =
        (d.obstacle[obstacle_word::REVISION] as u32).wrapping_add(1) as f64;
    for i in 0..d.ready.len() {
        d.properties[i * 2] = d.obstacle[obstacle_word::VELOCITY_FACTOR];
        d.properties[i * 2 + 1] = d.obstacle[obstacle_word::PRESS_MODE];
    }
}
/// Individual public owners use the same radius/throttle policy as the shared
/// obstacle world. Their explicit callback bounds remain the input authority.
// Deferred optimization (obstacle-individual-clock): keep f64 subtraction before uint
// conversion for public fractional clocks and the f32 radius/distance
// order. Integer-only clocks/SIMD are not yet measured; require wrap, callbacks,
// retained mutable escape, exact shared/individual geometry and CPU/GPU A/B.
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_obstacle_prepare(handle: u32, time: f64, paired: u32) -> i32 {
    with_dynamic(handle, -1, |d| d.prepare_single(time, paired))
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_obstacle_throttle(handle: u32, time: f64, paired: u32) -> i32 {
    with_dynamic(handle, -1, |d| d.throttle_single(time, paired))
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_obstacle_update(handle: u32, time: f64) -> i32 {
    with_dynamic(handle, -1, |d| d.update_single(time))
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn obstacle_world_prepare(time: u32, paired: u32) -> i32 {
    DYNAMIC.with(|arena| {
        let mut a = arena.borrow_mut();
        let Arena {
            owners, obstacles, ..
        } = &mut *a;
        let Some(w) = obstacles.as_mut() else {
            return -1;
        };
        #[cfg(all(feature = "bevy-ecs", not(feature = "app-world")))]
        let mut guard = w.try_write().expect("Reentrant obstacle prepare");
        #[cfg(all(feature = "bevy-ecs", not(feature = "app-world")))]
        let w = &mut **guard;
        #[cfg(not(feature = "app-world"))]
        {
            w.pending_count = 0;
            w.set_selected_count(0);
        }
        #[cfg(feature = "app-world")]
        {
            let _ = w;
            owners.prepare(time, paired)
        }
        #[cfg(all(feature = "bevy-ecs", not(feature = "app-world")))]
        {
            owners.prepare(time, paired, w.position())
        }
        #[cfg(not(feature = "bevy-ecs"))]
        {
            // Validate the entire batch before advancing any actor state.
            for id in w.first..w.first + w.count {
                let Some(d) = owners[id].as_ref() else {
                    return -1;
                };
                if !valid_bounds(d) {
                    return -1;
                }
            }
            let mut updates = 0;
            for id in w.first..w.first + w.count {
                if prepare_actor(owners[id].as_mut().unwrap(), time, paired, &w.io) {
                    updates += 1
                }
            }
            updates
        }
    })
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn obstacle_world_update(time: u32) -> i32 {
    DYNAMIC.with(|arena| {
        let mut a = arena.borrow_mut();
        let Arena {
            owners, obstacles, ..
        } = &mut *a;
        let Some(w) = obstacles.as_mut() else {
            return -1;
        };
        #[cfg(feature = "bevy-ecs")]
        {
            let _ = w;
            owners.update(time)
        }
        #[cfg(not(feature = "bevy-ecs"))]
        {
            for id in w.first..w.first + w.count {
                let Some(d) = owners[id].as_ref() else {
                    return -1;
                };
                if !valid_matrices(d) {
                    return -1;
                }
            }
            for id in w.first..w.first + w.count {
                update_actor(owners[id].as_mut().unwrap(), time);
            }
            0
        }
    })
}
fn pair_actor(
    d: &Dynamic,
    w: &mut ObstacleWorld,
    handle: usize,
    selected: &mut usize,
    count: &mut usize,
) -> Result<(), i32> {
    let s = &d.obstacle;
    let radius = f(s[obstacle_word::RADIUS] * 4.0);
    let [px, py, pz] = w.position();
    let x = f(s[obstacle_word::POSITION_X] - px);
    let y = f(s[obstacle_word::POSITION_Y] - py);
    let z = f(s[obstacle_word::POSITION_Z] - pz);
    if !(f(f(f(x * x) + f(z * z)) + f(y * y)) < f(radius * radius)) {
        return Ok(());
    }
    let n = if s[obstacle_word::PREPARED] != 0.0 {
        d.ready.len()
    } else {
        0
    };
    if (*count + n) * 18 > w.pending.len() {
        return Err(-1);
    }
    w.set_selected(*selected, handle, s[obstacle_word::REVISION], n);
    // Deferred optimization (obstacle-staging-copy): keep distinct pending/committed
    // snapshots across nested updates and callbacks. Handle-only snapshots
    // could avoid native copies (not yet measured); prove those lifetimes first.
    w.pending[*count * 18..(*count + n) * 18].copy_from_slice(&d.geometry[..n * 18]);
    w.properties[*count * 2..(*count + n) * 2].copy_from_slice(&d.properties[..n * 2]);
    *count += n;
    *selected += 1;
    Ok(())
}
fn commit_snapshot(d: &mut Dynamic, w: &mut ObstacleWorld) -> i32 {
    let count = w.pending_count;
    d.geometry[..count * 18].copy_from_slice(&w.pending[..count * 18]);
    d.properties[..count * 2].copy_from_slice(&w.properties[..count * 2]);
    #[cfg(feature = "app-world")]
    {
        // Pairing prepares the next snapshot while wheel rays may still read
        // this one. Publish the ownership ranges together with its geometry.
        let mut end: usize = 0;
        for (index, slot) in d.placements.iter_mut().enumerate() {
            if index < w.io[ObstacleWorld::SELECTED_COUNT] as usize {
                end = end.saturating_add(w.io[ObstacleWorld::TRIANGLE_COUNTS + index] as usize);
                *slot = (end, w.io[ObstacleWorld::HANDLES + index] as usize);
            } else {
                *slot = (0, 0);
            }
        }
    }
    d.active = count;
    w.pending_count = 0;
    count as i32
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn obstacle_world_pair() -> i32 {
    DYNAMIC.with(|arena| {
        let mut a = arena.borrow_mut();
        let Arena {
            owners, obstacles, ..
        } = &mut *a;
        let Some(w) = obstacles.as_mut() else {
            return -1;
        };
        #[cfg(feature = "bevy-ecs")]
        {
            let _ = w;
            return owners.pair();
        }
        #[cfg(not(feature = "bevy-ecs"))]
        {
            let mut selected = 0;
            let mut count = 0;
            for offset in 0..w.count {
                if selected >= 8 {
                    break;
                }
                let Some(d) = owners[w.first + offset].as_ref() else {
                    return -1;
                };
                if let Err(code) = pair_actor(d, w, w.first + offset, &mut selected, &mut count) {
                    return code;
                }
            }
            w.set_selected_count(selected);
            w.pending_count = count;
            count as i32
        }
    })
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn obstacle_world_commit() -> i32 {
    DYNAMIC.with(|arena| {
        let mut a = arena.borrow_mut();
        let Arena {
            owners, obstacles, ..
        } = &mut *a;
        let Some(w) = obstacles.as_mut() else {
            return -1;
        };
        #[cfg(feature = "bevy-ecs")]
        {
            let _ = w;
            owners.commit()
        }
        #[cfg(not(feature = "bevy-ecs"))]
        {
            let Some(d) = owners.get_mut(w.snapshot).and_then(Option::as_mut) else {
                return -1;
            };
            commit_snapshot(d, w)
        }
    })
}
pub(super) fn point(p: V, m: &[f64]) -> V {
    let component =
        |i: usize| f(f(f(f(m[i] * p[0]) + f(m[i + 4] * p[1])) + f(m[i + 8] * p[2])) + m[i + 12]);
    [component(0), component(2), f(-component(1))]
}
pub(super) fn centroid(t: &[f64]) -> V {
    [
        f(f(f(t[0] + t[3]) + t[6]) * f(0.3333300054)),
        f(f(f(t[1] + t[4]) + t[7]) * f(0.3333300054)),
        f(f(f(t[2] + t[5]) + t[8]) * f(0.3333300054)),
    ]
}
pub(super) fn hypot(p: V) -> f64 {
    // Scale by the largest component before accumulating squares so extreme
    // magnitudes neither overflow nor underflow. Preserve this compensated
    // accumulation order for degenerate normals and moving platforms.
    let maximum = p[0].abs().max(p[1].abs()).max(p[2].abs());
    if p.iter().any(|x| x.is_infinite()) {
        return f64::INFINITY;
    }
    if p.iter().any(|x| x.is_nan()) {
        return f64::NAN;
    }
    if maximum == 0.0 {
        return 0.0;
    }
    let mut sum = 0.0;
    let mut compensation = 0.0;
    for x in p {
        let scaled = x / maximum;
        let square = scaled * scaled - compensation;
        let next = sum + square;
        compensation = (next - sum) - square;
        sum = next;
    }
    sum.sqrt() * maximum
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_seed(handle: u32) -> i32 {
    with_dynamic(handle, -1, |d| d.seed())
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_update(handle: u32, mode: u32, elapsed: u32, rebase: u32) -> i32 {
    with_dynamic(handle, -1, |d| d.update(mode, elapsed, rebase))
}
#[cfg(any(not(feature = "app-world"), test))]
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
fn update_geometry(d: &mut Dynamic, mode: u32, elapsed: u32, rebase: u32, compact: bool) {
    update_geometry_with_reader(d, mode, elapsed, rebase, compact, |scene, node| {
        super::scene::client_matrix(scene, node)
    });
}
fn update_geometry_with_reader(
    d: &mut Dynamic,
    mode: u32,
    elapsed: u32,
    rebase: u32,
    compact: bool,
    mut matrix_at: impl FnMut(u32, u32) -> Option<[f64; 16]>,
) {
    for i in 0..d.ready.len() {
        if mode == 1 && !compact && d.changes[i] & 64 != 0 {
            d.ready[i] = d.changes[i] & 128 != 0;
            d.changes[i] &= 3;
        }
        // Deferred optimization (world-matrix-borrow): copy 16 f64 on the Rust stack so no
        // RefCell borrow crosses geometry mutation. A scoped slice/node-group
        // cache could avoid repeated native reads (gain not yet measured); require
        // live node edits, scene disposal, ordering and geometry/latency A/B.
        let resident = if compact {
            d.scene
                .map(|(scene, _, _)| matrix_at(scene, d.matrix_ids[i]).unwrap())
        } else {
            None
        };
        let (source, matrix) = if let Some(matrix) = resident.as_ref() {
            (&d.source[i * 9..i * 9 + 9], matrix.as_slice())
        } else if compact {
            (
                &d.source[i * 9..i * 9 + 9],
                &d.source[d.ready.len() * 9 + d.matrix_ids[i] as usize * 16..][..16],
            )
        } else {
            (
                &d.source[i * 25..i * 25 + 9],
                &d.source[i * 25 + 9..i * 25 + 25],
            )
        };
        let mut vertices = [0.0; 9];
        for j in 0..3 {
            vertices[j * 3..j * 3 + 3].copy_from_slice(&point(v(source, j * 3), matrix));
        }
        let normal = cross(
            sub(v(&vertices, 3), v(&vertices, 0)),
            sub(v(&vertices, 6), v(&vertices, 0)),
        );
        let length =
            if mode == 0 {
                f(hypot(normal))
            } else {
                f(f(f(f(normal[0] * normal[0]) + f(normal[2] * normal[2]))
                    + f(normal[1] * normal[1]))
                .sqrt())
            };
        let center = centroid(&vertices);
        let previous_center = if mode == 0 {
            centroid(&d.previous[i * 9..i * 9 + 9])
        } else {
            v(&d.geometry, i * 18 + 15)
        };
        if rebase != 0 {
            for j in 0..3 {
                d.geometry[i * 18 + 12 + j] = 0.0;
            }
        } else if elapsed != 0 && (mode == 0 || d.ready[i]) {
            d.changes[i] |= 2;
            for j in 0..3 {
                d.geometry[i * 18 + 12 + j] =
                    f(f(f(center[j] - previous_center[j]) * 1000.0) / f(elapsed as f64));
            }
        }
        for j in 0..9 {
            d.geometry[i * 18 + j] = vertices[j];
            d.previous[i * 9 + j] = vertices[j];
        }
        if length > 0.0 {
            d.changes[i] |= 1;
            for j in 0..3 {
                d.geometry[i * 18 + 9 + j] = if mode == 0 {
                    f(normal[j] * f(1.0 / length))
                } else {
                    f(normal[j] / length)
                };
            }
        }
        for j in 0..3 {
            d.geometry[i * 18 + 15 + j] = center[j];
        }
        d.ready[i] = true;
    }
    let count = f(d.ready.len() as f64);
    for axis in 0..3 {
        let mut sum = 0.0;
        for i in 0..d.ready.len() {
            sum = f(sum + d.geometry[i * 18 + 15 + axis]);
        }
        d.query[axis] = if count > 0.0 { f(sum / count) } else { 0.0 };
    }
}

#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_ray(handle: u32, walls: u32, latest_tie: u32) -> i32 {
    with_dynamic(handle, -2, |d| d.wire_ray(walls, latest_tie))
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_obb(handle: u32) -> u32 {
    with_dynamic(handle, u32::MAX, |d| d.wire_obb())
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_contact_center(handle: u32, id: u32) -> i32 {
    with_dynamic(handle, -1, |d| d.contact_center(id))
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_dispose(handle: u32) -> i32 {
    DYNAMIC.with(|arena| {
        let mut arena = arena.borrow_mut();
        #[cfg(feature = "app-world")]
        {
            if arena.owners.despawn(handle as usize) {
                0
            } else {
                -1
            }
        }
        #[cfg(not(feature = "app-world"))]
        {
            let removed = {
                let Some(mut slot_guard) = arena.owners.get_mut(handle as usize) else {
                    return -1;
                };
                std::ops::DerefMut::deref_mut(&mut slot_guard)
                    .take()
                    .is_some()
            };
            if removed {
                #[cfg(feature = "bevy-ecs")]
                arena.owners.despawn(handle as usize);
                0
            } else {
                -1
            }
        }
    })
}

#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_ready(handle: u32, id: u32) -> i32 {
    with_dynamic(handle, -1, |d| d.mark_ready(id))
}

#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_active(handle: u32, count: u32) -> i32 {
    with_dynamic(handle, -1, |d| d.set_active(count))
}

#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(super) fn simulation_ray(
    handle: u32,
    origin: V,
    direction: V,
    walls: bool,
    latest_tie: bool,
) -> Result<Option<(usize, f64, V, V)>, i32> {
    with_dynamic(handle, Err(-21), |d| {
        Ok(d.simulation_ray(origin, direction, walls, latest_tie))
    })
}
#[cfg(feature = "app-world")]
pub struct NativeContact {
    pub normal: [f64; 3],
    pub velocity: [f64; 3],
}
/// AI's native query keeps the original public query scratch effects, while
/// reusing the same selector directly rather than domain/kind/op dispatch.
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_ray(
    handle: u32,
    origin: V,
    direction: V,
) -> crate::app_runtime::Result<Option<(usize, f64, V)>> {
    with_dynamic(handle, Err("AI dynamic ray rejected"), |d| {
        d.native_ray(origin, direction)
    })
}
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_contacts(
    handle: u32,
    query: &[f64; 15],
) -> crate::app_runtime::Result<Vec<NativeContact>> {
    with_dynamic(handle, Err("AI shared kernel rejected"), |d| {
        d.native_contacts(query)
    })
}
// Copy the selected ordered contacts into the vehicle's preallocated scratch.
// Public/nested obstacle queries and snapshot publications may reuse this arena
// while a press callback runs; its suspended vehicle command keeps its own data.
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(super) fn simulation_contact_records(
    handle: u32,
    box_values: &[f64],
    output: &mut [[f64; 8]],
) -> Result<usize, i32> {
    with_dynamic(handle, Err(-21), |d| d.contact_records(box_values, output))
}
#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_properties_ptr(handle: u32) -> usize {
    with_dynamic(handle, 0, |d| d.properties.as_ptr() as usize)
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dynamic_world_dispose() -> i32 {
    DYNAMIC.with(|arena| {
        let mut arena = arena.borrow_mut();
        #[cfg(feature = "app-world")]
        let live = arena.owners.has_live();
        #[cfg(not(feature = "app-world"))]
        let live = arena.owners.iter().any(|o| o.is_some());
        if live {
            return -1;
        }
        arena.owners = Owners::new();
        arena.obstacles = None;
        arena.configured = false;
        0
    })
}

impl Dynamic {
    fn prepare_single(&mut self, time: f64, paired: u32) -> i32 {
        if paired > 1 {
            return -1;
        }
        let position = [self.query[0], self.query[1], self.query[2]];
        prepare_actor_with_bounds(self, super::kart::uint(time), paired, &position, None) as i32
    }

    fn throttle_single(&mut self, time: f64, paired: u32) -> i32 {
        if paired > 1 {
            return -1;
        }
        throttle_actor(&self.obstacle, time, paired, &self.query[..3]) as i32
    }

    fn update_single(&mut self, time: f64) -> i32 {
        update_geometry_with_reader(
            self,
            1,
            super::kart::uint(time - self.obstacle[obstacle_word::GEOMETRY_TIME]),
            0,
            false,
            |_, _| None,
        );
        finish_actor(self, time);
        0
    }

    fn seed(&mut self) -> i32 {
        for i in 0..self.ready.len() {
            for j in 0..9 {
                self.previous[i * 9 + j] = f(self.geometry[i * 18 + j]);
            }
        }
        0
    }

    fn update(&mut self, mode: u32, elapsed: u32, rebase: u32) -> i32 {
        if mode > 1 {
            return -1;
        }
        update_geometry_with_reader(self, mode, elapsed, rebase, false, |_, _| None);
        0
    }

    fn wire_ray(&mut self, walls: u32, latest_tie: u32) -> i32 {
        let (best, nearest) = self.select_ray(
            v(&self.query, 0),
            v(&self.query, 3),
            walls != 0,
            latest_tie != 0,
        );
        self.query[6] = nearest;
        best
    }

    fn wire_obb(&mut self) -> u32 {
        let box_values: [f64; 15] = self.query[..15].try_into().unwrap();
        let count = self.collect_contacts(&box_values);
        count as u32
    }

    fn contact_center(&mut self, id: u32) -> i32 {
        let i = id as usize;
        if i >= self.ready.len() {
            return -1;
        }
        let center = triangle_center(&self.geometry[i * 18..i * 18 + 18]);
        self.query[0..3].copy_from_slice(&center);
        0
    }

    fn mark_ready(&mut self, id: u32) -> i32 {
        if id as usize >= self.ready.len() {
            return -1;
        }
        self.ready[id as usize] = true;
        0
    }

    fn set_active(&mut self, count: u32) -> i32 {
        if count as usize > self.ready.len() {
            return -1;
        }
        self.active = count as usize;
        0
    }

    #[cfg(feature = "app-world")]
    fn exchange(
        &mut self,
        kind: u32,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> crate::app_runtime::Result<Vec<f64>> {
        self.access_buffer(
            kind,
            &crate::app_runtime::BufferExchange {
                offset,
                count,
                input,
            },
        )
    }

    #[cfg(feature = "app-world")]
    fn access_buffer<A: crate::app_runtime::BufferAccess>(
        &mut self,
        kind: u32,
        access: &A,
    ) -> crate::app_runtime::Result<A::Output> {
        match kind {
            0 => access.access(&mut self.source),
            1 => access.access(&mut self.geometry),
            2 => access.access(&mut self.query),
            3 => access.access(&mut self.ids),
            4 => access.access(&mut self.obstacle),
            5 => access.access(&mut self.matrix_ids),
            6 => access.access(&mut self.changes),
            7 => access.access(&mut self.properties),
            _ => Err("Unknown dynamic buffer"),
        }
    }
    #[cfg(feature = "app-world")]
    fn native_ray(
        &mut self,
        origin: V,
        direction: V,
    ) -> crate::app_runtime::Result<Option<(usize, f64, V)>> {
        self.query[..3].copy_from_slice(&origin);
        self.query[3..6].copy_from_slice(&direction);
        let (id, fraction) = self.select_ray(origin, direction, false, true);
        self.query[6] = fraction;
        Ok(if id < 0 {
            None
        } else {
            Some((
                id as usize,
                fraction,
                v(&self.geometry, id as usize * 18 + 9),
            ))
        })
    }
    #[cfg(feature = "app-world")]
    fn native_contacts(
        &mut self,
        query: &[f64; 15],
    ) -> crate::app_runtime::Result<Vec<NativeContact>> {
        self.query[..15].copy_from_slice(query);
        let count = self.collect_contacts(query);
        Ok((0..count)
            .map(|i| {
                let offset = self.ids[i] as usize * 18;
                NativeContact {
                    normal: v(&self.geometry, offset + 9),
                    velocity: v(&self.geometry, offset + 12),
                }
            })
            .collect())
    }
    fn contact_records(
        &mut self,
        box_values: &[f64],
        output: &mut [[f64; 8]],
    ) -> Result<usize, i32> {
        if !box_values[..15]
            .iter()
            .all(|x| x.is_finite() && x.abs() <= 1_000_000.)
            || box_values[12..15].iter().any(|x| *x < 0. || *x > 1024.)
        {
            return Err(-2);
        }
        let count = self.collect_contacts(box_values);
        if count > output.len() {
            return Err(-22);
        }
        for (i, record) in output.iter_mut().take(count).enumerate() {
            let id = self.ids[i] as usize;
            let triangle = &self.geometry[id * 18..id * 18 + 18];
            record[..3].copy_from_slice(&triangle[9..12]);
            record[3..6].copy_from_slice(&triangle[12..15]);
            record[6..8].copy_from_slice(&self.properties[id * 2..id * 2 + 2]);
        }
        Ok(count)
    }
    fn normals(&mut self, box_values: &[f64], output: &mut [V]) -> Result<usize, i32> {
        let count = self.collect_contacts(box_values);
        if count > output.len() {
            return Err(-22);
        }
        for (i, normal) in output.iter_mut().take(count).enumerate() {
            *normal = v(&self.geometry, self.ids[i] as usize * 18 + 9);
        }
        Ok(count)
    }
    fn simulation_ray(
        &self,
        origin: V,
        direction: V,
        walls: bool,
        latest_tie: bool,
    ) -> Option<(usize, f64, V, V)> {
        let (id, fraction) = self.select_ray(origin, direction, walls, latest_tie);
        if id < 0 {
            None
        } else {
            let t = &self.geometry[id as usize * 18..id as usize * 18 + 18];
            Some((id as usize, fraction, v(t, 9), v(t, 12)))
        }
    }
    fn select_ray(&self, origin: V, direction: V, walls: bool, latest_tie: bool) -> (i32, f64) {
        let mut best = -1;
        let mut nearest = f64::INFINITY;
        for i in 0..self.active {
            let t = &self.geometry[i * 18..i * 18 + 18];
            if !walls && t[10].abs() < 0.6499999761581421 {
                continue;
            }
            if let Some(fraction) = ray(t, origin, direction) {
                if fraction < nearest || latest_tie && fraction == nearest {
                    nearest = fraction;
                    best = i as i32;
                }
            }
        }
        (best, nearest)
    }
    fn collect_contacts(&mut self, box_values: &[f64]) -> usize {
        self.count = 0;
        for i in 0..self.active {
            if intersects(&self.geometry[i * 18..i * 18 + 18], box_values) {
                self.ids[self.count] = i as u32;
                self.count += 1;
            }
        }
        self.count
    }
}

#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(super) fn simulation_normals(
    handle: u32,
    box_values: &[f64],
    output: &mut [V],
) -> Result<usize, i32> {
    with_dynamic(handle, Err(-21), |d| d.normals(box_values, output))
}

#[cfg(feature = "app-world")]
pub(crate) fn reset_in_world(world: &mut bevy_ecs::world::World) {
    let cell = super::OwnerCell::in_world(world, empty_arena);
    let mut arena = cell.borrow_mut_in_world();
    arena.owners.release_in_world(world);
    *arena = empty_arena();
}
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_access_buffer<A: crate::app_runtime::BufferAccess>(
    domain: u32,
    kind: u32,
    id: u32,
    access: &A,
) -> crate::app_runtime::Result<A::Output> {
    if domain == 7 {
        return DYNAMIC.with(|cell| access.access(&mut cell.borrow_mut().capacities));
    }
    if domain == 6 {
        return DYNAMIC.with(|cell| {
            let a = cell.borrow();
            let owner = a.obstacles.as_ref().ok_or("Coordinator not configured")?;
            owner.with_mut(|w| w.access_buffer(kind, access))
        });
    }
    with_dynamic(id, Err("Stale dynamic owner"), |d| {
        d.access_buffer(kind, access)
    })
}

#[cfg(feature = "app-world")]
impl ObstacleWorld {
    fn access_buffer<A: crate::app_runtime::BufferAccess>(
        &mut self,
        kind: u32,
        access: &A,
    ) -> crate::app_runtime::Result<A::Output> {
        match kind {
            0 => access.access(&mut self.io),
            1 => access.access(&mut self.pending),
            2 => access.access(&mut self.properties),
            _ => Err("Unknown coordinator buffer"),
        }
    }
}

#[cfg(feature = "app-world")]
pub(crate) fn access_buffer_in_world<A: crate::app_runtime::BufferAccess>(
    world: &mut bevy_ecs::world::World,
    domain: u32,
    kind: u32,
    id: u32,
    access: &A,
) -> crate::app_runtime::Result<A::Output> {
    let cell = super::OwnerCell::in_world(world, empty_arena);
    let mut arena = cell.borrow_mut_in_world();
    match domain {
        5 => arena
            .owners
            .with_mut_in(world, id as usize, Err("Stale dynamic owner"), |d| {
                d.access_buffer(kind, access)
            }),
        6 => arena
            .obstacles
            .as_ref()
            .ok_or("Coordinator not configured")?
            .with_mut_in(world, |state| state.access_buffer(kind, access)),
        7 => access.access(&mut arena.capacities),
        _ => Err("Unknown dynamic buffer domain"),
    }
}

#[cfg(feature = "app-world")]
pub(crate) fn command_in_world(world: &mut bevy_ecs::world::World, op: u32, args: &[f64]) -> f64 {
    let cell = super::OwnerCell::in_world(world, empty_arena);
    let mut arena = cell.borrow_mut_in_world();
    let word = |at: usize| args[at] as u32;
    if op == 9 {
        return f64::from(arena.owners.stat_in(world, word(0)));
    }
    if op == 11 {
        return f64::from(arena.owners.with_mut_in(
            world,
            word(0) as usize,
            u32::MAX,
            Dynamic::wire_obb,
        ));
    }
    let status = match op {
        5 => {
            let (scene, node, convert) = (word(1), word(2), word(3));
            let binding = if scene == u32::MAX {
                None
            } else if convert <= 1
                && super::scene::app_world::client_matrix(world, scene, node).is_some()
            {
                Some((scene, node, convert != 0))
            } else {
                return -1.;
            };
            arena.owners.with_mut_in(world, word(0) as usize, -1, |d| {
                d.scene = binding;
                0
            })
        }
        6 => {
            let Some(counts) = arena.allocation_counts(word(0)) else {
                return -1.;
            };
            arena.owners = Owners::install(world, allocate_rows(counts));
            arena.configured = true;
            0
        }
        8 => {
            if arena.owners.despawn_in(world, word(0) as usize) {
                0
            } else {
                -1
            }
        }
        16 => {
            if arena.owners.has_live() {
                return -1.;
            }
            arena.owners.release_in_world(world);
            arena.owners = Owners::new();
            arena.obstacles = None;
            arena.configured = false;
            0
        }
        29 => {
            let (snapshot, first, count) = (word(0) as usize, word(1) as usize, word(2) as usize);
            let Some(state) = arena.snapshot_state(snapshot, first, count, |id| {
                arena.owners.capacity_in(world, id)
            }) else {
                return -1.;
            };
            let Ok(owner) = arena
                .owners
                .configure_actors_in(world, snapshot, first, count, state)
            else {
                return -1.;
            };
            arena.obstacles = Some(owner);
            0
        }
        28 | 30..=32 => {
            if arena.obstacles.is_none() {
                return -1.;
            }
            match op {
                28 => arena.owners.commit_in(world),
                30 => arena.owners.pair_in(world),
                31 => arena.owners.prepare_in(world, word(0), word(1)),
                32 => arena.owners.update_in(world, word(0)),
                _ => unreachable!(),
            }
        }
        _ => arena.owners.with_mut_in(
            world,
            word(0) as usize,
            if op == 12 { -2 } else { -1 },
            |d| match op {
                4 => d.set_active(word(1)),
                7 => d.contact_center(word(1)),
                12 => d.wire_ray(word(1), word(2)),
                13 => d.mark_ready(word(1)),
                14 => d.seed(),
                15 => d.update(word(1), word(2), word(3)),
                64 => d.prepare_single(args[1], word(2)),
                65 => d.throttle_single(args[1], word(2)),
                66 => d.update_single(args[1]),
                _ => unreachable!(),
            },
        ),
    };
    f64::from(status)
}

#[cfg(feature = "app-world")]
pub(crate) fn prepare_in_world(world: &mut bevy_ecs::world::World) {
    super::OwnerCell::in_world(world, empty_arena);
}
#[cfg(feature = "app-world")]
pub(crate) fn root_count(world: &bevy_ecs::world::World) -> u32 {
    u32::from(super::OwnerCell::<Arena>::registered(world))
}
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_root_records() -> u32 {
    DYNAMIC.with(|cell| cell.records())
}

#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_obstacle_position(position: [f64; 3]) -> crate::app_runtime::Result<()> {
    DYNAMIC.with(|cell| {
        let a = cell.borrow();
        let owner = a.obstacles.as_ref().ok_or("Coordinator not configured")?;
        owner.with_mut(|w| w.set_position(position));
        Ok(())
    })
}
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_obstacle_bounds(handle: u32) -> crate::app_runtime::Result<(f64, [f64; 3])> {
    with_dynamic(handle, Err("Stale dynamic owner"), |d| {
        Ok((
            d.obstacle[obstacle_word::RADIUS],
            v(&d.obstacle, obstacle_word::POSITION_X),
        ))
    })
}

#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_update_road(handle: u32, elapsed: u32, rebase: bool) -> Result<(), &'static str> {
    if DYNAMIC.with(|arena| {
        arena
            .borrow_mut()
            .owners
            .update_road(handle as usize, elapsed, rebase)
    }) < 0
    {
        Err("Native moving road scene source rejected")
    } else {
        Ok(())
    }
}
