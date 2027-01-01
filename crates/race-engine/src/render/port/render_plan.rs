//! Frame-local dependency plan for the existing ordered Port interpreter.
//! No reordering, new renderer, or cross-frame resource identity.
//! Preserve means attachment load/partial-write semantics; view preserve and
//! presentation eligibility remain the host's existing policy.
//! World material and effect-internal scratch dependencies stay with those
//! existing consumers; this plan describes the Port command attachments only.
use std::collections::{BTreeMap, BTreeSet};

pub(super) const WORLD_WITH_DEPTH_RESOLVE: u32 = 21;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Load {
    Unused,
    Preserve,
    Clear,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Access {
    None,
    Clear,
    Raster,
    ColorCopy,
    Upload,
    World,
    DepthCopy,
    Effect,
    Hud,
    Ui,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct SampleRead {
    pub image: u32,
    /// Supplied by actual wgpu Texture equality, never numeric handle equality.
    pub aliases_target: bool,
}
#[derive(Debug)]
pub(super) struct AttachmentStep {
    pub access: Access,
    pub target: Option<u32>,
    pub source: Option<u32>,
    pub source_aliases_target: bool,
    pub color: Load,
    pub depth: Load,
    read_start: usize,
    read_count: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Lifetime {
    pub first: usize,
    pub last: usize,
    pub color: bool,
    pub depth: bool,
    pub sampled: bool,
    /// Existing Port images are retained across frames. A final use in this
    /// frame cannot authorize discard, pooling or aliasing of their storage.
    pub retained: bool,
}
#[derive(Default)]
pub(super) struct RenderPlan {
    steps: Vec<AttachmentStep>,
    reads: Vec<SampleRead>,
    present: u32,
    raster_depth: Vec<bool>,
    lifetimes: BTreeMap<u32, Lifetime>,
    depth_targets: BTreeSet<u32>,
    raster_batches: [usize; 2],
    clear_elisions: Vec<bool>,
    elided_full_clear_passes: usize,
}
impl RenderPlan {
    pub fn reset(&mut self, present: u32) {
        self.steps.clear();
        self.reads.clear();
        self.present = present;
        self.raster_depth.clear();
        self.lifetimes.clear();
        self.depth_targets.clear();
        self.raster_batches = [0; 2];
        self.clear_elisions.clear();
        self.elided_full_clear_passes = 0;
    }
    pub fn push(&mut self, row: &[u32; 40]) {
        use Access::{Clear, ColorCopy, DepthCopy, Effect, Hud, Raster, Ui, Upload, World};
        use Load::{Preserve, Unused};
        let (access, target, source, color, depth) = match row[0] {
            0 => (
                Clear,
                Some(row[1]),
                None,
                if row[2] & 1 != 0 { Load::Clear } else { Unused },
                if row[2] & 2 != 0 { Load::Clear } else { Unused },
            ),
            1 => (
                Raster,
                Some(row[1]),
                None,
                Preserve,
                if row[11] != 0 { Preserve } else { Unused },
            ),
            2 => (ColorCopy, Some(row[2]), Some(row[1]), Preserve, Unused),
            5 => (Upload, Some(row[1]), None, Preserve, Unused),
            6 | WORLD_WITH_DEPTH_RESOLVE => (
                World,
                Some(row[1]),
                None,
                if row[3] == 2 { Preserve } else { Load::Clear },
                if row[3] == 2 { Preserve } else { Load::Clear },
            ),
            7 => (DepthCopy, Some(row[2]), Some(row[1]), Unused, Preserve),
            10 | 13 | 23 => (Effect, Some(row[1]), Some(row[1]), Preserve, Unused),
            11 => (Hud, Some(row[1]), None, Preserve, Preserve),
            12 => (
                Ui,
                Some(row[1]),
                None,
                Preserve,
                if row[8] == 0 { Unused } else { Preserve },
            ),
            _ => (Access::None, None, None, Unused, Unused),
        };
        self.steps.push(AttachmentStep {
            access,
            target,
            source,
            source_aliases_target: access == Effect,
            color,
            depth,
            read_start: self.reads.len(),
            read_count: 0,
        });
    }
    /// Same sample/write hazard as the original draw/UI validation. Recording a
    /// rejected read is private until prepare accepts the complete frame.
    pub fn sample(&mut self, row: usize, image: u32, aliases_target: bool) -> bool {
        let read = SampleRead {
            image,
            aliases_target,
        };
        self.reads.push(read);
        self.steps[row].read_count += 1;
        !read.aliases_target
    }
    pub fn copy_alias(&mut self, row: usize, aliases_target: bool) {
        self.steps[row].source_aliases_target = aliases_target;
    }
    pub fn shader_depth_output(&mut self, row: usize) {
        self.steps[row].depth = Load::Preserve;
    }
    pub fn images(&self) -> BTreeSet<u32> {
        self.steps
            .iter()
            .flat_map(|s| s.target.into_iter().chain(s.source))
            .chain(self.reads.iter().map(|r| r.image))
            .chain(std::iter::once(self.present))
            .collect()
    }
    /// Seal only after ordinary command validation. `identity` interns actual
    /// wgpu Texture owners for this frame; numeric IDs are never alias proof.
    pub fn seal(&mut self, rows: &[[u32; 40]], identity: impl Fn(u32) -> u32) {
        self.raster_depth.resize(self.steps.len(), false);
        let mut first = 0;
        while first < self.steps.len() {
            let start = &self.steps[first];
            if !matches!(start.access, Access::Clear | Access::Raster) {
                first += 1;
                continue;
            }
            // Match the existing generic pass exactly: a leading clear, same
            // target raster rows and vertex/index snapshot commands only.
            let mut end = first + 1;
            let mut depth = start.depth != Load::Unused;
            while end < self.steps.len() {
                if matches!(rows[end][0], 3 | 4 | 8 | 9) {
                    end += 1;
                    continue;
                }
                let step = &self.steps[end];
                if step.access != Access::Raster || step.target != start.target {
                    break;
                }
                depth |= step.depth != Load::Unused;
                end += 1;
            }
            self.raster_depth[first..end].fill(depth);
            self.raster_batches[usize::from(depth)] += 1;
            first = end;
        }
        for (index, step) in self.steps.iter().enumerate() {
            if let Some(target) = step.target {
                let depth = step.depth != Load::Unused || self.raster_depth[index];
                if depth {
                    self.depth_targets.insert(target);
                }
                Self::touch(
                    &mut self.lifetimes,
                    identity(target),
                    index,
                    step.color != Load::Unused,
                    depth,
                    false,
                );
            }
            if let Some(source) = step.source {
                let depth = step.access == Access::DepthCopy;
                if depth {
                    self.depth_targets.insert(source);
                }
                Self::touch(
                    &mut self.lifetimes,
                    identity(source),
                    index,
                    !depth,
                    depth,
                    true,
                );
            }
            for read in &self.reads[step.read_start..step.read_start + step.read_count] {
                Self::touch(
                    &mut self.lifetimes,
                    identity(read.image),
                    index,
                    true,
                    false,
                    true,
                );
            }
        }
        Self::touch(
            &mut self.lifetimes,
            identity(self.present),
            self.steps.len(),
            true,
            false,
            true,
        );
        self.mark_elided_full_clears(rows, identity);
    }
    /// Every row has already passed ordinary and prefix validation. Keep the
    /// original steps, attachment lifetimes, depth demand and row numbers: only
    /// execution of a dead full-clear pass is optional. A scoped clear lowers
    /// to Raster and can never enter this chain.
    fn mark_elided_full_clears(&mut self, rows: &[[u32; 40]], identity: impl Fn(u32) -> u32) {
        self.clear_elisions.clear();
        self.clear_elisions.resize(self.steps.len(), false);
        self.elided_full_clear_passes = 0;
        let mut covering_world = None;
        for index in (0..self.steps.len()).rev() {
            let step = &self.steps[index];
            // Desktop D16 worlds also fully replace the destination: color
            // is cleared and the D32 resolve writes every pixel (Always), or
            // the next full depth clear makes that resolve unobservable.
            if (rows[index][0] == 6
                || (cfg!(not(target_arch = "wasm32"))
                    && rows[index][0] == WORLD_WITH_DEPTH_RESOLVE))
                && matches!(rows[index][3], 0 | 1 | 3 | 4)
                && step.access == Access::World
                && step.color == Load::Clear
                && step.depth == Load::Clear
                && step.source.is_none()
                && step.read_count == 0
            {
                covering_world = step.target.map(|target| (target, identity(target)));
            } else if rows[index][0] == 0
                && rows[index][2] <= 3
                && step.access == Access::Clear
                && matches!(step.color, Load::Unused | Load::Clear)
                && matches!(step.depth, Load::Unused | Load::Clear)
                && step.source.is_none()
                && step.read_count == 0
                && !step.source_aliases_target
                && covering_world.is_some_and(|(owner, texture)| {
                    // Equal color texture alone is insufficient: aliases may
                    // have a different depth owner. Require this same Image
                    // owner too, after the caller proves physical texture ID.
                    step.target == Some(owner) && identity(owner) == texture
                })
            {
                self.clear_elisions[index] = true;
                self.elided_full_clear_passes += 1;
            } else {
                // Even buffer snapshots break admission. Do not search past
                // another row whose contents or error order might matter.
                covering_world = None;
            }
        }
    }
    fn touch(
        lifetimes: &mut BTreeMap<u32, Lifetime>,
        owner: u32,
        index: usize,
        color: bool,
        depth: bool,
        sampled: bool,
    ) {
        let life = lifetimes.entry(owner).or_insert(Lifetime {
            first: index,
            last: index,
            color: false,
            depth: false,
            sampled: false,
            retained: true,
        });
        life.last = index;
        life.color |= color;
        life.depth |= depth;
        life.sampled |= sampled;
    }
    pub fn raster_depth(&self, row: usize) -> bool {
        self.raster_depth[row]
    }
    // Scoped clears are raster draws. Fold only an adjacent depth-only
    // clear into a pass which already binds this exact depth attachment.
    fn clears_depth_before(&self, row: usize, access: Access) -> bool {
        let clear = &self.steps[row];
        clear.access == Access::Clear
            && clear.color == Load::Unused
            && clear.depth == Load::Clear
            && self.steps.get(row + 1).is_some_and(|next| {
                next.access == access && next.depth == Load::Preserve && next.target == clear.target
            })
    }
    pub fn clears_hud_depth(&self, row: usize) -> bool {
        self.clears_depth_before(row, Access::Hud)
    }
    pub fn clears_quad_depth(&self, row: usize) -> bool {
        self.clears_depth_before(row, Access::Ui)
    }

    /// D16 is still rendered. Only skip its fullscreen D32
    /// conversion if the same owner clears D32 before any potential reader.
    /// FXAA, SMAA and boost blur consume color alone.
    pub fn depth_overwritten(&self, world: usize) -> bool {
        let target = self.steps[world].target;
        for step in &self.steps[world + 1..] {
            if step.target != target {
                return false;
            }
            if step.access != Access::Effect || step.depth != Load::Unused {
                return step.access == Access::Clear && step.depth == Load::Clear;
            }
        }
        false
    }

    pub fn clear_elided(&self, row: usize) -> bool {
        self.clear_elisions.get(row).copied().unwrap_or(false)
    }
    pub fn elided_full_clear_passes(&self) -> usize {
        self.elided_full_clear_passes
    }
    pub fn depth_targets(&self) -> impl Iterator<Item = u32> + '_ {
        self.depth_targets.iter().copied()
    }
    #[cfg(test)]
    pub fn lifetime(&self, owner: u32) -> Option<Lifetime> {
        self.lifetimes.get(&owner).copied()
    }
    pub fn summary(&self) -> [usize; 6] {
        [
            self.steps.len(),
            self.lifetimes.len(),
            self.lifetimes.values().filter(|l| l.retained).count(),
            self.depth_targets.len(),
            self.raster_batches[0],
            self.raster_batches[1],
        ]
    }
    pub fn step(&self, row: usize) -> &AttachmentStep {
        &self.steps[row]
    }
    pub fn samples(&self, row: usize) -> &[SampleRead] {
        let step = self.step(row);
        &self.reads[step.read_start..step.read_start + step.read_count]
    }
    pub fn present(&self) -> u32 {
        self.present
    }
}
// Optimization note (port-attachment-plan): the ordered plan reuses bounded CPU
// storage after finish and owns no GPU resources. P5 rechecked stored copies:
// finish moves the plan back to plan_scratch, and attachment_plan keeps six
// summary counters. GPU vertex bytes and CPU clear/viewport floats serve
// different consumers. Actual-texture lifetimes keep every existing image
// retained; last-use alone never permits StoreOp::Discard or transient
// aliasing. Explicit transient leases and broader pass fusion are
// NOT_MEASURED; preserve complete validation/error order, alias
// checks, scoped depth/color loads, same-frame retirement and device recovery
// before reducing this representation or changing any command boundary.

#[cfg(test)]
mod tests {
    use super::*;
    fn row(op: u32, target: u32, source: u32, mode: u32) -> [u32; 40] {
        let mut row = [0; 40];
        row[..4].copy_from_slice(&[op, target, source, mode]);
        row
    }
    #[test]
    fn world_and_outline_keep_the_original_load_policy() {
        let mut plan = RenderPlan::default();
        plan.reset(9);
        for mode in 0..=4 {
            plan.push(&row(6, 7, 1, mode));
        }
        for mode in 0..=4 {
            assert_eq!(
                plan.step(mode).color,
                if mode == 2 {
                    Load::Preserve
                } else {
                    Load::Clear
                }
            );
        }
        assert_eq!(plan.present(), 9);
    }
    #[test]
    fn world_depth_resolve_uses_one_color_target_and_provides_depth_for_hud() {
        let mut plan = RenderPlan::default();
        plan.reset(7);
        let rows = [row(WORLD_WITH_DEPTH_RESOLVE, 7, 11, 0), row(11, 7, 12, 0)];
        for row in &rows {
            plan.push(row);
        }
        plan.seal(&rows, |id| id);
        assert_eq!(plan.step(0).access, Access::World);
        assert_eq!(plan.step(0).source, None);
        assert_eq!(plan.step(0).color, Load::Clear);
        assert_eq!(plan.step(1).depth, Load::Preserve);
        assert!(plan.depth_targets().eq([7]));
        assert_eq!(plan.images(), BTreeSet::from([7]));
    }

    #[test]
    fn actual_alias_rejects_sampling_even_with_different_handles() {
        let mut plan = RenderPlan::default();
        plan.push(&row(1, 8, 0, 0));
        assert!(!plan.sample(0, 91, true));
        assert_eq!(plan.samples(0)[0].image, 91);
        assert!(plan.samples(0)[0].aliases_target);
    }
    #[test]
    fn copy_and_internal_effect_dependencies_do_not_add_new_rejections() {
        let mut plan = RenderPlan::default();
        plan.push(&row(2, 4, 5, 0));
        plan.copy_alias(0, true);
        assert_eq!(plan.step(0).source, Some(4));
        assert_eq!(plan.step(0).target, Some(5));
        assert!(plan.step(0).source_aliases_target);
        plan.push(&row(13, 5, 1, 0));
        assert_eq!(plan.step(1).access, Access::Effect);
        assert!(plan.step(1).source_aliases_target);
    }
    #[test]
    fn ordered_reads_and_preserved_depth_are_independent() {
        let mut plan = RenderPlan::default();
        plan.push(&row(1, 4, 0, 0));
        assert!(plan.sample(0, 1, false));
        assert!(plan.sample(0, 2, false));
        plan.push(&row(7, 4, 5, 0));
        assert_eq!(
            plan.samples(0).iter().map(|r| r.image).collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert_eq!(plan.step(1).color, Load::Unused);
        assert_eq!(plan.step(1).depth, Load::Preserve);
        assert_eq!(plan.step(1).source, Some(4));
        assert_eq!(plan.step(1).target, Some(5));
    }
    #[test]
    fn reset_reuses_only_storage_and_discards_all_accepted_resource_handles() {
        let mut plan = RenderPlan::default();
        plan.reset(5);
        plan.push(&row(12, 5, 6, 1));
        plan.sample(0, 6, false);
        let capacity = plan.steps.capacity();
        plan.reset(8);
        assert!(plan.steps.is_empty() && plan.reads.is_empty());
        assert_eq!(plan.present(), 8);
        assert_eq!(plan.steps.capacity(), capacity);
    }
    fn sealed(rows: &[[u32; 40]], present: u32) -> RenderPlan {
        let mut plan = RenderPlan::default();
        plan.reset(present);
        for (index, r) in rows.iter().enumerate() {
            plan.push(r);
            if r[0] == 12 {
                assert!(plan.sample(index, r[2], false));
            }
        }
        plan.seal(rows, |id| id);
        plan
    }
    #[test]
    fn only_adjacent_full_depth_only_clear_can_fold_into_same_hud_target() {
        let hud = row(11, 7, 12, 0);
        let clear = row(0, 7, 2, 0);
        assert!(sealed(&[clear, hud], 7).clears_hud_depth(0));
        assert!(!sealed(&[clear], 7).clears_hud_depth(0));
        assert!(!sealed(&[clear, row(10, 7, 0, 0), hud], 7).clears_hud_depth(0));
        for other in [
            row(0, 8, 2, 0),
            row(0, 7, 1, 0),
            row(0, 7, 3, 0),
            row(1, 7, 2, 0),
        ] {
            assert!(!sealed(&[other, hud], 7).clears_hud_depth(0));
        }
    }
    #[test]
    fn only_adjacent_full_depth_clear_can_fold_into_dashboard() {
        let clear = row(0, 7, 2, 0);
        let normal = row(12, 7, 8, 1);
        let mut dash = normal;
        dash[8] = 1;
        assert!(sealed(&[clear, dash], 7).clears_quad_depth(0));
        assert!(!sealed(&[clear, normal, dash], 7).clears_quad_depth(0));
        assert!(!sealed(&[clear, row(11, 7, 12, 0)], 7).clears_quad_depth(0));
        for other in [row(0, 8, 2, 0), row(0, 7, 3, 0), row(1, 7, 2, 0)] {
            assert!(!sealed(&[other, dash], 7).clears_quad_depth(0));
        }
    }

    #[test]
    fn full_depth_clear_kills_only_unobserved_resolves() {
        let world = row(WORLD_WITH_DEPTH_RESOLVE, 7, 11, 0);
        let clear = row(0, 7, 2, 0);
        let rows = [
            row(0, 7, 3, 0),
            world,
            row(13, 7, 11, 0),
            row(23, 7, 0, 0),
            clear,
        ];
        let plan = sealed(&rows, 7);
        assert_eq!(plan.clear_elided(0), cfg!(not(target_arch = "wasm32")));
        assert!(plan.depth_overwritten(1));
        assert!(!plan.clear_elided(4));
        assert!(!sealed(&[world], 7).depth_overwritten(0));
        assert!(!sealed(&[world, row(0, 8, 2, 0)], 7).depth_overwritten(0));
        assert!(!sealed(&[world, row(0, 7, 1, 0)], 7).depth_overwritten(0));
        for barrier in [
            row(6, 7, 11, 2),
            row(7, 7, 8, 0),
            row(11, 7, 12, 0),
            row(1, 7, 0, 0),
            row(12, 7, 8, 0),
            row(23, 8, 0, 0),
        ] {
            assert!(!sealed(&[world, barrier, clear], 7).depth_overwritten(0));
        }
    }

    #[test]
    fn pure_color_clear_and_semantic_ui_never_claim_depth() {
        let rows = [row(0, 4, 1, 0), row(12, 4, 8, 2)];
        let plan = sealed(&rows, 4);
        assert_eq!(plan.depth_targets().collect::<Vec<_>>(), Vec::<u32>::new());
        assert!(!plan.raster_depth(0));
        assert_eq!(
            plan.lifetime(4).unwrap(),
            Lifetime {
                first: 0,
                last: 2,
                color: true,
                depth: false,
                sampled: true,
                retained: true,
            }
        );
        assert_eq!(plan.summary(), [2, 2, 2, 0, 1, 0]);
    }
    #[test]
    fn dashboard_mask_switches_keep_order_and_stop_before_depthless_quads() {
        let mut base = row(12, 4, 8, 1);
        base[6] = 3;
        base[8] = 1;
        let mut mask = base;
        mask[8] = 2;
        let normal = row(12, 4, 8, 1);
        let rows = [base, base, mask, base, normal];
        assert_eq!(
            super::super::ui_end(&rows, 0),
            if cfg!(target_arch = "wasm32") { 2 } else { 4 }
        );
        assert_eq!(
            super::super::ui_end(&rows, 2),
            if cfg!(target_arch = "wasm32") { 3 } else { 4 }
        );
        for (field, value) in [(0, 11), (1, 7), (6, 2), (8, 0)] {
            let mut barrier = mask;
            barrier[field] = value;
            assert_eq!(super::super::ui_end(&[base, barrier, mask], 0), 1);
        }
        let plan = sealed(&rows, 4);
        assert_eq!(plan.depth_targets().collect::<Vec<_>>(), [4]);
        assert_eq!(plan.step(2).depth, Load::Preserve);
        assert_eq!(plan.step(4).depth, Load::Unused);
    }
    #[test]
    fn mixed_generic_batch_keeps_depth_for_every_compatible_pipeline() {
        let mut depth = row(1, 4, 0, 0);
        depth[11] = 1;
        let rows = [
            row(0, 4, 1, 0),
            row(1, 4, 0, 0),
            row(8, 7, 0, 0),
            depth,
            row(1, 9, 0, 0),
        ];
        let plan = sealed(&rows, 9);
        assert!((0..4).all(|i| plan.raster_depth(i)));
        assert!(!plan.raster_depth(4));
        assert_eq!(plan.depth_targets().collect::<Vec<_>>(), vec![4]);
        assert_eq!(plan.summary()[4..], [1, 1]);
    }
    #[test]
    fn explicit_depth_clear_and_three_dimensional_hud_keep_persistent_depth() {
        let rows = [row(0, 4, 2, 0), row(11, 9, 7, 0), row(6, 12, 7, 0)];
        let plan = sealed(&rows, 4);
        assert_eq!(plan.depth_targets().collect::<Vec<_>>(), vec![4, 9, 12]);
        assert!(plan.lifetime(4).unwrap().retained);
        assert!(plan.lifetime(9).unwrap().depth);
    }
    #[test]
    fn fragment_depth_output_retains_the_original_depth_attachment() {
        let rows = [row(1, 4, 0, 0)];
        let mut plan = RenderPlan::default();
        plan.reset(4);
        plan.push(&rows[0]);
        plan.shader_depth_output(0);
        plan.seal(&rows, |id| id);
        assert!(plan.raster_depth(0));
        assert_eq!(plan.depth_targets().collect::<Vec<_>>(), vec![4]);
    }
    #[test]
    fn depth_copy_demands_both_source_and_destination_depth_only() {
        let plan = sealed(&[row(7, 4, 9, 0)], 9);
        assert_eq!(plan.depth_targets().collect::<Vec<_>>(), vec![4, 9]);
        let source = plan.lifetime(4).unwrap();
        assert!(source.depth && source.sampled && !source.color && source.retained);
        assert_eq!(plan.lifetime(9).unwrap().last, 1);
    }
    #[test]
    fn actual_owner_aliases_merge_last_reads_without_authorizing_discard() {
        let rows = [row(0, 4, 1, 0), row(12, 9, 8, 1)];
        let mut plan = RenderPlan::default();
        plan.reset(9);
        for r in rows {
            plan.push(&r);
        }
        assert!(plan.sample(1, 8, false));
        // The caller has compared actual Texture handles and interned 4/8 to
        // the same physical owner; the planner never derives this from IDs.
        plan.seal(&rows, |id| if id == 8 { 4 } else { id });
        assert_eq!(
            plan.lifetime(4).unwrap(),
            Lifetime {
                first: 0,
                last: 1,
                color: true,
                depth: false,
                sampled: true,
                retained: true,
            }
        );
        assert_eq!(plan.lifetime(9).unwrap().last, 2);
        assert_eq!(plan.summary()[1], 2);
        plan.reset(0);
        assert_eq!(plan.summary(), [0; 6]);
        assert!(plan.lifetime(4).is_none());
    }
    #[test]
    fn every_full_clear_mask_is_overwritten_by_each_clearing_world_mode() {
        for mode in [0, 1, 3, 4] {
            for flags in 0..=3 {
                let rows = [row(0, 7, flags, 0), row(6, 7, 3, mode)];
                let plan = sealed(&rows, 7);
                assert!(plan.clear_elided(0), "mode={mode}, flags={flags}");
                assert!(!plan.clear_elided(1));
                assert_eq!(plan.elided_full_clear_passes(), 1);
            }
        }
    }
    #[test]
    fn consecutive_discard_and_explicit_clears_keep_their_original_plan_contract() {
        let rows = [
            row(0, 7, 3, 0),
            row(0, 7, 1, 0),
            row(0, 7, 2, 0),
            row(0, 7, 0, 0),
            row(6, 7, 3, 4),
        ];
        let plan = sealed(&rows, 7);
        assert!((0..4).all(|index| plan.clear_elided(index)));
        assert_eq!(plan.elided_full_clear_passes(), 4);
        assert!(!plan.clear_elided(4));
        assert_eq!(plan.summary(), [5, 1, 1, 1, 2, 2]);
        assert_eq!(plan.depth_targets().collect::<Vec<_>>(), vec![7]);
        assert_eq!(
            plan.lifetime(7).unwrap(),
            Lifetime {
                first: 0,
                last: 5,
                color: true,
                depth: true,
                sampled: true,
                retained: true,
            }
        );
        assert!((0..4).all(|index| plan.step(index).access == Access::Clear));
        assert_eq!(plan.step(4).access, Access::World);
    }
    #[test]
    fn preserve_world_and_a_clear_without_a_following_world_remain_executable() {
        for flags in 0..=3 {
            let plan = sealed(&[row(0, 7, flags, 0), row(6, 7, 3, 2)], 7);
            assert!(!plan.clear_elided(0));
            assert_eq!(plan.elided_full_clear_passes(), 0);
        }
        let plan = sealed(&[row(0, 7, 3, 0)], 7);
        assert!(!plan.clear_elided(0));
        assert_eq!(plan.elided_full_clear_passes(), 0);
    }
    #[test]
    fn every_intervening_nonclear_command_breaks_elision_even_without_image_access() {
        // Includes vertex/index full and prefix snapshots, uploads, reads,
        // HUD/UI, effects and unlowered/unknown opcodes. None may be crossed.
        for op in (1..=20).chain(std::iter::once(u32::MAX)) {
            let barrier = if op == 6 {
                row(op, 9, 3, 2)
            } else {
                row(op, 9, 3, 0)
            };
            let rows = [row(0, 7, 3, 0), barrier, row(6, 7, 3, 4)];
            let plan = sealed(&rows, 7);
            assert!(!plan.clear_elided(0), "crossed opcode {op}");
            assert_eq!(plan.elided_full_clear_passes(), 0);
        }
    }
    #[test]
    fn different_targets_and_color_aliases_never_prove_the_same_image_owner() {
        let rows = [row(0, 7, 3, 0), row(6, 9, 3, 4)];
        let distinct = sealed(&rows, 9);
        assert!(!distinct.clear_elided(0));
        let mut aliased = RenderPlan::default();
        aliased.reset(9);
        for row in rows {
            aliased.push(&row);
        }
        aliased.seal(&rows, |_| 1);
        assert!(!aliased.clear_elided(0));
        assert_eq!(aliased.elided_full_clear_passes(), 0);
    }
    #[test]
    fn scoped_raster_clear_or_registered_read_cannot_become_a_dead_clear() {
        let plan = sealed(&[row(1, 7, 3, 0), row(6, 7, 3, 4)], 7);
        assert!(!plan.clear_elided(0));
        let rows = [row(0, 7, 3, 0), row(6, 7, 3, 4)];
        let mut read = RenderPlan::default();
        read.reset(7);
        for row in rows {
            read.push(&row);
        }
        assert!(read.sample(0, 9, false));
        read.seal(&rows, |id| id);
        assert!(!read.clear_elided(0));
    }
    #[test]
    fn reset_and_reseal_remove_old_execution_elisions_without_reusing_handles() {
        let rows = [row(0, 7, 3, 0), row(6, 7, 3, 4)];
        let mut plan = sealed(&rows, 7);
        assert_eq!(plan.elided_full_clear_passes(), 1);
        plan.reset(9);
        assert!(!plan.clear_elided(0));
        assert_eq!(plan.elided_full_clear_passes(), 0);
        let next = [row(0, 9, 3, 0), row(6, 9, 3, 2)];
        for row in next {
            plan.push(&row);
        }
        plan.seal(&next, |id| id);
        assert!(!plan.clear_elided(0));
        assert_eq!(plan.elided_full_clear_passes(), 0);
        assert!(plan.lifetime(7).is_none());
    }
}
