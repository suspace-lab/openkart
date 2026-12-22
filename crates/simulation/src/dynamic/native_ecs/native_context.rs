//! Native dynamic/scene dependencies. No TLS lookup or component evacuation is
//! involved: the kernel borrows the same geometry, snapshot and Scene columns.
use super::*;
use crate::app_runtime::{physics::RayHit, Result as NativeResult};
use bevy_ecs::system::SystemParam;
type V = [f64; 3];

#[derive(SystemParam)]
pub struct DynamicParams<'w, 's> {
    geometry: ParamSet<
        'w,
        's,
        (
            Query<'w, 's, &'static mut Geometry>,
            Query<'w, 's, &'static mut Geometry, With<ObstacleActor>>,
        ),
    >,
    scenes: Query<'w, 's, &'static mut SceneColumns>,
    index: Option<Res<'w, GeometryIndex>>,
    scene_index: Option<Res<'w, SceneIndex>>,
    snapshot: Option<ResMut<'w, Snapshot>>,
    order: Option<Res<'w, Order>>,
    command: Option<ResMut<'w, Command>>,
}
impl DynamicParams<'_, '_> {
    fn geometry_entity(&self, handle: u32) -> Option<Entity> {
        self.index.as_deref()?.entity(handle)
    }
    fn with_geometry<R>(
        &mut self,
        handle: u32,
        invalid: R,
        run: impl FnOnce(&mut Dynamic) -> R,
    ) -> R {
        let Some(entity) = self.geometry_entity(handle) else {
            return invalid;
        };
        let mut query = self.geometry.p0();
        let Ok(mut geometry) = query.get_mut(entity) else {
            return invalid;
        };
        run(&mut geometry.value)
    }
    pub fn buffer(
        &mut self,
        domain: u32,
        kind: u32,
        handle: u32,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> NativeResult<Vec<f64>> {
        if domain == 6 {
            let snapshot = self
                .snapshot
                .as_deref_mut()
                .ok_or("Coordinator not configured")?;
            return match kind {
                0 => crate::app_runtime::exchange(&mut snapshot.0.io, offset, count, input),
                1 => crate::app_runtime::exchange(&mut snapshot.0.pending, offset, count, input),
                2 => crate::app_runtime::exchange(&mut snapshot.0.properties, offset, count, input),
                _ => Err("Unknown coordinator buffer"),
            };
        }
        if domain != 5 {
            return Err("Dynamic capacity configuration requires the cold ABI");
        }
        self.with_geometry(handle, Err("Stale dynamic owner"), |geometry| {
            geometry.exchange(kind, offset, count, input)
        })
    }
    pub fn ray(
        &mut self,
        handle: u32,
        origin: V,
        direction: V,
        walls: bool,
        latest_tie: bool,
    ) -> Result<Option<(usize, f64, V, V)>, i32> {
        let entity = self.geometry_entity(handle).ok_or(-21)?;
        let query = self.geometry.p0();
        let geometry = query.get(entity).map_err(|_| -21)?;
        Ok(geometry
            .value
            .simulation_ray(origin, direction, walls, latest_tie))
    }
    pub(crate) fn placement(&mut self, handle: u32, triangle: usize) -> Option<usize> {
        let entity = self.geometry_entity(handle)?;
        let query = self.geometry.p0();
        let geometry = query.get(entity).ok()?;
        geometry
            .value
            .placements
            .iter()
            .find_map(|&(end, id)| (triangle < end).then_some(id))
    }

    pub fn normals(&mut self, handle: u32, query: &[f64], output: &mut [V]) -> Result<usize, i32> {
        self.with_geometry(handle, Err(-21), |geometry| geometry.normals(query, output))
    }
    pub fn contact_records(
        &mut self,
        handle: u32,
        query: &[f64],
        output: &mut [[f64; 8]],
    ) -> Result<usize, i32> {
        self.with_geometry(handle, Err(-21), |geometry| {
            geometry.contact_records(query, output)
        })
    }
    pub fn dynamic_ray(
        &mut self,
        handle: u32,
        origin: V,
        direction: V,
    ) -> NativeResult<Option<RayHit>> {
        self.with_geometry(handle, Err("AI dynamic ray rejected"), |geometry| {
            geometry.native_ray(origin, direction).map(|hit| {
                hit.map(|(triangle, fraction, normal)| RayHit {
                    triangle,
                    fraction,
                    normal,
                    road: 0,
                })
            })
        })
    }
    pub fn dynamic_contacts(
        &mut self,
        handle: u32,
        query: &[f64; 15],
    ) -> NativeResult<Vec<super::super::NativeContact>> {
        self.with_geometry(
            handle,
            Err("AI dynamic contacts owner unavailable"),
            |geometry| geometry.native_contacts(query),
        )
    }
    pub fn obstacle_bounds(&mut self, handle: u32) -> NativeResult<(f64, V)> {
        self.with_geometry(handle, Err("Stale dynamic owner"), |geometry| {
            Ok((
                geometry.obstacle[obstacle_word::RADIUS],
                crate::v(&geometry.obstacle, obstacle_word::POSITION_X),
            ))
        })
    }
    pub fn obstacle_position(&mut self, position: V) -> NativeResult<()> {
        let snapshot = self
            .snapshot
            .as_deref_mut()
            .ok_or("Coordinator not configured")?;
        snapshot.0.set_position(position);
        Ok(())
    }
    pub fn prepare(&mut self, time: u32, paired: u32) -> i32 {
        self.prepare_positions(time, paired, &[])
    }
    pub(crate) fn prepare_positions(&mut self, time: u32, paired: u32, positions: &[V]) -> i32 {
        let Self {
            geometry,
            scenes,
            scene_index,
            snapshot,
            command,
            ..
        } = self;
        let (Some(index), Some(snapshot), Some(command)) = (
            scene_index.as_deref(),
            snapshot.as_deref_mut(),
            command.as_deref_mut(),
        ) else {
            return -1;
        };
        command.time = time;
        command.paired = paired;
        let readonly_scenes = scenes.as_readonly();
        command.result = prepare_rows(
            &mut geometry.p1(),
            &readonly_scenes,
            index,
            &mut snapshot.0,
            time,
            (paired, positions),
            command.actors,
        );
        if command.result >= 0 {
            command.prepares += 1;
        }
        command.result
    }
    pub fn update(&mut self, time: u32) -> i32 {
        let Self {
            geometry,
            scenes,
            scene_index,
            command,
            ..
        } = self;
        let (Some(index), Some(command)) = (scene_index.as_deref(), command.as_deref_mut()) else {
            return -1;
        };
        command.time = time;
        let readonly_scenes = scenes.as_readonly();
        command.result = update_rows(
            &mut geometry.p1(),
            &readonly_scenes,
            index,
            time,
            command.actors,
        );
        if command.result >= 0 {
            command.updates += 1;
        }
        command.result
    }
    pub(crate) fn publish_grid(&mut self, handles: &[u32], after: &[V]) -> NativeResult<()> {
        let order = self.order.as_deref().ok_or("Missing grid obstacles")?;
        let index = self.index.as_deref().ok_or("Missing geometry")?;
        let scratch = &mut self
            .snapshot
            .as_deref_mut()
            .ok_or("Missing obstacle scratch")?
            .0;
        let mut geometry = self.geometry.p0();
        for (&handle, &position) in handles.iter().zip(after) {
            scratch.set_position(position);
            if pair_rows(&geometry.as_readonly(), order, scratch) < 0 {
                return Err("Grid obstacle pair failed");
            }
            let entity = index.entity(handle).ok_or("Missing local snapshot")?;
            let mut target = geometry
                .get_mut(entity)
                .map_err(|_| "Stale local snapshot")?;
            commit_snapshot(&mut target.value, scratch);
        }
        // No vehicle reads the next publication until this world pass ends.
        let command = self
            .command
            .as_deref_mut()
            .ok_or("Missing obstacle command")?;
        command.pairs += 1;
        command.commits += 1;
        Ok(())
    }
    pub fn pair(&mut self) -> i32 {
        let Self {
            geometry,
            order,
            snapshot,
            command,
            ..
        } = self;
        let (Some(order), Some(snapshot), Some(command)) = (
            order.as_deref(),
            snapshot.as_deref_mut(),
            command.as_deref_mut(),
        ) else {
            return -1;
        };
        command.result = pair_rows(&geometry.p0().as_readonly(), order, &mut snapshot.0);
        if command.result >= 0 {
            command.pairs += 1;
        }
        command.result
    }
    pub fn commit(&mut self) -> i32 {
        let Self {
            geometry,
            order,
            snapshot,
            command,
            ..
        } = self;
        let (Some(order), Some(snapshot), Some(command)) = (
            order.as_deref(),
            snapshot.as_deref_mut(),
            command.as_deref_mut(),
        ) else {
            return -1;
        };
        command.result = commit_rows(&mut geometry.p0(), order, &mut snapshot.0);
        if command.result >= 0 {
            command.commits += 1;
        }
        command.result
    }
    pub fn update_road(&mut self, handle: u32, elapsed: u32, rebase: bool) -> i32 {
        let Some(entity) = self.geometry_entity(handle) else {
            return -1;
        };
        let mut query = self.geometry.p0();
        let Ok(mut geometry) = query.get_mut(entity) else {
            return -1;
        };
        if geometry.value.scene.is_none() {
            return -2;
        }
        let Some(index) = self.scene_index.as_deref() else {
            return -1;
        };
        let scenes = self.scenes.as_readonly();
        update_geometry_with_reader(
            &mut geometry.value,
            0,
            elapsed,
            rebase as u32,
            true,
            |handle, node| matrix(&scenes, index, handle, node),
        );
        0
    }
    pub fn scene_instance<R>(
        &mut self,
        handle: u32,
        run: impl FnOnce(&mut crate::scene::native::SceneInstance<'_>) -> NativeResult<R>,
    ) -> NativeResult<R> {
        let entity = self
            .scene_index
            .as_deref()
            .and_then(|index| index.entity(handle))
            .ok_or("Stale scene owner")?;
        let mut columns = self
            .scenes
            .get_mut(entity)
            .map_err(|_| "Stale scene owner")?;
        run(&mut columns.instance())
    }
    pub fn scene_buffer(
        &mut self,
        handle: u32,
        kind: u32,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> NativeResult<Vec<f64>> {
        self.scene_instance(handle, |scene| {
            scene.compat_buffer(kind, offset, count, input)
        })
    }
    pub fn scene_sample(&mut self, handle: u32, node: u32, time: f64) -> NativeResult<[f64; 16]> {
        self.scene_instance(handle, |scene| scene.sample(node, time))
    }
    pub fn scene_sample_authored_motion(
        &mut self,
        handle: u32,
        node: u32,
        age: f64,
    ) -> NativeResult<[f64; 16]> {
        self.scene_instance(handle, |scene| scene.sample_authored_motion(node, age))
    }
    pub fn scene_play(&mut self, handle: u32, time: f64) -> NativeResult<()> {
        self.scene_instance(handle, |scene| scene.play(time))
    }
    pub fn scene_client_matrix(&self, handle: u32, node: u32) -> Option<[f64; 16]> {
        self.scenes
            .get(self.scene_index.as_deref()?.entity(handle)?)
            .ok()?
            .client_matrix(node)
    }
    pub fn scene_matrix(&self, handle: u32, node: u32) -> Option<[f64; 16]> {
        self.scenes
            .get(self.scene_index.as_deref()?.entity(handle)?)
            .ok()?
            .matrix(node)
    }
}

// These stage loops are shared by the legacy schedules and NativeKernel. The
// original numeric kernels retain their exact rounding, partial writes, authored
// actor order, snapshot boundary and eight-pair cap.
pub(super) fn prepare_rows(
    geometry: &mut Query<&mut Geometry, With<ObstacleActor>>,
    scenes: &Query<&SceneColumns>,
    index: &SceneIndex,
    snapshot: &mut ObstacleWorld,
    time: u32,
    (paired, positions): (u32, &[V]),
    actors: usize,
) -> i32 {
    snapshot.pending_count = 0;
    snapshot.set_selected_count(0);
    if geometry.iter().count() != actors
        || geometry
            .iter()
            .any(|g| bounds(&g.value, scenes, index).is_none())
    {
        return -1;
    }
    let position = snapshot.position();
    let mut count = 0;
    for mut geometry in geometry.iter_mut() {
        let bounds = bounds(&geometry.value, scenes, index).unwrap();
        // Compute bounds once. Throttle only if every frozen anchor is far.
        let first = positions.first().unwrap_or(&position);
        let needed = prepare_actor_with_bounds(&mut geometry.value, time, paired, first, bounds);
        if needed
            || positions.iter().skip(1).any(|p| {
                !super::super::throttle_actor(&geometry.value.obstacle, time as f64, paired, p)
            })
        {
            geometry.value.obstacle[obstacle_word::UPDATE_REQUIRED] = 1.;
            count += 1;
        }
    }
    count
}
pub(super) fn update_rows(
    geometry: &mut Query<&mut Geometry, With<ObstacleActor>>,
    scenes: &Query<&SceneColumns>,
    index: &SceneIndex,
    time: u32,
    actors: usize,
) -> i32 {
    if geometry.iter().count() != actors
        || geometry
            .iter()
            .any(|g| !matrices_valid(&g.value, scenes, index))
    {
        return -1;
    }
    for mut geometry in geometry.iter_mut() {
        let dynamic = &mut *geometry.value;
        if dynamic.obstacle[obstacle_word::UPDATE_REQUIRED] == 0. {
            continue;
        }
        update_geometry_with_reader(
            dynamic,
            1,
            time.wrapping_sub(dynamic.obstacle[obstacle_word::GEOMETRY_TIME] as u32),
            0,
            true,
            |handle, node| matrix(scenes, index, handle, node),
        );
        finish_actor(dynamic, time as f64);
    }
    0
}
pub(super) fn pair_rows(
    geometry: &Query<&Geometry>,
    order: &Order,
    snapshot: &mut ObstacleWorld,
) -> i32 {
    let mut selected = 0;
    let mut count = 0;
    for (handle, entity) in &order.actors {
        if selected >= 8 {
            break;
        }
        let Ok(geometry) = geometry.get(*entity) else {
            return -1;
        };
        if pair_actor(
            &geometry.value,
            snapshot,
            *handle,
            &mut selected,
            &mut count,
        )
        .is_err()
        {
            return -1;
        }
    }
    snapshot.set_selected_count(selected);
    snapshot.pending_count = count;
    count as i32
}
pub(super) fn commit_rows(
    geometry: &mut Query<&mut Geometry>,
    order: &Order,
    snapshot: &mut ObstacleWorld,
) -> i32 {
    let Ok(mut geometry) = geometry.get_mut(order.snapshot) else {
        return -1;
    };
    commit_snapshot(&mut geometry.value, snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_ecs::system::SystemState;
    fn actor(shift: f64) -> Dynamic {
        let mut value = Dynamic {
            source: vec![0.; 25],
            properties: vec![0.; 2],
            geometry: vec![0.; 18],
            previous: vec![0.; 9],
            ready: vec![false],
            ids: vec![0],
            matrix_ids: vec![0],
            changes: vec![0],
            active: 1,
            ..Default::default()
        };
        value.source[..9].copy_from_slice(&[-1., -1., 0., 1., -1., 0., 0., 1., 0.]);
        value.source[9..].copy_from_slice(&[
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., shift, 0., 0., 1.,
        ]);
        value.obstacle[obstacle_word::BOUNDS].copy_from_slice(&[-1., -1., -1., 1., 1., 1.]);
        value.obstacle[obstacle_word::VELOCITY_FACTOR] = 3.;
        value.obstacle[obstacle_word::PRESS_MODE] = 0.125;
        value
    }
    fn snapshot() -> Dynamic {
        Dynamic {
            geometry: vec![0.; 36],
            properties: vec![0.; 4],
            ready: vec![false; 2],
            ids: vec![0; 2],
            matrix_ids: vec![0; 2],
            ..Default::default()
        }
    }
    fn coordinator() -> ObstacleWorld {
        ObstacleWorld {
            io: [0.; 32],
            pending: vec![0.; 36],
            properties: vec![0.; 4],
            pending_count: 0,
        }
    }
    fn setup() -> (World, [Entity; 3]) {
        let mut world = World::new();
        world.init_resource::<SceneIndex>();
        let entities = [
            world
                .spawn(Geometry {
                    value: Box::new(snapshot()),
                })
                .id(),
            world
                .spawn((
                    Geometry {
                        value: Box::new(actor(0.)),
                    },
                    ObstacleActor,
                ))
                .id(),
            world
                .spawn((
                    Geometry {
                        value: Box::new(actor(0.1)),
                    },
                    ObstacleActor,
                ))
                .id(),
        ];
        world.insert_resource(GeometryIndex {
            handles: entities.iter().copied().map(Some).collect(),
        });
        world.insert_resource(Snapshot(Box::new(coordinator())));
        world.insert_resource(Order {
            actors: vec![(1, entities[1]), (2, entities[2])],
            snapshot: entities[0],
        });
        world.insert_resource(Command {
            actors: 2,
            ..Default::default()
        });
        (world, entities)
    }
    #[test]
    fn road_reads_each_node_run_once_and_resamples_next_step() {
        let triangle = actor(0.);
        let mut road = Dynamic {
            source: triangle.source[..9].repeat(4),
            geometry: vec![0.; 4 * 18],
            previous: vec![0.; 4 * 9],
            ready: vec![false; 4],
            changes: vec![0; 4],
            matrix_ids: vec![2, 2, 5, 2],
            scene: Some((7, 2, true)),
            ..Default::default()
        };
        let mut unpacked = road.clone();
        unpacked.scene = None;
        unpacked.source = triangle.source.repeat(4);
        for shift in [0., 3.] {
            for (i, &node) in road.matrix_ids.iter().enumerate() {
                unpacked.source[i * 25 + 9 + 12] = f64::from(node) + shift;
            }
            update_geometry_with_reader(&mut unpacked, 0, 16, 0, false, |_, _| unreachable!());
            let mut reads = Vec::new();
            update_geometry_with_reader(&mut road, 0, 16, 0, true, |scene, node| {
                reads.push((scene, node));
                let mut matrix: [f64; 16] = triangle.source[9..].try_into().unwrap();
                matrix[12] = f64::from(node) + shift;
                Some(matrix)
            });
            assert_eq!(reads, [(7, 2), (7, 5), (7, 2)]);
            assert_eq!(road.geometry, unpacked.geometry);
            assert_eq!(road.previous, unpacked.previous);
            assert_eq!(road.query, unpacked.query);
            assert_eq!(road.changes, unpacked.changes);
        }
    }
    #[test]
    fn m4a_one_update_independent_local_snapshots() {
        let (mut world, entities) = setup();
        let handles = grid_snapshots(&mut world, 0, 8).unwrap();
        let mut state = SystemState::<DynamicParams>::new(&mut world);
        let far = [1000.; 3];
        let mut positions = [far; 8];
        positions[3] = [0.; 3];
        for (tick, near) in [(1000, 3), (1016, 5)] {
            let mut native = state.get_mut(&mut world);
            assert_eq!(
                native.prepare_positions(tick, (tick > 1000) as u32, &positions),
                2
            );
            assert_eq!(native.update(tick), 0);
            positions.fill(far);
            positions[near] = [0.; 3];
            native.publish_grid(&handles, &positions).unwrap();
            for (i, &handle) in handles.iter().enumerate() {
                let e = world.resource::<GeometryIndex>().entity(handle).unwrap();
                let g = world.get::<Geometry>(e).unwrap();
                assert_eq!(g.active_triangles(), if i == near { 2 } else { 0 });
                let hit = g.ray([0., 1., 0.], [0., -2., 0.], false, false);
                assert_eq!(hit.is_some(), i == near);
                if i == near {
                    assert_eq!(g.value.placements[..2], [(1, 1), (2, 2)]);
                }
            }
        }
        let c = world.resource::<Command>();
        assert_eq!([c.prepares, c.updates, c.pairs, c.commits], [2; 4]);
        let saved = GridState::capture(&world).unwrap();
        world.despawn(entities[2]);
        assert!(saved.validate(&world).is_err());
    }
    fn bits(a: &[f64], b: &[f64]) {
        assert_eq!(
            a.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            b.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );
    }
    #[test]
    fn native_dynamic_phases_borrow_actual_columns_without_tls_or_moving_boxes() {
        let (mut world, entities) = setup();
        assert!(!crate::ecs_storage::app_scope_active());
        let addresses = entities.map(|entity| {
            let g = world.get::<Geometry>(entity).unwrap();
            (&*g.value as *const Dynamic, g.value.geometry.as_ptr())
        });
        let mut expected = [actor(0.), actor(0.1)];
        let mut expected_snapshot = snapshot();
        let mut expected_coordinator = coordinator();
        for dynamic in &mut expected {
            assert!(prepare_actor_with_bounds(dynamic, 1000, 0, &[0.; 3], None));
            update_geometry_with_reader(dynamic, 1, 0, 0, true, |_, _| None);
            finish_actor(dynamic, 1000.);
        }
        let (mut selected, mut count) = (0, 0);
        for (index, dynamic) in expected.iter().enumerate() {
            pair_actor(
                dynamic,
                &mut expected_coordinator,
                index + 1,
                &mut selected,
                &mut count,
            )
            .unwrap();
        }
        expected_coordinator.set_selected_count(selected);
        expected_coordinator.pending_count = count;
        assert_eq!(
            commit_snapshot(&mut expected_snapshot, &mut expected_coordinator),
            2
        );
        let mut state = SystemState::<DynamicParams>::new(&mut world);
        {
            let mut native = state.get_mut(&mut world);
            native.obstacle_position([0.; 3]).unwrap();
            assert_eq!(native.prepare(1000, 0), 2);
            assert_eq!(native.update(1000), 0);
            assert_eq!(native.pair(), 2);
            assert_eq!(native.placement(0, 0), None);
            assert_eq!(native.commit(), 2);
            assert_eq!(native.placement(0, 0), Some(1));
            assert_eq!(native.placement(0, 1), Some(2));
            assert_eq!(native.placement(0, 2), None);
        }
        assert!(!crate::ecs_storage::app_scope_active());
        for (index, entity) in entities.iter().copied().enumerate() {
            let actual = &world.get::<Geometry>(entity).unwrap().value;
            let expected = if index == 0 {
                &expected_snapshot
            } else {
                &expected[index - 1]
            };
            bits(&actual.geometry, &expected.geometry);
            bits(&actual.properties, &expected.properties);
            bits(&actual.obstacle, &expected.obstacle);
            assert_eq!(
                (&**actual as *const Dynamic, actual.geometry.as_ptr()),
                addresses[index]
            );
        }
        let c = world.resource::<Command>();
        assert_eq!([c.prepares, c.updates, c.pairs, c.commits], [1; 4]);
        bits(&world.resource::<Snapshot>().0.io, &expected_coordinator.io);
    }
    #[test]
    fn native_queries_share_scratch_errors_and_reject_retired_entity_generations() {
        let (mut world, entities) = setup();
        let mut state = SystemState::<DynamicParams>::new(&mut world);
        {
            let mut native = state.get_mut(&mut world);
            assert_eq!(native.prepare(1000, 0), 2);
            assert_eq!(native.update(1000), 0);
            let hit = native
                .dynamic_ray(1, [0., 1., 0.], [0., -2., 0.])
                .unwrap()
                .unwrap();
            assert_eq!((hit.triangle, hit.fraction), (0, 0.5));
            assert_eq!(native.buffer(5, 2, 1, 6, 1, None).unwrap(), vec![0.5]);
            let query = [
                0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 10., 10., 10.,
            ];
            let mut records = [[0.; 8]; 1];
            assert_eq!(native.contact_records(1, &query, &mut records), Ok(1));
            assert_eq!(&records[0][6..], &[3., 0.125]);
            let mut invalid = query;
            invalid[0] = f64::INFINITY;
            assert_eq!(native.contact_records(1, &invalid, &mut records), Err(-2));
            assert_eq!(native.contact_records(1, &query, &mut []), Err(-22));
            assert_eq!(native.dynamic_contacts(1, &query).unwrap().len(), 1);
            let mut normals = [[0.; 3]; 1];
            assert_eq!(native.normals(1, &query, &mut normals), Ok(1));
            bits(&normals[0], &records[0][..3]);
            assert_eq!(native.update_road(1, 17, false), -2);
        }
        world.despawn(entities[1]);
        let replacement = world
            .spawn(Geometry {
                value: Box::new(actor(0.)),
            })
            .id();
        assert_eq!(replacement.index(), entities[1].index());
        assert_ne!(replacement, entities[1]);
        let mut native = state.get_mut(&mut world);
        assert_eq!(native.ray(1, [0.; 3], [0.; 3], true, false), Err(-21));
        assert_eq!(
            native.buffer(5, 1, 1, 0, 1, None),
            Err("Stale dynamic owner")
        );
        assert!(native.obstacle_bounds(2).is_ok());
    }
}
