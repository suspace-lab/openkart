//! Scene ABI2 with world ABI1: monotonic identities, bounded live storage, no imports.
pub(crate) mod math;
pub(crate) mod prs;
use math::{Bounds, IDENTITY, M};
#[cfg(feature = "app-world")]
pub(crate) mod app_world;
#[cfg(feature = "app-world")]
pub(crate) mod native;
// Legacy scene command IO. Keep the packed word positions at the boundary.
mod io_word {
    use std::ops::Range;

    pub(super) const WORDS: usize = 96;
    pub(super) const TIME: usize = 0;
    pub(super) const FORCE_HIERARCHY: usize = 1;
    pub(super) const BILLBOARD_CAMERA_AVAILABLE: usize = 2;
    pub(super) const CULL_CAMERA: usize = 3;
    pub(super) const OCCLUSION: usize = 4;
    pub(super) const USE_NODE_TIME: usize = 5;
    pub(super) const CLIENT_PARENT: Range<usize> = 8..24;
    pub(super) const GRAPHICS_PARENT: Range<usize> = 24..40;
    pub(super) const CAMERA_WORLD: Range<usize> = 52..68;
    pub(super) const VERTICAL: usize = 68;
    pub(super) const ASPECT: usize = 69;
    pub(super) const NEAR: usize = 70;
    pub(super) const FAR: usize = 71;
    #[cfg(feature = "app-world")]
    pub(super) const FRUSTUM: Range<usize> = VERTICAL..FAR + 1;
    pub(super) const EYE: Range<usize> = 72..75;
    pub(super) const DIRTY_COUNT: usize = 75;
    pub(super) const CALLBACK_NODE: usize = 76;
    pub(super) const SAMPLE_NODE: usize = 77;
    pub(super) const ASSIGN_COUNT: usize = 78;
    pub(super) const EVENT_COUNT: usize = 79;
    pub(super) const BILLBOARD_REQUEST: Range<usize> = 80..83;
    pub(super) const BILLBOARD_COS: usize = 83;
    pub(super) const BILLBOARD_SIN: usize = 84;
    #[cfg(feature = "app-world")]
    pub(super) const BILLBOARD_TRIG: Range<usize> = BILLBOARD_COS..BILLBOARD_SIN + 1;

    pub(super) fn billboard_axis(axis: usize) -> Range<usize> {
        let start = GRAPHICS_PARENT.end + axis * 3;
        start..start + 3
    }
}

const META: usize = 12;
// The signed ABI returns negative failure codes. Identities never wrap or reuse.
const MAX_SCENE_HANDLE: u32 = i32::MAX as u32;
// B01 alone owns 164 independent stay/eaten pairs; driving and effect views
// share this arena. Keep a finite live budget covering these admitted owners.
pub(crate) const MAX_LIVE_SCENES: usize = 1024;
const MAX_SCENE_PAYLOAD: usize = 128 * 1024 * 1024;
// Conservative owned core payload charge. ECS/GPU/platform allocations retain
// their own budgets; this is not a process-memory limit.
fn payload_charge(n: usize, e: usize, p: usize, k: usize, b: usize) -> Option<usize> {
    [
        n.checked_mul(1536)?,
        e.checked_mul(4)?,
        p.checked_mul(512)?,
        k.checked_mul(48)?,
        b.checked_mul(512)?,
    ]
    .into_iter()
    .try_fold(4096usize, |total, value| total.checked_add(value))
}

#[derive(Clone)]
struct Scene {
    #[cfg(feature = "app-world")]
    pose_overrides: std::collections::BTreeMap<usize, (u32, native::ScenePose)>,
    #[cfg(feature = "app-world")]
    trail_bend: Option<(Vec<usize>, Vec<[f64; 3]>)>,
    n: usize,
    payload_bytes: usize,
    meta: Vec<i32>,
    children: Vec<i32>,
    flags: Vec<u8>,
    input: Vec<f64>,
    serialized: Vec<f64>,
    local: Vec<f64>,
    client: Vec<f64>,
    inverse: Vec<f64>,
    graphics: Vec<f64>,
    #[cfg(feature = "app-world")]
    graphics_revisions: Vec<u64>,
    // Only the typed owner controls writes. Legacy raw pointers cannot
    // participate in this proof, even for a seemingly immutable node.
    #[cfg(feature = "app-world")]
    fixed_chain: Vec<bool>,
    // Clones share this identity only while their authored hierarchy,
    // serialized matrices, input rows, controllers and keys remain identical.
    #[cfg(feature = "app-world")]
    template: std::sync::Arc<()>,
    #[cfg(feature = "app-world")]
    published_full: bool,
    // Controller-free locals stay valid even under an animated parent.
    #[cfg(all(feature = "app-world", target_arch = "x86_64"))]
    serialized_locals_ready: bool,
    #[cfg(feature = "app-world")]
    leaf_bounds_current: Vec<bool>,
    culling: Vec<f64>,
    bounds: Vec<f64>,
    visible: Vec<u8>,
    states: Vec<f64>,
    prs: Vec<f64>,
    // u32 time/f32 values are uploaded directly; no temporary wide key arena.
    keys: prs::Keys,
    #[cfg(feature = "app-world")]
    prs_plan: prs::Plan,
    black: Vec<f64>,
    io: [f64; io_word::WORDS],
    dirty: Vec<u32>,
    assign: Vec<u32>,
    events: Vec<u32>,
    reached: Vec<bool>,
    changed: Vec<bool>,
    descend: Vec<bool>,
    classes: Vec<i32>,
    occluded: Vec<bool>,
    caches: Vec<M>,
    cached: Vec<bool>,
    volumes: Vec<([math::Plane; 5], usize)>,
    planes: [math::Plane; 6],
    hierarchy_cursor: Option<usize>,
    prepared: Option<(usize, M, M)>,
    cursor: usize,
    phase: u8,
    busy: bool,
    assign_count: usize,
    event_count: usize,
}
/// One instance's authoritative ordered SoA. The Box preserves all legacy
/// scene_ptr addresses when the owning ECS entity changes archetype.
#[cfg_attr(feature = "bevy-ecs", derive(bevy_ecs::prelude::Component))]
#[derive(Clone)]
pub struct SceneColumns {
    scene: Box<Scene>,
}
// Deferred optimization (scene-component-columns): the actual component owns its SoA
// directly; no Arc/RwLock row or per-node metadata entity remains. Keep one Box
// for compatibility scene_ptr aliases, monotonic handles, and ordered arithmetic.
// Packing/moving the inline IO or recycling identities needs alias/lifecycle proof;
// gain not yet measured. Direct ECS phases use instance(). The checked compatibility
// scope is compiled only in validation fixtures.
#[cfg(feature = "bevy-ecs")]
#[derive(Clone, Copy)]
struct SceneSlot {
    entity: bevy_ecs::entity::Entity,
    payload_bytes: usize,
}

/// Only external identity/legacy selection and allocation budgets live here.
/// Numerical state belongs to each SceneColumns component, never this index.
#[cfg_attr(feature = "bevy-ecs", derive(bevy_ecs::prelude::Resource))]
pub struct SceneIndex {
    live: usize,
    payload_bytes: usize,
    #[cfg(feature = "bevy-ecs")]
    slots: std::collections::BTreeMap<u32, SceneSlot>,
    #[cfg(not(feature = "bevy-ecs"))]
    slots: std::collections::BTreeMap<u32, SceneColumns>,
    selected: usize,
    next_handle: u32,
}
impl Default for SceneIndex {
    fn default() -> Self {
        Self {
            live: 0,
            payload_bytes: 0,
            slots: Default::default(),
            selected: usize::MAX,
            next_handle: 0,
        }
    }
}
impl SceneIndex {
    #[cfg(feature = "app-world")]
    pub(crate) fn bindings(&self) -> impl Iterator<Item = (u32, bevy_ecs::entity::Entity)> + '_ {
        self.slots.iter().map(|(&id, slot)| (id, slot.entity))
    }
    fn admits(&self, payload_bytes: usize, create: bool) -> bool {
        self.next_handle <= MAX_SCENE_HANDLE
            && self.live < MAX_LIVE_SCENES
            && self
                .payload_bytes
                .checked_add(payload_bytes)
                .is_some_and(|bytes| bytes <= MAX_SCENE_PAYLOAD)
            && (create || !self.slots.contains_key(&(self.selected as u32)))
    }

    #[cfg(feature = "bevy-ecs")]
    pub fn entity(&self, handle: u32) -> Option<bevy_ecs::entity::Entity> {
        self.slots.get(&handle).map(|slot| slot.entity)
    }
}
#[cfg(not(feature = "bevy-ecs"))]
thread_local! {static SCENE:std::cell::RefCell<SceneIndex>=std::cell::RefCell::new(SceneIndex::default());}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
fn with_index<R>(run: impl FnOnce(&mut SceneIndex) -> R) -> R {
    #[cfg(feature = "bevy-ecs")]
    {
        super::ecs_storage::with_world(|world| {
            world.init_resource::<SceneIndex>();
            run(&mut world.resource_mut::<SceneIndex>())
        })
    }
    #[cfg(not(feature = "bevy-ecs"))]
    {
        SCENE.with(|cell| run(&mut cell.borrow_mut()))
    }
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
fn with_scene_at<R>(handle: u32, invalid: R, run: impl FnOnce(&mut Scene) -> R) -> R {
    #[cfg(feature = "bevy-ecs")]
    {
        super::ecs_storage::with_world(|world| {
            let Some(entity) = world
                .get_resource::<SceneIndex>()
                .and_then(|index| index.entity(handle))
            else {
                return invalid;
            };
            match world.get_mut::<SceneColumns>(entity) {
                Some(mut columns) => run(&mut columns.scene),
                None => invalid,
            }
        })
    }
    #[cfg(not(feature = "bevy-ecs"))]
    {
        SCENE.with(|cell| match cell.borrow_mut().slots.get_mut(&handle) {
            Some(columns) => run(&mut columns.scene),
            None => invalid,
        })
    }
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
fn with_scene<R>(invalid: R, f: impl FnOnce(&mut Scene) -> R) -> R {
    let handle = with_index(|index| index.selected);
    if handle > u32::MAX as usize {
        return invalid;
    }
    with_scene_at(handle as u32, invalid, f)
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
fn install_scene(scene: Box<Scene>) -> u32 {
    #[cfg(feature = "bevy-ecs")]
    {
        super::ecs_storage::with_world(|world| install_scene_in(world, scene))
    }
    #[cfg(not(feature = "bevy-ecs"))]
    {
        with_index(|index| {
            let payload_bytes = scene.payload_bytes;
            let handle = index.next_handle;
            index.next_handle += 1;
            index.slots.insert(handle, SceneColumns { scene });
            index.live += 1;
            index.payload_bytes += payload_bytes;
            index.selected = handle as usize;
            handle
        })
    }
}
#[cfg(feature = "bevy-ecs")]
fn install_scene_in(world: &mut bevy_ecs::world::World, scene: Box<Scene>) -> u32 {
    let payload_bytes = scene.payload_bytes;
    let entity = world.spawn(SceneColumns { scene }).id();
    let mut index = world.resource_mut::<SceneIndex>();
    let handle = index.next_handle;
    index.next_handle += 1;
    index.slots.insert(
        handle,
        SceneSlot {
            entity,
            payload_bytes,
        },
    );
    index.live += 1;
    index.payload_bytes += payload_bytes;
    index.selected = handle as usize;
    handle
}
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn world_abi_version() -> u32 {
    1
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn scene_select(handle: u32) -> i32 {
    if !with_scene_at(handle, false, |_| true) {
        return -1;
    }
    with_index(|index| index.selected = handle as usize);
    0
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn scene_create(
    nodes: u32,
    children: u32,
    controllers: u32,
    keys: u32,
    planes: u32,
    compact: u32,
) -> i32 {
    if compact > 1 {
        return -1;
    }
    configure(
        nodes,
        children,
        controllers,
        keys,
        planes,
        compact != 0,
        true,
    )
}
// Read within Rust; matrix and bounds data never round-trip through external views.
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(crate) fn client_matrix(handle: u32, node: u32) -> Option<M> {
    with_scene_at(handle, None, |s| {
        let node = s.node_index(node as usize)?;
        let mut m = IDENTITY;
        m.copy_from_slice(&s.client[node * 16..][..16]);
        Some(m)
    })
}
#[cfg(any(not(feature = "app-world"), test))]
pub(crate) fn client_bounds(handle: u32, node: u32, convert: bool) -> Option<[f64; 7]> {
    with_scene_at(handle, None, |s| {
        let node = s.node_index(node as usize)?;
        let b = &s.bounds[node * 7..][..7];
        if b[0] == 0.0 {
            return None;
        }
        let mut out = [0.0; 7];
        out.copy_from_slice(b);
        if b[0] == 1.0 && convert {
            out = [b[0], b[1], -b[6], b[2], b[4], -b[3], b[5]];
        }
        Some(out)
    })
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn scene_abi_version() -> u32 {
    super::prepare_ecs_domains();
    2
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn scene_configure(
    nodes: u32,
    children: u32,
    controllers: u32,
    keys: u32,
    planes: u32,
) -> i32 {
    configure(nodes, children, controllers, keys, planes, false, false)
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn scene_configure_compact(
    nodes: u32,
    children: u32,
    controllers: u32,
    keys: u32,
    planes: u32,
) -> i32 {
    configure(nodes, children, controllers, keys, planes, true, false)
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
fn configure(
    nodes: u32,
    children: u32,
    controllers: u32,
    keys: u32,
    planes: u32,
    compact: bool,
    create: bool,
) -> i32 {
    let counts = [nodes, children, controllers, keys, planes];
    let Some(slot) = allocate_scene(counts, compact, |bytes| {
        with_index(|index| index.admits(bytes, create))
    }) else {
        return -1;
    };
    let id = install_scene(slot);
    if create {
        id as i32
    } else {
        0
    }
}
fn allocate_scene(
    [nodes, children, controllers, keys, planes]: [u32; 5],
    compact: bool,
    admits: impl FnOnce(usize) -> bool,
) -> Option<Box<Scene>> {
    let (n, e, p, k, b) = (
        nodes as usize,
        children as usize,
        controllers as usize,
        keys as usize,
        planes as usize,
    );
    if n == 0 || n > 65536 || e > 131072 || p > 65536 || k > 1048576 || b > 4096 {
        return None;
    }
    let payload_bytes = payload_charge(n, e, p, k, b)?;
    if !admits(payload_bytes) {
        return None;
    }
    let meta = vec![0; n * META];
    Some(Box::new(Scene {
        n,
        payload_bytes,
        meta,
        children: vec![0; e],
        flags: vec![0; n * 8],
        input: vec![0.; n * 32],
        serialized: vec![0.; n * 16],
        local: vec![0.; n * 16],
        client: vec![0.; n * 16],
        inverse: vec![0.; n * 16],
        graphics: vec![0.; n * 16],
        #[cfg(feature = "app-world")]
        graphics_revisions: vec![0; n],
        #[cfg(feature = "app-world")]
        fixed_chain: vec![false; n],
        #[cfg(feature = "app-world")]
        template: std::sync::Arc::new(()),
        #[cfg(feature = "app-world")]
        published_full: false,
        #[cfg(all(feature = "app-world", target_arch = "x86_64"))]
        serialized_locals_ready: false,
        #[cfg(feature = "app-world")]
        leaf_bounds_current: vec![false; n],
        culling: vec![0.; n * 16],
        bounds: vec![0.; n * 7],
        visible: vec![1; n],
        states: vec![0.; n * 10],
        prs: vec![0.; p * 32],
        keys: prs::Keys::new(k, compact),
        #[cfg(feature = "app-world")]
        prs_plan: prs::Plan::default(),
        black: vec![0.; b * 19],
        io: [0.; io_word::WORDS],
        dirty: vec![0; n],
        assign: vec![0; n],
        events: vec![0; n * 2],
        reached: vec![false; n],
        changed: vec![false; n],
        descend: vec![false; n],
        classes: vec![0; n],
        occluded: vec![false; n],
        caches: vec![IDENTITY; p],
        cached: vec![false; p],
        volumes: vec![([[0.; 4]; 5], 0); b],
        planes: [[0.; 4]; 6],
        hierarchy_cursor: None,
        #[cfg(feature = "app-world")]
        trail_bend: None,
        #[cfg(feature = "app-world")]
        pose_overrides: Default::default(),
        prepared: None,
        cursor: 0,
        phase: 0,
        busy: false,
        assign_count: 0,
        event_count: 0,
    }))
}
#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn scene_ptr(kind: u32) -> usize {
    with_scene(0, |s| match kind {
        0 => s.meta.as_ptr() as usize,
        1 => s.children.as_ptr() as usize,
        2 => s.flags.as_ptr() as usize,
        3 => s.input.as_ptr() as usize,
        4 => s.serialized.as_ptr() as usize,
        5 => s.local.as_ptr() as usize,
        6 => s.client.as_ptr() as usize,
        7 => s.inverse.as_ptr() as usize,
        8 => s.graphics.as_ptr() as usize,
        9 => s.culling.as_ptr() as usize,
        10 => s.bounds.as_ptr() as usize,
        11 => s.visible.as_ptr() as usize,
        12 => s.states.as_ptr() as usize,
        13 => s.prs.as_ptr() as usize,
        14 => s.keys.ptr(),
        15 => s.black.as_ptr() as usize,
        16 => s.io.as_ptr() as usize,
        17 => s.dirty.as_ptr() as usize,
        18 => s.assign.as_ptr() as usize,
        19 => s.events.as_ptr() as usize,
        _ => 0,
    })
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn scene_seal() -> i32 {
    with_scene(-1, seal)
}
fn seal(s: &mut Scene) -> i32 {
    s.changed.fill(false);
    for i in 0..s.n {
        let (parent, start, end, controller) = (s.m(i, 0), s.m(i, 1), s.m(i, 2), s.m(i, 3));
        if parent < -1
            || parent >= i as i32
            || start < 0
            || end < start
            || end as usize > s.children.len()
            || controller < -1
            || controller >= s.cached.len() as i32
        {
            return -2;
        }
        for cursor in start as usize..end as usize {
            let child = s.children[cursor];
            if child <= i as i32
                || child as usize >= s.n
                || s.m(child as usize, 0) != i as i32
                || s.changed[child as usize]
            {
                return -2;
            }
            s.changed[child as usize] = true;
        }
    }
    for i in 0..s.n {
        if (s.m(i, 0) >= 0) != s.changed[i] {
            return -2;
        }
    }
    let mut expected = 0;
    for root in 0..s.n {
        if s.m(root, 0) >= 0 {
            continue;
        }
        let mut depth = 1;
        s.assign[0] = root as u32;
        while depth > 0 {
            depth -= 1;
            let node = s.assign[depth] as usize;
            if node != expected {
                return -2;
            }
            expected += 1;
            let start = s.m(node, 1) as usize;
            let end = s.m(node, 2) as usize;
            for child in (start..end).rev() {
                if depth >= s.n {
                    return -2;
                }
                s.assign[depth] = s.children[child] as u32;
                depth += 1;
            }
        }
    }
    for p in s.prs.as_chunks::<32>().0 {
        for at in [3, 8, 13, 18, 21, 24] {
            if p[at] < 0. || at >= 18 && p[8] != 3. {
                continue;
            }
            if at == 8 && p[8] == 3. {
                continue;
            }
            let (first, count) = (p[at + 1], p[at + 2]);
            if !first.is_finite()
                || !count.is_finite()
                || first < 0.
                || count < 1.
                || first.fract() != 0.
                || count.fract() != 0.
                || first + count > s.keys.len() as f64
            {
                return -3;
            }
        }
    }
    #[cfg(feature = "app-world")]
    {
        s.prs_plan = prs::Plan::build(&s.prs, &s.keys);
    }
    0
}
impl Scene {
    // Node components share the original parent column, so public ABI alias
    // writes are consumed directly without command-time copies or revisions.
    fn node_index(&self, node: usize) -> Option<usize> {
        (node < self.n).then_some(node)
    }
    fn m(&self, id: usize, field: usize) -> i32 {
        self.meta[field * self.n + id]
    }
    fn matrix(data: &[f64], id: usize) -> M {
        data[id * 16..id * 16 + 16].try_into().unwrap()
    }
    fn bounds_at(&self, id: usize) -> Bounds {
        self.bounds[id * 7..id * 7 + 7].try_into().unwrap()
    }
    fn parent_matrix(&self, id: usize, client: bool) -> M {
        let parent = self.m(id, 0);
        if parent < 0 {
            self.io[if client {
                io_word::CLIENT_PARENT
            } else {
                io_word::GRAPHICS_PARENT
            }]
            .try_into()
            .unwrap()
        } else {
            Self::matrix(
                if client { &self.client } else { &self.graphics },
                parent as usize,
            )
        }
    }
    #[inline]
    fn controller_local(
        &mut self,
        id: usize,
        controller: usize,
        time: f64,
        independent: bool,
    ) -> Result<M, i32> {
        let at = controller * 32;
        let complete = !independent
            && self.prs[at + 3] >= 0.
            && self.prs[at + 8] >= 0.
            && self.prs[at + 13] >= 0.;
        if complete && self.cached[controller] {
            Ok(self.caches[controller])
        } else {
            #[cfg(feature = "app-world")]
            let samples = self.prs_plan.samples(controller);
            #[cfg(not(feature = "app-world"))]
            let samples = prs::Samples::default();
            let matrix = prs::evaluate_cached(
                &self.prs[at..at + 32],
                &self.keys,
                &mut self.states[id * 10..id * 10 + 10],
                prs::word(time),
                &self.input[id * 32..id * 32 + 15],
                samples,
            )?;
            if complete {
                self.caches[controller] = matrix;
                self.cached[controller] = true;
            }
            Ok(matrix)
        }
    }

    // A full forced walk visits every node in parent-first order. Keep the
    // paired products in one AVX loop, including children with a constant
    // local pose but moving ancestors. Sample every controller as usual.
    #[cfg(all(feature = "app-world", target_arch = "x86_64"))]
    #[target_feature(enable = "avx")]
    fn full_transforms(&mut self, reuse_locals: bool) -> Result<i32, i32> {
        let time = self.io[io_word::TIME];
        for i in 0..self.n {
            if self.fixed_chain[i] {
                self.mark_published(i);
                continue;
            }
            let controller = self.m(i, 3);
            let at = i * 16;
            let parent = self.m(i, 0);
            // In this parent-first walk changed means that at least one input
            // to the pair of products changed. Publication remains unconditional.
            let same_parent = reuse_locals && (parent < 0 || !self.changed[parent as usize]);
            if controller >= 0 {
                let matrix = self.controller_local(
                    i,
                    controller as usize,
                    time,
                    self.input[i * 32 + 16] != 0.,
                )?;
                if same_parent
                    && matrix
                        .iter()
                        .zip(&self.local[at..at + 16])
                        .all(|(a, b)| a.to_bits() == b.to_bits())
                {
                    self.mark_published(i);
                    continue;
                }
                self.local[at..at + 16].copy_from_slice(&matrix);
            } else {
                if !reuse_locals {
                    self.local[at..at + 16].copy_from_slice(&self.serialized[at..at + 16]);
                }
                self.fixed_chain[i] = parent < 0 || self.fixed_chain[parent as usize];
                if same_parent {
                    self.mark_published(i);
                    continue;
                }
            }
            self.changed[i] = true;
            let client = self.parent_matrix(i, true);
            let graphics = self.parent_matrix(i, false);
            let local = self.local[at..at + 16].try_into().unwrap();
            let (world, projected) = math::transform_pair(&client, &graphics, local);
            self.client[at..at + 16].copy_from_slice(&world);
            self.culling[at..at + 16].copy_from_slice(&graphics);
            self.graphics[at..at + 16].copy_from_slice(&projected);
            self.leaf_bounds_current[i] = false;
            self.mark_published(i);
        }
        self.serialized_locals_ready = true;
        self.published_full = true;
        Ok(0)
    }

    fn update_node(&mut self, id: usize, time: f64, independent: bool) -> Result<bool, i32> {
        let controller = self.m(id, 3);
        #[cfg(feature = "app-world")]
        let override_local = self.pose_overrides.get(&id).map(|(_, pose)| match pose {
            native::ScenePose::Local(matrix) => *matrix,
            native::ScenePose::World(matrix) => {
                math::multiply(math::inverse(self.parent_matrix(id, false)), *matrix)
            }
        });
        #[cfg(not(feature = "app-world"))]
        let override_local: Option<M> = None;
        let mut local = if let Some(matrix) = override_local {
            matrix
        } else if controller < 0 {
            Self::matrix(&self.serialized, id)
        } else {
            self.controller_local(id, controller as usize, time, independent)?
        };
        #[cfg(feature = "app-world")]
        if let Some((nodes, positions)) = &self.trail_bend {
            if nodes.contains(&id) {
                let depth = local[13];
                for pair in positions.windows(2) {
                    let [newer, older] = pair else { unreachable!() };
                    if newer[1] <= depth && depth < older[1] {
                        let fraction = (depth - newer[1]) / (older[1] - newer[1]);
                        local[12] += newer[0] + (older[0] - newer[0]) * fraction;
                        local[14] += newer[2] + (older[2] - newer[2]) * fraction;
                        break;
                    }
                }
            }
        }
        let parent = self.parent_matrix(id, true);
        #[cfg(target_arch = "x86_64")]
        if self.m(id, 9) == 0
            && self.flags[self.n * 7 + id] == 0
            && std::is_x86_feature_detected!("avx")
        {
            let graphics_parent = self.parent_matrix(id, false);
            // SAFETY: feature detection checks both hardware and OS AVX support.
            let (world, graphics) =
                unsafe { math::transform_pair(&parent, &graphics_parent, &local) };
            self.publish_transforms(id, local, world, graphics_parent, graphics);
            return Ok(true);
        }
        let mut world = math::multiply(parent, local);
        let billboard = self.input[id * 32 + 23];
        if self.m(id, 9) != 0 {
            if self.io[io_word::BILLBOARD_CAMERA_AVAILABLE] == 0. {
                return Err(-5);
            }
            let camera =
                std::array::from_fn(|i| self.io[io_word::billboard_axis(i)].try_into().unwrap());
            if let Some(request) = math::billboard_request(world, billboard, camera) {
                // Keep the existing trigonometric path for sparse billboard
                // angles, where libm implementations can differ by one ULP.
                // Vector and matrix work stays native; any replacement must
                // preserve pathological angles, controls, collision and pixels.
                self.io[io_word::CALLBACK_NODE] = id as f64;
                self.io[io_word::BILLBOARD_REQUEST].copy_from_slice(&request);
                self.prepared = Some((id, local, world));
                return Ok(false);
            }
            world = math::billboard(world, billboard, camera, [0., 0.]);
            local = math::multiply(math::inverse(parent), world);
        }
        self.publish_node(id, local, world);
        Ok(true)
    }
    fn publish_node(&mut self, id: usize, local: M, world: M) {
        if self.flags[self.n * 7 + id] != 0 {
            self.inverse[id * 16..id * 16 + 16].copy_from_slice(&math::inverse(world));
        }
        let parent_world = self.parent_matrix(id, false);
        self.publish_transforms(
            id,
            local,
            world,
            parent_world,
            math::multiply(parent_world, local),
        );
    }

    #[inline]
    fn publish_transforms(&mut self, id: usize, local: M, world: M, parent_world: M, graphics: M) {
        let range = id * 16..id * 16 + 16;
        self.local[range.clone()].copy_from_slice(&local);
        self.client[range.clone()].copy_from_slice(&world);
        self.culling[range.clone()].copy_from_slice(&parent_world);
        self.graphics[range].copy_from_slice(&graphics);
        #[cfg(feature = "app-world")]
        {
            self.leaf_bounds_current[id] = false;
        }
        self.mark_published(id);
    }

    // Even when every matrix word is reusable, consumers must see the same
    // revisions, dirty order, bounds updates and subsequent callbacks.
    fn mark_published(&mut self, id: usize) {
        #[cfg(feature = "app-world")]
        {
            self.graphics_revisions[id] = self.graphics_revisions[id].wrapping_add(1);
        }

        self.flags[self.n + id] = 0;
        self.flags[self.n * 2 + id] = 1;
        let count = self.io[io_word::DIRTY_COUNT] as usize;
        self.dirty[count] = id as u32;
        self.io[io_word::DIRTY_COUNT] += 1.;
    }
    fn hierarchy(&mut self) -> Result<i32, i32> {
        #[cfg(feature = "app-world")]
        {
            self.published_full = false;
        }
        if self.busy || self.hierarchy_cursor.is_some() {
            return Err(-8);
        }
        self.cached.fill(false);
        self.reached.fill(false);
        self.changed.fill(false);
        self.descend.fill(false);
        self.io[io_word::DIRTY_COUNT] = 0.;
        self.prepared = None;
        #[cfg(all(feature = "app-world", target_arch = "x86_64"))]
        {
            let ready = std::mem::take(&mut self.serialized_locals_ready);
            if self.n >= 128
                && self.io[io_word::FORCE_HIERARCHY] != 0.
                && self.io[io_word::USE_NODE_TIME] == 0.
                && self.pose_overrides.is_empty()
                && self.trail_bend.is_none()
                && !self.flags[..self.n].contains(&0)
                && self.flags[7 * self.n..].iter().all(|&v| v == 0)
                && self.meta[9 * self.n..10 * self.n].iter().all(|&v| v == 0)
                && std::is_x86_feature_detected!("avx")
            {
                // SAFETY: feature detection includes OS AVX support.
                return unsafe { self.full_transforms(ready) };
            }
        }
        self.hierarchy_cursor = Some(0);
        self.hierarchy_next()
    }
    fn hierarchy_next(&mut self) -> Result<i32, i32> {
        if self.busy || self.hierarchy_cursor.is_none() {
            return Err(-8);
        }
        if let Some((id, _, world)) = self.prepared.take() {
            let camera =
                std::array::from_fn(|i| self.io[io_word::billboard_axis(i)].try_into().unwrap());
            let world = math::billboard(
                world,
                self.input[id * 32 + 23],
                camera,
                [
                    self.io[io_word::BILLBOARD_COS],
                    self.io[io_word::BILLBOARD_SIN],
                ],
            );
            let local = math::multiply(math::inverse(self.parent_matrix(id, true)), world);
            self.publish_node(id, local, world);
            self.changed[id] = true;
            self.descend[id] = true;
            self.hierarchy_cursor = Some(id + 1);
        }
        while self.hierarchy_cursor.unwrap() < self.n {
            let i = self.hierarchy_cursor.unwrap();
            self.hierarchy_cursor = Some(i + 1);

            let parent = self.m(i, 0);
            if parent >= 0 && !self.descend[parent as usize] {
                continue;
            }
            self.reached[i] = true;
            if self.flags[i] == 0 {
                continue;
            }
            let changed = (if parent < 0 {
                self.io[io_word::FORCE_HIERARCHY] != 0.
            } else {
                self.changed[parent as usize]
            }) || self.flags[self.n + i] != 0
                || self.flags[self.n * 3 + i] != 0 && self.flags[self.n * 5 + i] == 0;
            if changed {
                #[cfg(feature = "app-world")]
                if self.fixed_chain[i] {
                    self.mark_published(i);
                    self.changed[i] = true;
                    self.descend[i] = true;
                    continue;
                }
                let time = if self.io[io_word::USE_NODE_TIME] != 0. {
                    self.input[i * 32 + 15]
                } else {
                    self.io[io_word::TIME]
                };
                if !self.update_node(i, time, self.input[i * 32 + 16] != 0.)? {
                    self.hierarchy_cursor = Some(i);
                    return Ok(3);
                }
                // A forced traversal computes every enabled ancestor before
                // its child. Cache only chains rooted at unchanged parents
                // and containing no controller, billboard, pose or trail.
                #[cfg(feature = "app-world")]
                if self.io[io_word::FORCE_HIERARCHY] != 0.
                    && (parent < 0 || self.fixed_chain[parent as usize])
                    && self.m(i, 3) < 0
                    && self.m(i, 9) == 0
                    && self.trail_bend.is_none()
                    && !self.pose_overrides.contains_key(&i)
                {
                    self.fixed_chain[i] = true;
                }
            }
            self.changed[i] = changed;
            self.descend[i] =
                changed || self.flags[self.n * 4 + i] != 0 && self.flags[self.n * 5 + i] == 0;
        }
        for i in (0..self.n).rev() {
            let p = self.m(i, 0);
            if self.reached[i]
                && p >= 0
                && self.flags[self.n * 2 + i] != 0
                && self.m(p as usize, 6) != 1
            {
                self.flags[self.n * 2 + p as usize] = 1;
            }
        }
        self.hierarchy_cursor = None;
        #[cfg(feature = "app-world")]
        {
            self.published_full = self.io[io_word::DIRTY_COUNT] == self.n as f64
                && self.io[io_word::FORCE_HIERARCHY] != 0.;
        }
        Ok(0)
    }
    fn sample(&mut self, id: usize) -> Result<(), i32> {
        #[cfg(all(feature = "app-world", target_arch = "x86_64"))]
        {
            self.serialized_locals_ready = false;
        }
        #[cfg(feature = "app-world")]
        {
            self.published_full = false;
        }
        #[cfg(feature = "app-world")]
        self.fixed_chain.fill(false);
        if self.busy || self.hierarchy_cursor.is_some() || id >= self.n {
            return Err(-8);
        }
        self.cached.fill(false);
        self.io[io_word::DIRTY_COUNT] = 0.;
        let mut count = 0;
        let mut at = id as i32;
        while at >= 0 {
            self.assign[count] = at as u32;
            count += 1;
            at = self.m(at as usize, 0);
        }
        for index in (0..count).rev() {
            let node = self.assign[index] as usize;
            if self.m(node, 9) != 0 {
                return Err(-5);
            }
            self.update_node(node, self.io[io_word::TIME], false)?;
            self.flags[self.n + node] = 1;
        }
        Ok(())
    }
    fn update_bounds(&mut self) -> Result<(), i32> {
        if !self.flags[self.n * 2..self.n * 3].iter().any(|v| *v != 0) {
            return Ok(());
        }
        self.reached.fill(false);
        self.changed.fill(false);
        for i in 0..self.n {
            let parent = self.m(i, 0);
            if parent >= 0 && !self.reached[parent as usize] {
                continue;
            }
            if self.flags[self.n * 2 + i] == 0 {
                continue;
            }
            self.flags[self.n * 2 + i] = 0;
            if self.m(i, 2) > self.m(i, 1) && self.m(i, 6) != 3 {
                if self.m(i, 6) > 3 {
                    return Err(-6);
                }
                self.reached[i] = true;
                if self.bounds[i * 7] == 0. {
                    self.bounds[i * 7] = 3.;
                }
            } else {
                // The typed fixed-chain path can publish a new revision without
                // writing the matrix. Still propagate changes to every ancestor.
                #[cfg(feature = "app-world")]
                if self.leaf_bounds_current[i] {
                    self.changed[i] = true;
                    continue;
                }
                let bounds = self.input[i * 32 + 17..i * 32 + 23].try_into().unwrap();
                let out = math::transform_bounds(bounds, Self::matrix(&self.graphics, i));
                if out[0] == 1. {
                    self.bounds[i * 7..i * 7 + 7].copy_from_slice(&out);
                } else {
                    self.bounds[i * 7] = out[0];
                }
                #[cfg(feature = "app-world")]
                {
                    self.leaf_bounds_current[i] = true;
                }
                self.changed[i] = true;
            }
        }
        for i in (0..self.n).rev() {
            if !self.reached[i] {
                continue;
            }
            let start = self.m(i, 1) as usize;
            let end = self.m(i, 2) as usize;
            let changed = self.children[start..end]
                .iter()
                .any(|c| self.changed[*c as usize]);
            if self.m(i, 6) != 1 && changed {
                let mut merged = [3., 0., 0., 0., 0., 0., 0.];
                for cursor in start..end {
                    let bounds = self.bounds_at(self.children[cursor] as usize);
                    if bounds[0] == 0. {
                        return Err(-4);
                    }
                    merged = math::merge_bounds(merged, bounds);
                }
                if merged[0] == 1. {
                    self.bounds[i * 7..i * 7 + 7].copy_from_slice(&merged);
                } else {
                    self.bounds[i * 7] = merged[0];
                }
            }
            self.changed[i] = self.m(i, 6) != 1 && changed;
        }
        Ok(())
    }
    fn occlude(&mut self) {
        self.occluded.fill(false);
        if self.io[io_word::OCCLUSION] == 0. || self.volumes.is_empty() {
            return;
        }
        let world = self.io[io_word::GRAPHICS_PARENT].try_into().unwrap();
        let normal = math::normal_matrix(world);
        let eye = self.io[io_word::EYE].try_into().unwrap();
        for (i, volume) in self.volumes.iter_mut().enumerate() {
            *volume = math::black_volume(&self.black[i * 19..i * 19 + 19], world, normal, eye);
        }
        self.reached.fill(false);
        for i in 0..self.n {
            let p = self.m(i, 0);
            if p >= 0 && !self.reached[p as usize] {
                continue;
            }
            let mode = self.m(i, 6);
            if mode == 1 {
                self.reached[i] = true;
                continue;
            }
            if self
                .volumes
                .iter()
                .any(|(planes, count)| math::classify(self.bounds_at(i), &planes[..*count]) == 3)
            {
                self.occluded[i] = true;
                continue;
            }
            if mode != 2 && mode != 3 {
                self.reached[i] = true;
            }
        }
    }
    fn assign_visible(&mut self, id: usize, value: bool) {
        self.visible[id] = u8::from(value);
        self.assign[self.assign_count] = id as u32;
        self.assign_count += 1;
    }
    fn cull_start(&mut self, batch: bool) -> Result<(), i32> {
        if self.busy || self.hierarchy_cursor.is_some() {
            return Err(-8);
        }
        self.update_bounds()?;
        // A batched simulation walk cannot switch camera mid-callback.
        // The resumable ABI still prepares all camera data before yielding.
        if !batch || self.io[io_word::CULL_CAMERA] != 0. {
            self.occlude();
            self.planes = math::camera_planes(
                self.io[io_word::CAMERA_WORLD].try_into().unwrap(),
                self.io[io_word::VERTICAL],
                self.io[io_word::ASPECT],
                self.io[io_word::NEAR],
                self.io[io_word::FAR],
            );
        }
        self.reached.fill(false);
        self.classes.fill(0);
        self.cursor = 0;
        self.phase = 0;
        self.event_count = 0;
        self.busy = true;
        Ok(())
    }
    fn classify_node(&self, id: usize, planes: &[math::Plane], parent: i32) -> Result<i32, i32> {
        if self.flags[self.n * 6 + id] == 1 || parent == 3 {
            return Ok(parent);
        }
        let bounds = self.bounds_at(id);
        if bounds[0] == 0. {
            return Err(-4);
        }
        let mode = self.m(id, 6);
        if self.m(id, 1) == self.m(id, 2) || mode == 0 {
            return Ok(math::classify(bounds, planes));
        }
        if mode == 2 || mode == 3 {
            return Ok(if math::classify(bounds, planes) == 0 {
                0
            } else {
                3
            });
        }
        Ok(parent)
    }
    fn callback(&mut self, id: usize, kind: u32, batch: bool) -> i32 {
        if batch {
            self.events[self.event_count] = id as u32 * 2 + kind - 1;
            self.event_count += 1;
            0
        } else {
            self.io[io_word::CALLBACK_NODE] = id as f64;
            kind as i32
        }
    }
    fn cull_next(&mut self, batch: bool) -> Result<i32, i32> {
        if !self.busy {
            return Err(-8);
        }
        self.assign_count = 0;
        let camera = self.io[io_word::CULL_CAMERA] != 0.;
        if batch && !camera && self.cursor == 0 && self.phase == 0 {
            for i in 0..self.n {
                let parent = self.m(i, 0);
                // classes starts cleared, so an unreached parent is also zero.
                if parent >= 0 && self.classes[parent as usize] == 0 {
                    continue;
                }
                self.reached[i] = true;
                let enabled = self.flags[i] != 0;
                self.assign_visible(i, enabled);
                if enabled {
                    self.classes[i] = 1;
                    let callbacks = self.m(i, 8);
                    if callbacks & 1 != 0 {
                        self.callback(i, 1, true);
                    }
                    if callbacks & 2 != 0 {
                        self.callback(i, 2, true);
                    }
                }
            }
            self.cursor = self.n;
            self.busy = false;
            return Ok(0);
        }
        while self.cursor < self.n {
            let i = self.cursor;
            let parent = self.m(i, 0);
            let callbacks = self.m(i, 8);
            if self.phase == 0 {
                if parent >= 0
                    && (!self.reached[parent as usize] || self.classes[parent as usize] == 0)
                {
                    self.cursor += 1;
                    continue;
                }
                self.reached[i] = true;
                if self.flags[i] == 0 || camera && self.occluded[i] {
                    self.assign_visible(i, false);
                    self.classes[i] = 0;
                    self.cursor += 1;
                    continue;
                }
                if !camera {
                    self.assign_visible(i, true);
                    self.classes[i] = 1;
                }
                self.phase = 1;
                if callbacks & 1 != 0 {
                    let status = self.callback(i, 1, batch);
                    if status != 0 {
                        return Ok(status);
                    }
                }
            }
            if self.phase == 1 {
                let value = if camera {
                    self.classify_node(
                        i,
                        &self.planes,
                        if parent < 0 {
                            1
                        } else {
                            self.classes[parent as usize]
                        },
                    )?
                } else {
                    1
                };
                self.classes[i] = value;
                if camera {
                    self.assign_visible(i, value != 0);
                }
                self.phase = 2;
                if value != 0 && (!camera || self.flags[self.n * 6 + i] != 1) && callbacks & 2 != 0
                {
                    let status = self.callback(i, 2, batch);
                    if status != 0 {
                        return Ok(status);
                    }
                }
            }
            self.phase = 0;
            self.cursor += 1;
        }
        self.busy = false;
        Ok(0)
    }
    fn finish_command(&mut self, result: Result<i32, i32>) -> i32 {
        self.io[io_word::ASSIGN_COUNT] = self.assign_count as f64;
        self.io[io_word::EVENT_COUNT] = self.event_count as f64;
        match result {
            Ok(status) => status,
            Err(error) => {
                self.busy = false;
                self.hierarchy_cursor = None;
                self.prepared = None;
                error
            }
        }
    }
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn scene_command(operation: u32) -> i32 {
    with_scene(-1, |scene| scene.command(operation))
}
impl Scene {
    fn command(&mut self, operation: u32) -> i32 {
        let result = match operation {
            0 => self.hierarchy(),
            7 => self.hierarchy_next(),
            1 => self.cull_start(false).and_then(|_| self.cull_next(false)),
            2 => self.cull_next(false),
            3 => self.cull_start(true).and_then(|_| self.cull_next(true)),
            4 => self
                .sample(self.io[io_word::SAMPLE_NODE] as usize)
                .map(|_| 0),
            5 => self.update_bounds().map(|_| 0),
            6 => {
                self.busy = false;
                self.hierarchy_cursor = None;
                self.prepared = None;
                Ok(0)
            }
            _ => Err(-1),
        };
        self.finish_command(result)
    }
}

/// Select and execute atomically, including callback continuation/cancel.
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn scene_command_for(handle: u32, operation: u32) -> i32 {
    if scene_select(handle) != 0 {
        return -1;
    }
    scene_command(operation)
}

#[cfg(feature = "app-world")]
fn hierarchy_step(s: &mut Scene, continuation: bool) -> native::SceneHierarchyStep {
    let result = if continuation {
        s.hierarchy_next()
    } else {
        s.hierarchy()
    };
    let status = s.finish_command(result);
    native::SceneHierarchyStep {
        status,
        billboard: (status == 3).then(|| s.io[io_word::BILLBOARD_REQUEST].try_into().unwrap()),
    }
}
/// Resolve the handle once and borrow the actual component for one phase.
/// Prefer Query<&mut SceneColumns>::instance() when an ECS system already owns
/// disjoint components. This legacy adapter retains the checked Core scope.
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_with_scene_instance<R>(
    handle: u32,
    run: impl FnOnce(&mut native::SceneInstance<'_>) -> crate::app_runtime::Result<R>,
) -> crate::app_runtime::Result<R> {
    super::ecs_storage::with_world(|world| app_world::with_instance(world, handle, run))
}
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_prepare_frame(
    handle: u32,
    nodes: usize,
    enabled: Option<&[f64]>,
    input: &native::SceneFrameInput,
) -> crate::app_runtime::Result<()> {
    app_with_scene_instance(handle, |instance| {
        instance.prepare_frame(nodes, enabled, input)
    })
}
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_hierarchy(handle: u32) -> native::SceneHierarchyStep {
    app_with_scene_instance(handle, |instance| Ok(instance.hierarchy()))
        .unwrap_or_else(|_| native::SceneHierarchyStep::invalid())
}
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_continue_hierarchy(
    handle: u32,
    trig: [f64; 2],
) -> crate::app_runtime::Result<native::SceneHierarchyStep> {
    app_with_scene_instance(handle, |instance| Ok(instance.continue_hierarchy(trig)))
}
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_cull_collect(
    handle: u32,
    occlusion: Option<f64>,
    events: Option<&mut Vec<u32>>,
) -> crate::app_runtime::Result<i32> {
    let result =
        app_with_scene_instance(handle, |instance| instance.cull_collect(occlusion, events));
    if occlusion.is_none() && result == Err("Stale scene") {
        Ok(-1)
    } else {
        result
    }
}
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_publish_view_into(
    handle: u32,
    view: native::SceneViewVisibility<'_>,
    visible: &mut Vec<bool>,
    matrices: &mut Vec<f64>,
) -> crate::app_runtime::Result<()> {
    app_with_scene_instance(handle, |instance| {
        instance.publish_view_into(view, visible, matrices)
    })
}
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_graphics_refresh(
    handle: u32,
    count: usize,
    parent: Option<M>,
) -> crate::app_runtime::Result<()> {
    app_with_scene_instance(handle, |instance| instance.graphics_refresh(count, parent))
}

#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_play(handle: u32, time: f64) -> crate::app_runtime::Result<()> {
    app_with_scene_instance(handle, |instance| instance.play(time))
        .map_err(|_| "Stale native motion scene")
}
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_sample(handle: u32, node: u32, time: f64) -> crate::app_runtime::Result<M> {
    if scene_select(handle) != 0 {
        return Err("Stale native motion scene");
    }
    with_scene(Err("Stale native motion scene"), |s| {
        native::SceneInstance { scene: s }.sample(node, time)
    })
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn scene_dispose() {
    let selected = with_index(|index| index.selected);
    #[cfg(feature = "bevy-ecs")]
    super::ecs_storage::with_world(|world| remove_scene_in(world, selected as u32));
    #[cfg(not(feature = "bevy-ecs"))]
    with_index(|index| {
        if let Some(columns) = index.slots.remove(&(selected as u32)) {
            index.live -= 1;
            index.payload_bytes -= columns.scene.payload_bytes;
        }
    });
}

#[cfg(feature = "bevy-ecs")]
fn remove_scene_in(world: &mut bevy_ecs::world::World, handle: u32) {
    let slot = world.resource_mut::<SceneIndex>().slots.remove(&handle);
    if let Some(slot) = slot {
        {
            let mut index = world.resource_mut::<SceneIndex>();
            index.live -= 1;
            index.payload_bytes -= slot.payload_bytes;
        }
        world.despawn(slot.entity);
    }
}

#[cfg(feature = "bevy-ecs")]
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(super) fn prepare_ecs() {
    with_index(|_| ());
}
#[cfg(feature = "bevy-ecs")]
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(super) fn ecs_entities(kind: u32) -> u32 {
    if kind != 0 {
        return 0;
    }
    super::ecs_storage::with_world(|world| {
        world.query::<&SceneColumns>().iter(world).count() as u32
    })
}

#[cfg(feature = "app-world")]
pub(crate) fn reset_in_world(world: &mut bevy_ecs::world::World) {
    let index = std::mem::take(&mut *world.get_resource_or_insert_with(SceneIndex::default));
    for slot in index.slots.into_values() {
        world.despawn(slot.entity);
    }
}

#[cfg(all(test, feature = "app-world"))]
fn app_reset() {
    super::ecs_storage::with_world(reset_in_world);
}

#[cfg(feature = "app-world")]
#[cfg(test)]
pub(crate) fn app_buffer(
    kind: u32,
    id: u32,
    offset: usize,
    count: usize,
    input: Option<&[f64]>,
) -> crate::app_runtime::Result<Vec<f64>> {
    app_access_buffer(
        kind,
        id,
        &crate::app_runtime::BufferExchange {
            offset,
            count,
            input,
        },
    )
}

#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_access_buffer<A: crate::app_runtime::BufferAccess>(
    kind: u32,
    id: u32,
    access: &A,
) -> crate::app_runtime::Result<A::Output> {
    super::ecs_storage::with_world(|world| app_world::access_buffer(world, kind, id, access))
}

#[cfg(feature = "app-world")]
impl Scene {
    crate::kart::buffer_exchange!(fn exchange);

    fn access_buffer<A: crate::app_runtime::BufferAccess>(
        &mut self,
        kind: u32,
        access: &A,
    ) -> crate::app_runtime::Result<A::Output> {
        if access.written_range().is_some() {
            self.published_full = false;
            #[cfg(target_arch = "x86_64")]
            if matches!(kind, 0 | 2..=9 | 16) {
                self.serialized_locals_ready = false;
            }
            if matches!(kind, 13 | 14) {
                self.prs_plan = prs::Plan::default();
            }
            if matches!(kind, 0 | 3 | 4 | 13 | 14) {
                std::sync::Arc::make_mut(&mut self.template);
            }
        }
        // Numeric compatibility writes may replace either inputs or
        // published columns, including only a fragment of one matrix.
        if access.written_range().is_some() && matches!(kind, 0 | 2..=9 | 16) {
            self.fixed_chain.fill(false);
        }
        if access.written_range().is_some() && matches!(kind, 0 | 3 | 8 | 10) {
            self.leaf_bounds_current.fill(false);
        }
        match kind {
            0 => access.access(&mut self.meta),
            1 => access.access(&mut self.children),
            2 => access.access(&mut self.flags),
            3 => access.access(&mut self.input),
            4 => access.access(&mut self.serialized),
            5 => access.access(&mut self.local),
            6 => access.access(&mut self.client),
            7 => access.access(&mut self.inverse),
            8 => {
                let result = access.access(&mut self.graphics)?;
                if let Some((offset, count)) = access.written_range() {
                    for node in offset / 16..=(offset + count - 1) / 16 {
                        self.graphics_revisions[node] =
                            self.graphics_revisions[node].wrapping_add(1);
                    }
                }
                Ok(result)
            }
            9 => access.access(&mut self.culling),
            10 => access.access(&mut self.bounds),
            11 => access.access(&mut self.visible),
            12 => access.access(&mut self.states),
            13 => access.access(&mut self.prs),
            14 => match &mut self.keys {
                prs::Keys::Wide(v) => access.access(v),
                prs::Keys::Compact(v) => access.access(v),
            },
            15 => access.access(&mut self.black),
            16 => access.access(&mut self.io),
            17 => access.access(&mut self.dirty),
            18 => access.access(&mut self.assign),
            19 => access.access(&mut self.events),
            _ => Err("Unknown scene buffer"),
        }
    }
}

#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_read_into(
    kind: u32,
    id: u32,
    offset: usize,
    count: usize,
    out: &mut Vec<f64>,
) -> crate::app_runtime::Result<()> {
    if scene_select(id) != 0 {
        return Err("Stale scene");
    }
    with_scene(Err("Stale scene"), |s| match kind {
        8 => crate::app_runtime::read_into(&s.graphics, offset, count, out),
        11 => crate::app_runtime::read_into(&s.visible, offset, count, out),
        16 => crate::app_runtime::read_into(&s.io, offset, count, out),
        19 => crate::app_runtime::read_into(&s.events, offset, count, out),
        _ => Err("Unknown scene buffer"),
    })
}

#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_matrix(handle: u32, node: u32) -> Option<M> {
    with_scene_at(handle, None, |s| {
        if node as usize >= s.n {
            return None;
        }
        Some(Scene::matrix(&s.graphics, node as usize))
    })
}

// Deferred optimization (scene-publication-revision): publications and explicit graphics
// writes conservatively invalidate touched nodes, retaining exact float bits
// without comparing every published matrix. Content checks could avoid false
// invalidation (not yet measured); prove direct partial writes, signed zero, callbacks,
// hierarchy and full-frame A/B before adding work to the scene kernel.
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_matrix_changed(
    handle: u32,
    node: u32,
    known: Option<u64>,
) -> Option<(u64, Option<M>)> {
    with_scene_at(handle, None, |s| {
        let revision = *s.graphics_revisions.get(node as usize)?;
        Some((
            revision,
            (known != Some(revision)).then(|| Scene::matrix(&s.graphics, node as usize)),
        ))
    })
}

#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_root_records() -> u32 {
    super::ecs_storage::with_world(|world| u32::from(world.contains_resource::<SceneIndex>()))
}

/// Clone an immutable template's authored data and independent mutable clocks
/// in this App. Live-scene/payload budgets remain authoritative.
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_clone(handle: u32) -> Result<u32, &'static str> {
    super::ecs_storage::with_world(|world| app_world::clone_template(world, handle))
}

#[cfg(feature = "app-world")]
fn prepare_template_clone(clone: &mut Scene) {
    clone.published_full = false;
    clone.fixed_chain.fill(false);
    #[cfg(target_arch = "x86_64")]
    {
        clone.serialized_locals_ready = false;
    }
    clone.busy = false;
    clone.prepared = None;
    clone.hierarchy_cursor = None;
    // Template clones own new transient writers; never inherit an active effect's
    // lease or leave its last published matrix accepted as an authored pose.
    let writers: std::collections::BTreeSet<_> = clone
        .pose_overrides
        .values()
        .map(|(owner, _)| *owner)
        .collect();
    for owner in writers {
        native::SceneInstance { scene: clone }.release_pose_owner(owner);
    }
}

// Handle history is a scalar, not retained tombstones. Removing a live entry
// releases its index storage without reusing its public identity, so stale
// clone/source handles cannot alias a later scene. Budget the simultaneous
// scene/payload owners rather than the number of scenes ever visited.

#[cfg(all(test, not(feature = "bevy-ecs")))]
mod standalone_allocator_tests {
    use super::*;
    #[test]
    fn standalone_scene_identity_does_not_retain_disposed_history() {
        with_index(|index| *index = SceneIndex::default());
        for expected in 0..8192 {
            assert_eq!(scene_create(1, 0, 0, 0, 0, 1), expected);
            assert_eq!(with_index(|index| index.slots.len()), 1);
            if expected > 0 {
                assert_eq!(scene_select(0), -1);
            }
            scene_dispose();
            assert_eq!(
                with_index(|index| (index.slots.len(), index.live, index.payload_bytes)),
                (0, 0, 0)
            );
        }
        with_index(|index| index.next_handle = MAX_SCENE_HANDLE);
        assert_eq!(scene_create(1, 0, 0, 0, 0, 1), i32::MAX);
        assert_eq!(scene_create(1, 0, 0, 0, 0, 1), -1);
        scene_dispose();
        with_index(|index| *index = SceneIndex::default());
    }
}

#[cfg(all(test, feature = "app-world"))]
mod allocator_tests {
    use super::*;
    #[test]
    fn scene_allocator_contract() {
        let mut world = bevy_ecs::world::World::new();
        crate::app_runtime::in_world(&mut world, || {
            crate::app_runtime::prepare();
            app_reset();
            let ids = (0..MAX_LIVE_SCENES)
                .map(|index| {
                    let id = scene_create(1, 0, 0, 0, 0, 1);
                    assert_eq!(id, index as i32);
                    id as u32
                })
                .collect::<Vec<_>>();
            assert_eq!(scene_create(1, 0, 0, 0, 0, 1), -1);
            assert_eq!(app_clone(ids[0]), Err("Scene clone budget"));
            assert_eq!(scene_select(ids[MAX_LIVE_SCENES - 1]), 0);
            scene_dispose();
            scene_dispose();
            let clone = app_clone(ids[0]).unwrap();
            assert_eq!(clone, MAX_LIVE_SCENES as u32);
            app_buffer(4, ids[0], 12, 1, Some(&[7.])).unwrap();
            assert_eq!(app_buffer(4, clone, 12, 1, None).unwrap(), vec![0.]);
            for id in ids.into_iter().take(MAX_LIVE_SCENES - 1).chain([clone]) {
                assert_eq!(scene_select(id), 0);
                scene_dispose();
            }
            assert_eq!(scene_select((MAX_LIVE_SCENES - 1) as u32), -1);
            assert_eq!(ecs_entities(0), 0);
            assert_eq!(ecs_entities(1), 0);
            app_reset();
            let first = scene_create(1, 0, 0, 1048576, 0, 1);
            let second = scene_create(1, 0, 0, 1048576, 0, 1);
            assert_eq!((first, second), (0, 1));
            assert_eq!(scene_create(1, 0, 0, 1048576, 0, 1), -1);
            assert_eq!(app_clone(first as u32), Err("Scene clone budget"));
            assert_eq!(scene_select(first as u32), 0);
            scene_dispose();
            let replacement = app_clone(second as u32).unwrap();
            assert_eq!(replacement, 2);
            assert_eq!(scene_select(second as u32), 0);
            scene_dispose();
            assert_eq!(scene_select(replacement), 0);
            scene_dispose();
            assert_eq!(ecs_entities(0), 0);
            assert_eq!(ecs_entities(1), 0);
            app_reset();
            for index in 0..8192 {
                let id = scene_create(1, 0, 0, 0, 0, 1);
                assert_eq!(id, index);
                assert_eq!(with_index(|index| index.slots.len()), 1);
                if index > 0 {
                    assert_eq!(scene_select(0), -1);
                    assert!(app_clone(0).is_err());
                }
                scene_dispose();
                assert_eq!(with_index(|index| index.slots.len()), 0);
            }
            assert_eq!(scene_select(0), -1);
            with_index(|index| index.next_handle = MAX_SCENE_HANDLE);
            assert_eq!(scene_create(1, 0, 0, 0, 0, 1), i32::MAX);
            assert_eq!(scene_create(1, 0, 0, 0, 0, 1), -1);
            assert_eq!(scene_select(MAX_SCENE_HANDLE), 0);
            scene_dispose();
            assert_eq!(ecs_entities(0), 0);
            assert_eq!(ecs_entities(1), 0);
            app_reset();
            assert_eq!(scene_create(1, 0, 0, 0, 0, 1), 0);
            scene_dispose();
            app_reset();
        });
    }
}

#[cfg(all(test, feature = "app-world"))]
mod native_tests;
