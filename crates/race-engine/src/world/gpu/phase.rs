//! The real P872 draw queue, ordered by native publication order.
//!
//! P872 performs its own transparent/depth/outline ordering before publication.
//! Bevy's phase therefore sorts by that ordinal; it must not substitute distance
//! sorting or material grouping. Only already-adjacent legal triangle batches
//! are combined by the existing exact-state batcher.
use bevy::{
    prelude::{Entity, Resource, World},
    render::{
        render_phase::{
            Draw, DrawError, DrawFunctionId, DrawFunctions, PhaseItem, PhaseItemExtraIndex,
            SortedPhaseItem, TrackedRenderPass,
        },
        sync_world::MainEntity,
    },
};
use std::ops::Range;

#[derive(Resource)]
pub(crate) struct PhaseDrawFunction(pub(crate) DrawFunctionId);

pub(super) struct ScenePhaseItem {
    pub(super) render_entity: Entity,
    pub(super) main_entity: MainEntity,
    pub(super) ordinal: usize,
    pub(super) phase: u8,
    pub(super) draw: super::draw_batches::Item,
    pub(super) draw_function: DrawFunctionId,
    pub(super) batch: Range<u32>,
    pub(super) extra: PhaseItemExtraIndex,
}
impl PhaseItem for ScenePhaseItem {
    const AUTOMATIC_BATCHING: bool = false;
    fn entity(&self) -> Entity {
        self.render_entity
    }
    fn main_entity(&self) -> MainEntity {
        self.main_entity
    }
    fn draw_function(&self) -> DrawFunctionId {
        self.draw_function
    }
    fn batch_range(&self) -> &Range<u32> {
        &self.batch
    }
    fn batch_range_mut(&mut self) -> &mut Range<u32> {
        &mut self.batch
    }
    fn extra_index(&self) -> PhaseItemExtraIndex {
        self.extra.clone()
    }
    fn batch_range_and_extra_index_mut(&mut self) -> (&mut Range<u32>, &mut PhaseItemExtraIndex) {
        (&mut self.batch, &mut self.extra)
    }
}
impl SortedPhaseItem for ScenePhaseItem {
    type SortKey = usize;
    fn sort_key(&self) -> usize {
        self.ordinal
    }
    fn indexed(&self) -> bool {
        true
    }
}

// Bevy advances by batch.len() after invoking the head. Normal phases
// always render in full. Drift submits opaque, translucent and display
// ranges independently and must be able to start and stop on any item.
pub(super) fn head_batch_len(count: usize, drift: bool) -> u32 {
    if drift {
        1
    } else {
        u32::try_from(count).unwrap_or(1)
    }
}

#[test]
fn callback_batches_visit_each_draw_once_without_crossing_drift_splits() {
    let visit = |drift, range: Range<usize>| {
        let mut draws = Vec::new();
        let mut start = range.start;
        while start < range.end {
            let len = if start == 0 {
                head_batch_len(7, drift) as usize
            } else {
                1
            };
            draws.extend(start..start + len);
            start += len;
        }
        draws
    };
    assert_eq!(head_batch_len(7, false), 7);
    assert_eq!(visit(false, 0..7), (0..7).collect::<Vec<_>>());
    for range in [0..0, 0..2, 2..5, 5..7, 7..7] {
        assert_eq!(visit(true, range.clone()), range.collect::<Vec<_>>());
    }
}

struct DrawSceneBatch;
impl Draw<ScenePhaseItem> for DrawSceneBatch {
    fn draw<'w>(
        &mut self,
        world: &'w World,
        pass: &mut TrackedRenderPass<'w>,
        view: Entity,
        item: &ScenePhaseItem,
    ) -> Result<(), DrawError> {
        debug_assert_eq!(view, item.render_entity);
        let scene = world.get::<super::GpuWorld>(item.render_entity).ok_or(
            DrawError::RenderCommandFailure("P872 prepared scene missing"),
        )?;
        let items = &scene.phases[usize::from(item.phase)].items;
        scene.encode_batch(
            world,
            pass,
            &items[item.ordinal..item.ordinal + item.batch.len()],
        )
    }
}

pub(crate) fn install_phases(world: &mut World) {
    let functions = DrawFunctions::<ScenePhaseItem>::default();
    let id = functions.write().add(DrawSceneBatch);
    world.insert_resource(functions);
    world.insert_resource(PhaseDrawFunction(id));
}
