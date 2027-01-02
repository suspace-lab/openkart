//! Typed resident scene inputs and owned per-view publication targets.
type Matrix = [f64; 16];
use super::{io_word, math, Scene, SceneColumns};
/// A reversible writer lease in the authoritative hierarchy. World targets are
/// resolved against this frame's animated graphics parent, before descendants
/// and culling; serialized PRS data is never rewritten.
#[derive(Clone, Copy)]
pub enum ScenePose {
    Local(Matrix),
    World(Matrix),
}

/// A phase-local direct borrow of the actual SceneColumns component. None of
/// these methods enters World/TLS, resolves a handle, or acquires an inner lock.
pub struct SceneInstance<'a> {
    pub(super) scene: &'a mut Scene,
}
impl SceneColumns {
    pub fn frame_time(&self) -> f64 {
        self.scene.io[io_word::TIME]
    }

    /// Seed a presentation clone from the last simulation sample. Camera,
    /// traversal, visibility and derived matrices stay on their own instance.
    pub fn copy_controller_states_from(&mut self, source: &Self) -> crate::app_runtime::Result<()> {
        if self.scene.states.len() != source.scene.states.len() {
            return Err("Scene controller shape mismatch");
        }
        self.scene.published_full = false;
        self.scene.states.copy_from_slice(&source.scene.states);
        Ok(())
    }

    /// A presentation clone may consume the driver's complete, same-clock
    /// transforms. Camera culling, callbacks and revisions remain view-local.
    pub fn reuse_track_hierarchy(&mut self, source: &Self) -> bool {
        let (dst, src) = (&mut *self.scene, &*source.scene);
        let n = dst.n;
        let parents = io_word::CLIENT_PARENT.start..io_word::GRAPHICS_PARENT.end;
        let same = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits());
        if !src.published_full
            || dst.busy
            || src.busy
            || dst.hierarchy_cursor.is_some()
            || !std::sync::Arc::ptr_eq(&dst.template, &src.template)
            || dst.io[io_word::TIME].to_bits() != src.io[io_word::TIME].to_bits()
            || dst.io[io_word::FORCE_HIERARCHY] == 0.
            || dst.io[io_word::USE_NODE_TIME] != 0.
            || src.io[io_word::USE_NODE_TIME] != 0.
            || !same(&dst.io[parents.clone()], &src.io[parents])
            || !dst.pose_overrides.is_empty()
            || !src.pose_overrides.is_empty()
            || dst.trail_bend.is_some()
            || src.trail_bend.is_some()
            || dst.flags[..n].contains(&0)
            || dst.flags[7 * n..] != src.flags[7 * n..]
            || dst.meta[9 * n..10 * n].iter().any(|&v| v != 0)
            || !same(&dst.states, &src.states)
        {
            return false;
        }
        // Repeating a clock sample is idempotent except when multiple
        // ping-pong spans can toggle the same node's direction in one step.
        for (i, &controller) in dst.meta[3 * n..4 * n].iter().enumerate() {
            if controller < 0 {
                continue;
            }
            let row = &dst.prs[controller as usize * 32..];
            let state = &dst.states[i * 10..];
            let mode = if state[8] != 0. { state[4] } else { row[2] };
            if mode == 1. {
                let mut span = None;
                for offset in [3, 8, 13] {
                    if row[offset] >= 0. {
                        let pair = (row[offset + 3].to_bits(), row[offset + 4].to_bits());
                        if span.replace(pair).is_some_and(|old| old != pair) {
                            return false;
                        }
                    }
                }
            }
        }
        dst.local.copy_from_slice(&src.local);
        #[cfg(target_arch = "x86_64")]
        {
            dst.serialized_locals_ready = true;
        }
        dst.client.copy_from_slice(&src.client);
        dst.graphics.copy_from_slice(&src.graphics);
        dst.culling.copy_from_slice(&src.culling);
        for (i, &inverse) in dst.flags[7 * n..].iter().enumerate() {
            if inverse != 0 {
                let range = i * 16..i * 16 + 16;
                dst.inverse[range.clone()].copy_from_slice(&src.inverse[range]);
            }
        }
        dst.flags[n..2 * n].fill(0);
        dst.flags[2 * n..3 * n].fill(1);
        dst.dirty.copy_from_slice(&src.dirty);
        dst.io[io_word::DIRTY_COUNT] = n as f64;
        for revision in &mut dst.graphics_revisions {
            *revision = revision.wrapping_add(1);
        }
        for (current, fixed) in dst.leaf_bounds_current.iter_mut().zip(&dst.fixed_chain) {
            *current &= *fixed;
        }
        dst.finish_command(Ok(0));
        true
    }

    pub fn instance(&mut self) -> SceneInstance<'_> {
        SceneInstance {
            scene: &mut self.scene,
        }
    }
    pub fn matrix(&self, node: u32) -> Option<Matrix> {
        let node = self.scene.node_index(node as usize)?;
        Some(Scene::matrix(&self.scene.graphics, node))
    }
    pub fn matrix_changed(&self, node: u32, known: Option<u64>) -> Option<(u64, Option<Matrix>)> {
        let revision = *self.scene.graphics_revisions.get(node as usize)?;
        Some((
            revision,
            (known != Some(revision)).then(|| Scene::matrix(&self.scene.graphics, node as usize)),
        ))
    }
    pub fn client_matrix(&self, node: u32) -> Option<Matrix> {
        let node = self.scene.node_index(node as usize)?;
        Some(Scene::matrix(&self.scene.client, node))
    }
    pub fn client_bounds(&self, node: u32, convert: bool) -> Option<[f64; 7]> {
        let node = self.scene.node_index(node as usize)?;
        let b = self.scene.bounds_at(node);
        if b[0] == 0. {
            return None;
        }
        Some(if b[0] == 1. && convert {
            [b[0], b[1], -b[6], b[2], b[4], -b[3], b[5]]
        } else {
            b
        })
    }
}
impl SceneInstance<'_> {
    pub fn pose_override(
        &mut self,
        owner: u32,
        node: usize,
        pose: Option<ScenePose>,
    ) -> crate::app_runtime::Result<()> {
        if owner == 0 || node >= self.scene.n {
            return Err("Invalid scene pose owner");
        }
        if let Some(ScenePose::Local(matrix) | ScenePose::World(matrix)) = pose {
            if matrix.iter().any(|v| !v.is_finite()) {
                return Err("Invalid scene pose matrix");
            }
        }
        if self
            .scene
            .pose_overrides
            .get(&node)
            .is_some_and(|(previous, _)| *previous != owner)
        {
            return Err("Scene pose already has a different writer");
        }
        self.scene.published_full = false;
        self.scene.fixed_chain.fill(false);
        #[cfg(target_arch = "x86_64")]
        {
            self.scene.serialized_locals_ready = false;
        }
        if let Some(pose) = pose {
            self.scene.pose_overrides.insert(node, (owner, pose));
        } else {
            self.scene.pose_overrides.remove(&node);
        }
        let n = self.scene.n;
        self.scene.flags[n + node] = 1;
        let mut parent = self.scene.m(node, 0);
        while parent >= 0 {
            self.scene.flags[4 * n + parent as usize] = 1;
            parent = self.scene.m(parent as usize, 0);
        }
        Ok(())
    }
    pub fn release_pose_owner(&mut self, owner: u32) {
        let nodes: Vec<_> = self
            .scene
            .pose_overrides
            .iter()
            .filter_map(|(node, (writer, _))| (*writer == owner).then_some(*node))
            .collect();
        for node in nodes {
            let _ = self.pose_override(owner, node, None);
        }
    }
    /// Road-dust adjustment runs after each PRS evaluation, before hierarchy.
    /// Never mutate serialized transforms or accumulate a prior frame's bend.
    pub fn road_trail(
        &mut self,
        nodes: &[usize],
        positions: &[[f64; 3]],
    ) -> crate::app_runtime::Result<()> {
        if nodes.len() > 256
            || positions.len() > 30
            || nodes.iter().any(|id| *id >= self.scene.n)
            || positions.iter().flatten().any(|v| !v.is_finite())
        {
            return Err("Invalid road trail deformation");
        }
        self.scene.published_full = false;
        self.scene.fixed_chain.fill(false);
        #[cfg(target_arch = "x86_64")]
        {
            self.scene.serialized_locals_ready = false;
        }
        self.scene.trail_bend = if nodes.is_empty() {
            None
        } else {
            Some((nodes.to_vec(), positions.to_vec()))
        };
        Ok(())
    }

    pub fn sample(&mut self, node: u32, time: f64) -> crate::app_runtime::Result<Matrix> {
        self.sample_with_parent(node, time, super::IDENTITY)?;
        Ok(
            self.scene.client[node as usize * 16..node as usize * 16 + 16]
                .try_into()
                .unwrap(),
        )
    }
    /// Sample motion tracks at their authored age without touching the controller
    /// clocks or the matrices published to the renderer.
    pub fn sample_authored_motion(
        &self,
        node: u32,
        age: f64,
    ) -> crate::app_runtime::Result<Matrix> {
        let s = &*self.scene;
        let mut current = s.node_index(node as usize).ok_or("Invalid motion node")? as i32;
        let age = super::prs::word(age);
        let mut ancestors = Vec::new();
        while current >= 0 {
            let index = current as usize;
            if s.m(index, 9) != 0 {
                return Err("Motion sample requires a billboard camera");
            }
            ancestors.push(index);
            current = s.m(index, 0);
        }
        let mut world = super::IDENTITY;
        for index in ancestors.into_iter().rev() {
            let controller = s.m(index, 3);
            let local = if controller < 0 {
                Scene::matrix(&s.serialized, index)
            } else {
                let start = controller as usize * 32;
                super::prs::evaluate_at_age(
                    &s.prs[start..start + 32],
                    &s.keys,
                    age,
                    &s.input[index * 32..index * 32 + 15],
                )
                .map_err(|_| "Native authored motion sample rejected")?
            };
            world = math::multiply(world, local);
        }
        Ok(world)
    }

    /// Sample only this node and its ancestors before an authored view reads
    /// its camera. This runs the existing PRS/hierarchy owner without culling,
    /// material/morph callbacks, or a second view/physics schedule. Preserve
    /// the source graphics parent and original multiplication at every level.
    pub fn sample_with_parent(
        &mut self,
        node: u32,
        time: f64,
        graphics_parent: Matrix,
    ) -> crate::app_runtime::Result<Matrix> {
        let s = &mut *self.scene;
        s.io[io_word::TIME] = time;
        s.io[io_word::FORCE_HIERARCHY] = 0.;
        s.io[io_word::BILLBOARD_CAMERA_AVAILABLE] = 0.;
        s.io[io_word::CLIENT_PARENT].copy_from_slice(&super::IDENTITY);
        s.io[io_word::GRAPHICS_PARENT].copy_from_slice(&graphics_parent);
        s.sample(node as usize)
            .map_err(|_| "Native motion sample rejected")?;
        Ok(s.graphics[node as usize * 16..node as usize * 16 + 16]
            .try_into()
            .unwrap())
    }
    pub fn play(&mut self, time: f64) -> crate::app_runtime::Result<()> {
        let s = &mut *self.scene;
        s.published_full = false;
        for node in 0..s.n {
            if s.m(node, 3) < 0 {
                continue;
            }
            let state = &mut s.states[node * 10..node * 10 + 10];
            state[0] = time;
            state[1] = 0.;
            state[2] = 0.;
            state[3] = 1.;
            state[5] = 0.;
            state[9] = 0.;
        }
        Ok(())
    }
    pub fn prepare_frame(
        &mut self,
        nodes: usize,
        enabled: Option<&[f64]>,
        input: &SceneFrameInput,
    ) -> crate::app_runtime::Result<()> {
        if let Some(enabled) = enabled {
            crate::app_runtime::exchange(&mut self.scene.flags, 0, nodes, Some(enabled))?;
        }
        self.scene.published_full = false;
        let io = input.io();
        let parents = io_word::CLIENT_PARENT.start..io_word::GRAPHICS_PARENT.end;
        if self.scene.io[parents.clone()]
            .iter()
            .zip(&io[parents])
            .any(|(a, b)| a.to_bits() != b.to_bits())
        {
            self.scene.fixed_chain.fill(false);
            #[cfg(target_arch = "x86_64")]
            {
                self.scene.serialized_locals_ready = false;
            }
        }
        self.scene.io = io;
        Ok(())
    }
    pub fn hierarchy(&mut self) -> SceneHierarchyStep {
        super::hierarchy_step(self.scene, false)
    }
    pub fn continue_hierarchy(&mut self, trig: [f64; 2]) -> SceneHierarchyStep {
        self.scene.io[io_word::BILLBOARD_TRIG].copy_from_slice(&trig);
        super::hierarchy_step(self.scene, true)
    }
    pub fn cull_collect(
        &mut self,
        occlusion: Option<f64>,
        events: Option<&mut Vec<u32>>,
    ) -> crate::app_runtime::Result<i32> {
        let s = &mut *self.scene;
        if let Some(value) = occlusion {
            s.io[io_word::OCCLUSION] = value;
        }
        let result = s.cull_start(true).and_then(|_| s.cull_next(true));
        let status = s.finish_command(result);
        if status == 0 {
            if let Some(events) = events {
                let count = s.event_count;
                if count > 2_000_000 || count > s.events.len() {
                    return Err("Buffer range rejected");
                }
                events.clear();
                events.extend_from_slice(&s.events[..count]);
            }
        }
        Ok(status)
    }
    /// Derived parent/enabled mask only. The graphics column stays on this owner.
    pub fn publish_visibility(
        &mut self,
        view: SceneViewVisibility<'_>,
        visible: &mut Vec<bool>,
    ) -> crate::app_runtime::Result<()> {
        let s = &mut *self.scene;
        let count = view.parents.len();
        if count > 2_000_000 || count > s.visible.len() {
            return Err("Buffer range rejected");
        }
        visible.resize(count, false);
        for i in 0..count {
            visible[i] = view.source_visible
                && s.visible[i] != 0
                && view.enabled[i] != 0.
                && (view.parents[i] < 0 || visible[view.parents[i] as usize]);
        }
        Ok(())
    }
    pub fn publish_view_into(
        &mut self,
        view: SceneViewVisibility<'_>,
        visible: &mut Vec<bool>,
        matrices: &mut Vec<f64>,
    ) -> crate::app_runtime::Result<()> {
        let count = view.parents.len();
        self.publish_visibility(view, visible)?;
        crate::app_runtime::read_into(&self.scene.graphics, 0, count * 16, matrices)
    }
    pub fn update_bounds(&mut self) -> crate::app_runtime::Result<()> {
        let result = self.scene.update_bounds().map(|_| 0);
        if self.scene.finish_command(result) != 0 {
            Err("Raw scene bounds update")
        } else {
            Ok(())
        }
    }
    pub fn meta(
        &mut self,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> crate::app_runtime::Result<Vec<f64>> {
        self.scene.exchange(0, offset, count, input)
    }
    pub fn flags(
        &mut self,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> crate::app_runtime::Result<Vec<f64>> {
        self.scene.exchange(2, offset, count, input)
    }
    pub fn motion(
        &mut self,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> crate::app_runtime::Result<Vec<f64>> {
        self.scene.exchange(3, offset, count, input)
    }
    pub fn serialized(
        &mut self,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> crate::app_runtime::Result<Vec<f64>> {
        self.scene.exchange(4, offset, count, input)
    }
    pub fn local(
        &mut self,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> crate::app_runtime::Result<Vec<f64>> {
        self.scene.exchange(5, offset, count, input)
    }
    pub fn bounds(
        &mut self,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> crate::app_runtime::Result<Vec<f64>> {
        self.scene.exchange(10, offset, count, input)
    }
    pub fn states(
        &mut self,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> crate::app_runtime::Result<Vec<f64>> {
        self.scene.exchange(12, offset, count, input)
    }
    pub fn prs(
        &mut self,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> crate::app_runtime::Result<Vec<f64>> {
        self.scene.exchange(13, offset, count, input)
    }
    pub fn graphics_refresh(
        &mut self,
        count: usize,
        parent: Option<Matrix>,
    ) -> crate::app_runtime::Result<()> {
        let s = &mut *self.scene;
        if count > 2_000_000 || count > s.meta.len() {
            return Err("Buffer range rejected");
        }
        let words = count * 16;
        for length in [s.local.len(), s.graphics.len(), s.culling.len()] {
            if words > 2_000_000 || words > length {
                return Err("Buffer range rejected");
            }
        }
        let mut graphics = s.graphics[..words].to_vec();
        let mut culling = s.culling[..words].to_vec();
        for i in 0..count {
            let at = i * 16;
            let p = s.meta[i];
            let world = if p < 0 {
                parent.unwrap_or_else(|| culling[at..at + 16].try_into().unwrap())
            } else {
                graphics[p as usize * 16..p as usize * 16 + 16]
                    .try_into()
                    .unwrap()
            };
            let matrix = math::multiply(world, s.local[at..at + 16].try_into().unwrap());
            culling[at..at + 16].copy_from_slice(&world);
            graphics[at..at + 16].copy_from_slice(&matrix);
        }
        s.published_full = false;
        s.fixed_chain.fill(false);
        #[cfg(target_arch = "x86_64")]
        {
            s.serialized_locals_ready = false;
        }
        s.culling[..words].copy_from_slice(&culling);
        s.leaf_bounds_current[..count].fill(false);
        s.graphics[..words].copy_from_slice(&graphics);
        for revision in &mut s.graphics_revisions[..count] {
            *revision = revision.wrapping_add(1);
        }
        Ok(())
    }
    /// Explicit legacy clock/control seam; normal frame publication uses the
    /// semantic methods above. It shares the same storage and validation.
    pub fn compat_buffer(
        &mut self,
        kind: u32,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> crate::app_runtime::Result<Vec<f64>> {
        self.scene.exchange(kind, offset, count, input)
    }
    pub fn command(&mut self, operation: u32) -> i32 {
        self.scene.command(operation)
    }
    pub fn matrix(&self, node: u32) -> Option<Matrix> {
        let node = self.scene.node_index(node as usize)?;
        Some(Scene::matrix(&self.scene.graphics, node))
    }
    pub fn client_matrix(&self, node: u32) -> Option<Matrix> {
        let node = self.scene.node_index(node as usize)?;
        Some(Scene::matrix(&self.scene.client, node))
    }
}

pub struct SceneFrameInput {
    pub time: f64,
    pub force_hierarchy: f64,
    pub camera_available: bool,
    pub cull_camera: bool,
    pub occlusion: f64,
    pub client_parent: Matrix,
    pub graphics_parent: Matrix,
    pub billboard_camera: [[f64; 3]; 4],
    pub camera_world: Matrix,
    pub frustum: [f64; 4],
    pub eye: [f64; 3],
}
impl SceneFrameInput {
    pub(super) fn io(&self) -> [f64; io_word::WORDS] {
        let mut io = [0.; io_word::WORDS];
        io[io_word::TIME] = self.time;
        io[io_word::FORCE_HIERARCHY] = self.force_hierarchy;
        io[io_word::BILLBOARD_CAMERA_AVAILABLE] = u8::from(self.camera_available) as f64;
        io[io_word::CULL_CAMERA] = u8::from(self.cull_camera) as f64;
        io[io_word::OCCLUSION] = self.occlusion;
        io[io_word::CLIENT_PARENT].copy_from_slice(&self.client_parent);
        io[io_word::GRAPHICS_PARENT].copy_from_slice(&self.graphics_parent);
        for (index, axis) in self.billboard_camera.iter().enumerate() {
            io[io_word::billboard_axis(index)].copy_from_slice(axis);
        }
        io[io_word::CAMERA_WORLD].copy_from_slice(&self.camera_world);
        io[io_word::FRUSTUM].copy_from_slice(&self.frustum);
        io[io_word::EYE].copy_from_slice(&self.eye);
        io
    }
}

pub struct SceneHierarchyStep {
    pub status: i32,
    pub billboard: Option<[f64; 3]>,
}
impl SceneHierarchyStep {
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(super) fn invalid() -> Self {
        Self {
            status: -1,
            billboard: None,
        }
    }
}

/// One view's inherited visibility policy. The instance remains authoritative;
/// the output is owned by the view, never an alias into a core Scene.
pub struct SceneViewVisibility<'a> {
    pub source_visible: bool,
    pub parents: &'a [i32],
    pub enabled: &'a [f64],
}

// Deferred optimization (typed-scene-owner): resident callers no longer dispatch numeric
// buffer/opcode packets or widen visibility/events through f64 snapshots. The
// compatibility ABI still shares this Scene's arithmetic/publication phases.
// Packed SoA, coordinate/graphics distinctions and billboard continuations remain;
// the borrowed component interface avoids TLS/locks during its phase. Compatibility
// wrappers still enter the checked outer Core World scope until other numerical
// domains migrate; removing that scope has gain not yet measured and requires
// hierarchy, shared callbacks, hidden/rewind/failure and full-frame CPU/GPU A/B.
