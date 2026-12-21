//! Same-App geometry authority. Stable handles contain Entity IDs only; actual
//! arithmetic mutations are visible through Query<&mut Geometry>/ResMut.
use super::{
    commit_snapshot, finish_actor, obstacle_word, pair_actor, prepare_actor_with_bounds,
    update_geometry_with_reader, Dynamic, ObstacleWorld,
};
#[cfg(any(test, feature = "test-fixtures"))]
use crate::ecs_storage::with_world;
use crate::scene::{SceneColumns, SceneIndex};
use bevy_ecs::{prelude::*, schedule::ExecutorKind, world::WorldId};
mod grid;
pub(crate) use grid::{grid_snapshots, GridState};
mod native_context;
pub use native_context::DynamicParams;

#[derive(Component)]
pub struct Geometry {
    value: Box<Dynamic>,
}
impl Geometry {
    pub(crate) fn ray(
        &self,
        origin: [f64; 3],
        direction: [f64; 3],
        walls: bool,
        latest_tie: bool,
    ) -> Option<(usize, f64, [f64; 3], [f64; 3])> {
        self.value
            .simulation_ray(origin, direction, walls, latest_tie)
    }
    pub fn vertices(&self) -> &[f64] {
        &self.value.geometry
    }
    pub fn active_triangles(&self) -> usize {
        self.value.active
    }
    pub fn obstacle_state(&self) -> &[f64; obstacle_word::WORDS] {
        &self.value.obstacle
    }
}
#[derive(Resource, Default)]
pub struct GeometryIndex {
    handles: Vec<Option<Entity>>,
}
impl GeometryIndex {
    pub fn entity(&self, handle: u32) -> Option<Entity> {
        self.handles.get(handle as usize).copied().flatten()
    }
}
#[derive(Component)]
struct ObstacleActor;
#[derive(Resource)]
struct Snapshot(Box<ObstacleWorld>);
#[derive(Resource, Default, Clone)]
struct Command {
    time: u32,
    paired: u32,
    result: i32,
    warmup: bool,
    prepares: u32,
    updates: u32,
    pairs: u32,
    commits: u32,
    actors: usize,
}
#[derive(Resource, Clone, PartialEq)]
struct Order {
    actors: Vec<(usize, Entity)>,
    snapshot: Entity,
}

fn bounds(
    d: &Dynamic,
    scenes: &Query<&SceneColumns>,
    index: &SceneIndex,
) -> Option<Option<[f64; 7]>> {
    match d.scene {
        None => Some(None),
        Some((handle, node, convert)) => Some(Some(
            scenes
                .get(index.entity(handle)?)
                .ok()?
                .client_bounds(node, convert)?,
        )),
    }
}
fn matrix(
    scenes: &Query<&SceneColumns>,
    index: &SceneIndex,
    handle: u32,
    node: u32,
) -> Option<[f64; 16]> {
    scenes.get(index.entity(handle)?).ok()?.client_matrix(node)
}
fn matrices_valid(d: &Dynamic, scenes: &Query<&SceneColumns>, index: &SceneIndex) -> bool {
    d.obstacle[obstacle_word::UPDATE_REQUIRED] == 0.
        || d.matrix_ids.iter().all(|node| match d.scene {
            Some((handle, _, _)) => matrix(scenes, index, handle, *node).is_some(),
            None => (*node as usize) < d.ready.len(),
        })
}
fn prepare_system(
    mut geometry: Query<&mut Geometry, With<ObstacleActor>>,
    scenes: Query<&SceneColumns>,
    index: Res<SceneIndex>,
    mut snapshot: ResMut<Snapshot>,
    mut c: ResMut<Command>,
) {
    if c.warmup {
        return;
    }
    c.result = native_context::prepare_rows(
        &mut geometry,
        &scenes,
        &index,
        &mut snapshot.0,
        c.time,
        (c.paired, &[]),
        c.actors,
    );
    if c.result >= 0 {
        c.prepares += 1;
    }
}
fn update_system(
    mut geometry: Query<&mut Geometry, With<ObstacleActor>>,
    scenes: Query<&SceneColumns>,
    index: Res<SceneIndex>,
    mut c: ResMut<Command>,
) {
    if c.warmup {
        return;
    }
    c.result = native_context::update_rows(&mut geometry, &scenes, &index, c.time, c.actors);
    if c.result >= 0 {
        c.updates += 1;
    }
}
// Indexed authored order and the eight-pair cap define pairing. Preserve tie
// and disposal order, phase sequencing and finite behavior when changing the
// join strategy.
fn pair_system(
    geometry: Query<&Geometry>,
    order: Res<Order>,
    mut snapshot: ResMut<Snapshot>,
    mut c: ResMut<Command>,
) {
    if c.warmup {
        return;
    }
    c.result = native_context::pair_rows(&geometry, &order, &mut snapshot.0);
    if c.result >= 0 {
        c.pairs += 1;
    }
}
fn commit_system(
    mut geometry: Query<&mut Geometry>,
    order: Res<Order>,
    mut snapshot: ResMut<Snapshot>,
    mut c: ResMut<Command>,
) {
    if c.warmup {
        return;
    }
    c.result = native_context::commit_rows(&mut geometry, &order, &mut snapshot.0);
    if c.result >= 0 {
        c.commits += 1;
    }
}
pub(super) struct SnapshotHandle {
    world: WorldId,
}
impl SnapshotHandle {
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(super) fn with_mut<R>(&self, action: impl FnOnce(&mut ObstacleWorld) -> R) -> R {
        with_world(|world| self.with_mut_in(world, action))
    }

    pub(super) fn with_mut_in<R>(
        &self,
        world: &mut World,
        action: impl FnOnce(&mut ObstacleWorld) -> R,
    ) -> R {
        assert_eq!(world.id(), self.world, "Foreign obstacle snapshot");
        action(&mut world.resource_mut::<Snapshot>().0)
    }
}
pub(super) struct Owners {
    handles: Vec<Option<Entity>>,
    world: Option<WorldId>,
    registered: bool,
    prepare_schedule: Option<Schedule>,
    update_schedule: Option<Schedule>,
    pair_schedule: Option<Schedule>,
    commit_schedule: Option<Schedule>,
    #[cfg(any(test, feature = "test-fixtures"))]
    road_state: Option<RoadState>,
}
#[cfg(any(test, feature = "test-fixtures"))]
type RoadState = bevy_ecs::system::SystemState<(
    Query<'static, 'static, &'static mut Geometry>,
    Query<'static, 'static, &'static SceneColumns>,
    Res<'static, SceneIndex>,
)>;
impl Owners {
    pub fn new() -> Self {
        Self {
            handles: Vec::new(),
            world: None,
            registered: false,
            prepare_schedule: None,
            update_schedule: None,
            pair_schedule: None,
            commit_schedule: None,
            #[cfg(any(test, feature = "test-fixtures"))]
            road_state: None,
        }
    }
    pub fn len(&self) -> usize {
        self.handles.len()
    }
    pub fn has_live(&self) -> bool {
        self.handles.iter().any(Option::is_some)
    }
    fn checked(&self, world: &World) {
        assert_eq!(self.world, Some(world.id()), "Foreign geometry World");
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn capacity(&self, id: usize) -> Option<usize> {
        with_world(|world| self.capacity_in(world, id))
    }
    pub(super) fn capacity_in(&self, w: &World, id: usize) -> Option<usize> {
        let entity = self.handles.get(id).copied().flatten()?;
        self.checked(w);
        Some(w.get::<Geometry>(entity)?.value.ready.len())
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn with_mut<R>(
        &mut self,
        id: usize,
        invalid: R,
        action: impl FnOnce(&mut Dynamic) -> R,
    ) -> R {
        with_world(|world| self.with_mut_in(world, id, invalid, action))
    }
    pub(super) fn with_mut_in<R>(
        &self,
        w: &mut World,
        id: usize,
        invalid: R,
        action: impl FnOnce(&mut Dynamic) -> R,
    ) -> R {
        let Some(entity) = self.handles.get(id).copied().flatten() else {
            return invalid;
        };
        self.checked(w);
        match w.get_mut::<Geometry>(entity) {
            Some(mut g) => action(&mut g.value),
            None => invalid,
        }
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn despawn(&mut self, id: usize) -> bool {
        with_world(|world| self.despawn_in(world, id))
    }
    pub(super) fn despawn_in(&mut self, w: &mut World, id: usize) -> bool {
        let Some(entity) = self.handles.get_mut(id).and_then(Option::take) else {
            return false;
        };
        self.checked(w);
        w.resource_mut::<GeometryIndex>().handles[id] = None;
        w.despawn(entity)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn configure_actors(
        &mut self,
        snapshot: usize,
        first: usize,
        count: usize,
        state: Box<ObstacleWorld>,
    ) -> Result<SnapshotHandle, ()> {
        with_world(|world| self.configure_actors_in(world, snapshot, first, count, state))
    }

    pub(super) fn configure_actors_in(
        &mut self,
        world: &mut World,
        snapshot: usize,
        first: usize,
        count: usize,
        state: Box<ObstacleWorld>,
    ) -> Result<SnapshotHandle, ()> {
        self.checked(world);
        for id in first..first + count {
            world
                .entity_mut(self.handles[id].ok_or(())?)
                .insert(ObstacleActor);
        }
        world.insert_resource(Snapshot(state));
        world.insert_resource(Order {
            actors: (first..first + count)
                .map(|id| (id, self.handles[id].unwrap()))
                .collect(),
            snapshot: self.handles[snapshot].ok_or(())?,
        });
        // Deferred optimization (ecs-obstacle-parallel): execution is synchronous
        // and single-threaded with no worker executor. Disjoint queries expose access
        // for scheduling; threads require worker/alias/order proofs and
        // measured benefit first (not yet measured), never extra Worlds.
        let mut prepare = Schedule::default();
        prepare
            .set_executor_kind(ExecutorKind::SingleThreaded)
            .add_systems(prepare_system);
        let mut update = Schedule::default();
        update
            .set_executor_kind(ExecutorKind::SingleThreaded)
            .add_systems(update_system);
        let mut pair = Schedule::default();
        pair.set_executor_kind(ExecutorKind::SingleThreaded)
            .add_systems(pair_system);
        let mut commit = Schedule::default();
        commit
            .set_executor_kind(ExecutorKind::SingleThreaded)
            .add_systems(commit_system);
        for schedule in [&mut prepare, &mut update, &mut pair, &mut commit] {
            schedule.initialize(world).map_err(|_| ())?;
        }
        {
            let mut c = world.resource_mut::<Command>();
            c.warmup = true;
            c.actors = count;
        }
        for schedule in [&mut prepare, &mut update, &mut pair, &mut commit] {
            schedule.run(world);
        }
        world.resource_mut::<Command>().warmup = false;

        self.prepare_schedule = Some(prepare);
        self.update_schedule = Some(update);
        self.pair_schedule = Some(pair);
        self.commit_schedule = Some(commit);
        Ok(SnapshotHandle { world: world.id() })
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn prepare(&mut self, time: u32, paired: u32) -> i32 {
        with_world(|world| self.prepare_in(world, time, paired))
    }
    pub(super) fn prepare_in(&mut self, w: &mut World, time: u32, paired: u32) -> i32 {
        let Some(schedule) = self.prepare_schedule.as_mut() else {
            return -1;
        };
        {
            let mut c = w.resource_mut::<Command>();
            c.time = time;
            c.paired = paired;
        }
        schedule.run(w);
        w.resource::<Command>().result
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn update(&mut self, time: u32) -> i32 {
        with_world(|world| self.update_in(world, time))
    }
    pub(super) fn update_in(&mut self, w: &mut World, time: u32) -> i32 {
        let Some(s) = self.update_schedule.as_mut() else {
            return -1;
        };
        w.resource_mut::<Command>().time = time;
        s.run(w);
        w.resource::<Command>().result
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn pair(&mut self) -> i32 {
        with_world(|world| self.pair_in(world))
    }
    pub(super) fn pair_in(&mut self, w: &mut World) -> i32 {
        let Some(s) = self.pair_schedule.as_mut() else {
            return -1;
        };
        s.run(w);
        w.resource::<Command>().result
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn commit(&mut self) -> i32 {
        with_world(|world| self.commit_in(world))
    }
    pub(super) fn commit_in(&mut self, w: &mut World) -> i32 {
        let Some(s) = self.commit_schedule.as_mut() else {
            return -1;
        };
        s.run(w);
        w.resource::<Command>().result
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn update_road(&mut self, id: usize, elapsed: u32, rebase: bool) -> i32 {
        with_world(|world| self.update_road_in(world, id, elapsed, rebase))
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(super) fn update_road_in(
        &mut self,
        w: &mut World,
        id: usize,
        elapsed: u32,
        rebase: bool,
    ) -> i32 {
        let Some(entity) = self.handles.get(id).copied().flatten() else {
            return -1;
        };
        self.checked(w);
        // SystemState describes disjoint component access, rather than
        // borrowing World again from an inner geometry mutation.
        let state = self.road_state.get_or_insert_with(|| RoadState::new(w));
        let (mut geometry, scenes, index) = state.get_mut(w);
        let Ok(mut g) = geometry.get_mut(entity) else {
            return -1;
        };
        if g.value.scene.is_none() {
            return -2;
        }
        update_geometry_with_reader(
            &mut g.value,
            0,
            elapsed,
            rebase as u32,
            true,
            |handle, node| matrix(&scenes, &index, handle, node),
        );
        0
    }
    pub(crate) fn release_in_world(&mut self, world: &mut World) {
        if !self.registered {
            return;
        }
        self.checked(world);
        self.registered = false;
        for entity in self.handles.drain(..).flatten() {
            world.despawn(entity);
        }
        world.remove_resource::<GeometryIndex>();
        world.remove_resource::<Snapshot>();
        world.remove_resource::<Order>();
        world.remove_resource::<Command>();
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn stat(&self, kind: u32) -> u32 {
        with_world(|world| self.stat_in(world, kind))
    }
    pub(super) fn stat_in(&self, w: &World, kind: u32) -> u32 {
        if kind == 0 {
            return self.handles.iter().filter(|e| e.is_some()).count() as u32;
        }
        if self.handles.is_empty() {
            return 0;
        }
        let c = w.resource::<Command>();
        match kind {
            1 => c.actors as u32,
            2 => c.prepares,
            3 => c.updates,
            4 => c.pairs,
            5 => c.commits,
            _ => 0,
        }
    }
}
impl Owners {
    pub(super) fn install(w: &mut World, rows: impl IntoIterator<Item = Option<Dynamic>>) -> Self {
        let mut out = Self::new();
        out.world = Some(w.id());
        out.registered = true;
        for value in rows {
            out.handles.push(value.map(|value| {
                w.spawn(Geometry {
                    value: Box::new(value),
                })
                .id()
            }));
        }
        w.insert_resource(GeometryIndex {
            handles: out.handles.clone(),
        });
        w.insert_resource(Command::default());
        out
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
impl FromIterator<Option<Dynamic>> for Owners {
    fn from_iter<T: IntoIterator<Item = Option<Dynamic>>>(iter: T) -> Self {
        with_world(|world| Self::install(world, iter))
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
impl Drop for Owners {
    fn drop(&mut self) {
        if !self.registered {
            return;
        }
        // Normal reset/disposal is scoped. At TLS teardown the actual World
        // owns and drops the components; cached identities own no payload.
        if !crate::ecs_storage::app_scope_active() {
            return;
        }
        with_world(|world| self.release_in_world(world));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn actor(id: usize) -> Dynamic {
        let mut d = Dynamic {
            source: vec![0.; 25],
            geometry: vec![0.; 18],
            previous: vec![0.; 9],
            ready: vec![false],
            properties: vec![0.; 2],
            ids: vec![0],
            matrix_ids: vec![0],
            changes: vec![0],
            active: 1,
            ..Default::default()
        };
        d.source[..9].copy_from_slice(&[-1., 0., -1., 1., 0., -1., 0., 0., 1.]);
        d.source[9..].copy_from_slice(&[
            1.,
            0.,
            0.,
            0.,
            0.,
            1.,
            0.,
            0.,
            0.,
            0.,
            1.,
            0.,
            id as f64 * 0.01,
            0.,
            0.,
            1.,
        ]);
        d.obstacle[obstacle_word::BOUNDS_KIND] = 0.;
        d.obstacle[obstacle_word::BOUNDS].copy_from_slice(&[-1., -1., -1., 1., 1., 1.]);
        d
    }
    fn bits(a: &[f64], b: &[f64]) {
        assert_eq!(
            a.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            b.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );
    }
    #[test]
    fn direct_queries_match_ordered_kernel_and_keep_authored_pair_cap_and_box_addresses() {
        let mut world = World::new();
        crate::app_runtime::in_world(&mut world, || {
            with_world(|w| {
                w.init_resource::<SceneIndex>();
            });
            let references = (1..=10).map(actor).collect::<Vec<_>>();
            let mut refs = references.clone();
            let mut snapshot = Dynamic {
                geometry: vec![0.; 10 * 18],
                properties: vec![0.; 10 * 2],
                ready: vec![false; 10],
                ..Default::default()
            };
            snapshot.active = 0;
            let mut owners: Owners = std::iter::once(Some(snapshot))
                .chain(references.into_iter().map(Some))
                .collect();
            let addresses = (1..=10)
                .map(|id| owners.with_mut(id, 0, |d| d.geometry.as_ptr() as usize))
                .collect::<Vec<_>>();
            let handle = owners
                .configure_actors(
                    0,
                    1,
                    10,
                    Box::new(ObstacleWorld {
                        io: [0.; 32],
                        pending: vec![0.; 180],
                        properties: vec![0.; 20],
                        pending_count: 0,
                    }),
                )
                .unwrap();
            for time in [100u32, 117, 134] {
                let position = [-0., 0., 0.];
                handle.with_mut(|s| s.set_position(position));
                for d in &mut refs {
                    super::super::prepare_actor(d, time, 0, &position);
                    super::super::update_actor(d, time);
                }
                assert_eq!(owners.prepare(time, 0), 10);
                assert_eq!(owners.update(time), 0);
                for (index, expected) in refs.iter().enumerate() {
                    owners.with_mut(index + 1, (), |actual| {
                        bits(&actual.obstacle, &expected.obstacle);
                        bits(&actual.geometry, &expected.geometry);
                        bits(&actual.query, &expected.query);
                        assert_eq!(actual.ready, expected.ready);
                        assert_eq!(actual.geometry.as_ptr() as usize, addresses[index]);
                    });
                }
                assert_eq!(owners.pair(), 8);
                handle.with_mut(|s| {
                    assert_eq!(&s.io[4..12], &[1., 2., 3., 4., 5., 6., 7., 8.]);
                    assert_eq!(s.pending_count, 8);
                });
                assert_eq!(owners.commit(), 8);
                owners.with_mut(0, (), |d| {
                    assert_eq!(d.active, 8);
                    for (index, expected) in refs.iter().take(8).enumerate() {
                        bits(&d.geometry[index * 18..index * 18 + 18], &expected.geometry);
                    }
                });
            }
            let entity = with_world(|w| w.resource::<GeometryIndex>().entity(1).unwrap());
            with_world(|w| {
                let mut query = w.query::<&mut Geometry>();
                query.get_mut(w, entity).unwrap().value.obstacle[obstacle_word::PRESS_MODE] = 17.;
            });
            owners.with_mut(1, (), |d| {
                assert_eq!(d.obstacle[obstacle_word::PRESS_MODE], 17.)
            });
            assert!(owners.despawn(1));
            assert_eq!(owners.with_mut(1, -77, |_| 0), -77);
            drop(owners);
            with_world(|w| {
                assert_eq!(w.query::<&Geometry>().iter(w).count(), 0);
                assert!(!w.contains_resource::<Snapshot>());
            });
        });
    }
}
