//! Independent old ABI choreography against the resident typed scene path.
use super::*;

fn scoped(run: impl FnOnce()) {
    let mut world = bevy_ecs::world::World::new();
    crate::app_runtime::in_world(&mut world, || {
        crate::app_runtime::prepare();
        app_reset();
        run();
        app_reset();
    });
}

#[test]
fn owned_pose_targets_follow_animated_parents_restore_authored_and_reject_other_writers() {
    let mut world = bevy_ecs::world::World::new();
    let id = crate::app_runtime::in_world(&mut world, || {
        crate::app_runtime::prepare();
        fixture(false)
    });
    let entity = world.resource::<SceneIndex>().entity(id).unwrap();
    let mut columns = world.get_mut::<SceneColumns>(entity).unwrap();
    let serialized = columns.scene.serialized.clone();
    let mut target = IDENTITY;
    target[12..15].copy_from_slice(&[10., 20., 30.]);
    {
        let mut scene = columns.instance();
        // Root override must propagate to children as well as the final draw.
        scene
            .pose_override(7, 0, Some(native::ScenePose::World(target)))
            .unwrap();
        assert!(scene
            .pose_override(8, 0, Some(native::ScenePose::Local(IDENTITY)))
            .is_err());
        assert!(scene.pose_override(8, 0, None).is_err());
        let mut bad = target;
        bad[0] = f64::NAN;
        assert!(scene
            .pose_override(7, 0, Some(native::ScenePose::World(bad)))
            .is_err());
        scene.prepare_frame(3, None, &input(0., false)).unwrap();
        assert_eq!(scene.hierarchy().status, 0);
    }
    assert_eq!(&columns.matrix(0).unwrap()[12..15], &[10., 20., 30.]);
    assert_eq!(&columns.matrix(1).unwrap()[12..15], &[11., 20., 30.]);
    assert_eq!(&columns.matrix(2).unwrap()[12..15], &[10., 22., 30.]);
    let mut moving = input(20., false);
    moving.graphics_parent[12] = 100.;
    {
        let mut scene = columns.instance();
        scene.prepare_frame(3, None, &moving).unwrap();
        assert_eq!(scene.hierarchy().status, 0);
    }
    assert_eq!(
        &columns.matrix(0).unwrap()[12..15],
        &[10., 20., 30.],
        "world target cancels current parent motion"
    );
    {
        let mut scene = columns.instance();
        scene.release_pose_owner(8);
        scene.release_pose_owner(7);
        scene.prepare_frame(3, None, &moving).unwrap();
        assert_eq!(scene.hierarchy().status, 0);
    }
    assert_eq!(&columns.matrix(1).unwrap()[12..15], &[101., 0., 0.]);
    assert_eq!(
        columns.scene.serialized, serialized,
        "restore uses current authored animation, not a stale saved matrix"
    );
    columns
        .instance()
        .pose_override(7, 0, Some(native::ScenePose::World(target)))
        .unwrap();
    drop(columns);
    let cloned = crate::app_runtime::in_world(&mut world, || app_clone(id).unwrap());
    let clone_entity = world.resource::<SceneIndex>().entity(cloned).unwrap();
    assert!(
        world
            .get::<SceneColumns>(clone_entity)
            .unwrap()
            .scene
            .pose_overrides
            .is_empty(),
        "template clone cannot inherit a live writer"
    );
    assert!(
        !world
            .get::<SceneColumns>(entity)
            .unwrap()
            .scene
            .pose_overrides
            .is_empty(),
        "cloning leaves original writer intact"
    );
}

#[test]
fn scene_columns_are_the_actual_ecs_owner_and_direct_phase_needs_no_core_scope() {
    #[derive(bevy_ecs::prelude::Component)]
    struct OtherAspect;
    let mut world = bevy_ecs::world::World::new();
    let (old, typed) = crate::app_runtime::in_world(&mut world, || {
        crate::app_runtime::prepare();
        app_reset();
        let old = fixture(false);
        (old, app_clone(old).unwrap())
    });
    let entity = world.resource::<SceneIndex>().entity(typed).unwrap();
    assert_eq!(world.query::<&SceneColumns>().iter(&world).count(), 2);
    let io_address = world.get::<SceneColumns>(entity).unwrap().scene.io.as_ptr();
    let meta_address = world
        .get::<SceneColumns>(entity)
        .unwrap()
        .scene
        .meta
        .as_ptr();
    let old_entity = world.resource::<SceneIndex>().entity(old).unwrap();
    assert_ne!(
        meta_address,
        world
            .get::<SceneColumns>(old_entity)
            .unwrap()
            .scene
            .meta
            .as_ptr()
    );
    world.entity_mut(entity).insert(OtherAspect);
    assert_eq!(
        io_address,
        world.get::<SceneColumns>(entity).unwrap().scene.io.as_ptr()
    );
    assert_eq!(
        meta_address,
        world
            .get::<SceneColumns>(entity)
            .unwrap()
            .scene
            .meta
            .as_ptr()
    );
    world.clear_trackers();
    let input = input(17., false);
    let mut visible = Vec::new();
    let mut matrices = Vec::new();
    let mut events = Vec::new();
    // A real ECS query drives the component in the actual World. APP_LOAN is
    // false here: any accidental World/TLS entry would panic in this test.
    {
        let mut query = world.query::<(&mut SceneColumns, &OtherAspect)>();
        let (mut columns, _) = query.get_mut(&mut world, entity).unwrap();
        let mut instance = columns.instance();
        instance.prepare_frame(3, Some(&[1.; 3]), &input).unwrap();
        assert_eq!(instance.hierarchy().status, 0);
        assert_eq!(
            instance.cull_collect(Some(0.), Some(&mut events)).unwrap(),
            0
        );
        instance
            .publish_view_into(
                native::SceneViewVisibility {
                    source_visible: true,
                    parents: &[-1, 0, 0],
                    enabled: &[1.; 3],
                },
                &mut visible,
                &mut matrices,
            )
            .unwrap();
    }
    let changed = world
        .query_filtered::<bevy_ecs::entity::Entity, bevy_ecs::prelude::Changed<SceneColumns>>()
        .iter(&world)
        .collect::<Vec<_>>();
    assert!(changed.contains(&entity));
    crate::app_runtime::in_world(&mut world, || {
        old_prepare(old, 3, Some(&[1.; 3]), &input).unwrap();
        assert_eq!(scene_command_for(old, 0), 0);
        let mut old_events = Vec::new();
        assert_eq!(old_cull(old, Some(0.), &mut old_events).unwrap(), 0);
        assert_eq!(events, old_events);
        equal_scenes(old, typed);
        assert_eq!(ecs_entities(0), 2);
        assert_eq!(ecs_entities(1), 0);
    });
    let columns = world.get::<SceneColumns>(entity).unwrap();
    exact(&columns.matrix(0).unwrap(), &matrices[..16]);
    assert!(columns.client_matrix(0).is_some());
    assert!(columns.client_bounds(0, true).is_some());
    assert_eq!(columns.matrix(3), None);
    assert_eq!(columns.client_matrix(3), None);
    crate::app_runtime::in_world(&mut world, || {
        assert_eq!(scene_select(typed), 0);
        scene_dispose();
        assert_eq!(scene_select(typed), -1);
    });
    assert!(world.get::<SceneColumns>(entity).is_none());
    let fresh = crate::app_runtime::in_world(&mut world, || {
        app_reset();
        assert_eq!(scene_create(1, 0, 0, 0, 0, 1), 0);
        0
    });
    assert_ne!(
        world.resource::<SceneIndex>().entity(fresh).unwrap(),
        entity
    );
    assert!(world.get::<SceneColumns>(entity).is_none());
    crate::app_runtime::in_world(&mut world, app_reset);
    assert_eq!(world.query::<&SceneColumns>().iter(&world).count(), 0);
}
fn fixture(billboard: bool) -> u32 {
    let id = scene_create(3, 2, 0, 0, 0, 1) as u32;
    let mut metadata = vec![0.; 36];
    metadata[..3].copy_from_slice(&[-1., 0., 0.]);
    metadata[3..6].copy_from_slice(&[0., 2., 2.]);
    metadata[6..9].fill(2.);
    metadata[9..12].fill(-1.);
    metadata[24..27].fill(3.);
    metadata[28] = u8::from(billboard) as f64;
    app_buffer(0, id, 0, 36, Some(&metadata)).unwrap();
    app_buffer(1, id, 0, 2, Some(&[1., 2.])).unwrap();
    let mut flags = vec![0.; 24];
    flags[..3].fill(1.);
    flags[21..24].fill(1.);
    app_buffer(2, id, 0, 24, Some(&flags)).unwrap();
    let mut input = vec![0.; 96];
    for i in 0..3 {
        input[i * 32 + 17..i * 32 + 23].copy_from_slice(&[-1., -1., -1., 1., 1., 1.]);
    }
    input[32 + 23] = 3.;
    app_buffer(3, id, 0, 96, Some(&input)).unwrap();
    let mut local = IDENTITY.repeat(3);
    local[16 + 12] = 1.;
    local[32 + 13] = 2.;
    app_buffer(4, id, 0, 48, Some(&local)).unwrap();
    assert_eq!(scene_select(id), 0);
    assert_eq!(scene_seal(), 0);
    id
}
fn input(time: f64, camera: bool) -> native::SceneFrameInput {
    let mut parent = IDENTITY;
    parent[12] = 3.;
    parent[13] = -0.;
    let mut camera_world = IDENTITY;
    camera_world[14] = 10.;
    native::SceneFrameInput {
        time,
        force_hierarchy: 1.,
        camera_available: true,
        cull_camera: camera,
        occlusion: -0.,
        client_parent: IDENTITY,
        graphics_parent: parent,
        billboard_camera: [[1., -0., 0.], [0., 1., 0.], [0., 0., 1.], [5., 6., 10.]],
        camera_world,
        frustum: [1., 1., 0.1, 1000.],
        eye: [0., 0., 10.],
    }
}
fn old_io(input: &native::SceneFrameInput) -> [f64; 96] {
    let mut io = [0.; 96];
    io[0] = input.time;
    io[1] = input.force_hierarchy;
    io[2] = if input.camera_available { 1. } else { 0. };
    io[3] = if input.cull_camera { 1. } else { 0. };
    io[4] = input.occlusion;
    io[8..24].copy_from_slice(&input.client_parent);
    io[24..40].copy_from_slice(&input.graphics_parent);
    for (i, axis) in input.billboard_camera.iter().enumerate() {
        io[40 + i * 3..43 + i * 3].copy_from_slice(axis);
    }
    io[52..68].copy_from_slice(&input.camera_world);
    io[68..72].copy_from_slice(&input.frustum);
    io[72..75].copy_from_slice(&input.eye);
    io
}
fn exact(actual: &[f64], expected: &[f64]) {
    assert_eq!(
        actual.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        expected.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );
}
fn equal_scenes(a: u32, b: u32) {
    for (kind, count) in [
        (0, 36),
        (1, 2),
        (2, 24),
        (3, 96),
        (4, 48),
        (5, 48),
        (6, 48),
        (7, 48),
        (8, 48),
        (9, 48),
        (10, 21),
        (11, 3),
        (12, 30),
        (16, 96),
        (17, 3),
        (18, 3),
        (19, 6),
    ] {
        exact(
            &app_buffer(kind, a, 0, count, None).unwrap(),
            &app_buffer(kind, b, 0, count, None).unwrap(),
        );
    }
    let revisions = |id| {
        scene_select(id);
        with_scene(vec![], |s| s.graphics_revisions.clone())
    };
    assert_eq!(revisions(a), revisions(b));
}
fn old_prepare(
    id: u32,
    count: usize,
    enabled: Option<&[f64]>,
    input: &native::SceneFrameInput,
) -> crate::app_runtime::Result<()> {
    if let Some(enabled) = enabled {
        app_buffer(2, id, 0, count, Some(enabled))?;
    }
    app_buffer(16, id, 0, 96, Some(&old_io(input)))?;
    Ok(())
}
fn compare_hierarchy(old: u32, typed: u32) -> i32 {
    let mut status = scene_command_for(old, 0);
    let mut step = app_hierarchy(typed);
    let mut continuations = 0;
    loop {
        assert_eq!(step.status, status);
        equal_scenes(old, typed);
        if status != 3 {
            return continuations;
        }
        let request = app_buffer(16, old, 80, 3, None).unwrap();
        exact(&step.billboard.unwrap(), &request);
        let angle = request[0].acos();
        let heading = if request[2] == 3. {
            if request[1] != 0. {
                1.570796012878418 - angle
            } else {
                angle + 1.570796012878418
            }
        } else {
            angle
        };
        let trig = [heading.cos(), heading.sin()];
        app_buffer(16, old, 83, 2, Some(&trig)).unwrap();
        status = scene_command_for(old, 7);
        step = app_continue_hierarchy(typed, trig).unwrap();
        continuations += 1;
    }
}
fn old_cull(
    id: u32,
    occlusion: Option<f64>,
    events: &mut Vec<u32>,
) -> crate::app_runtime::Result<i32> {
    if let Some(value) = occlusion {
        app_buffer(16, id, 4, 1, Some(&[value]))?;
    }
    let status = scene_command_for(id, 3);
    if status == 0 {
        let count = app_buffer(16, id, 79, 1, None)?[0] as usize;
        *events = app_buffer(19, id, 0, count, None)?
            .iter()
            .map(|v| *v as u32)
            .collect();
    }
    Ok(status)
}
fn old_view(
    id: u32,
    source_visible: bool,
    parents: &[i32],
    enabled: &[f64],
    visible: &mut Vec<bool>,
    matrices: &mut Vec<f64>,
) -> crate::app_runtime::Result<()> {
    let values = app_buffer(11, id, 0, parents.len(), None)?;
    visible.resize(parents.len(), false);
    for i in 0..parents.len() {
        visible[i] = source_visible
            && values[i] != 0.
            && enabled[i] != 0.
            && (parents[i] < 0 || visible[parents[i] as usize]);
    }
    *matrices = app_buffer(8, id, 0, parents.len() * 16, None)?;
    Ok(())
}
fn old_graphics(id: u32, count: usize, parent: Option<M>) -> crate::app_runtime::Result<()> {
    let parents = app_buffer(0, id, 0, count, None)?;
    let local = app_buffer(5, id, 0, count * 16, None)?;
    let mut graphics = app_buffer(8, id, 0, count * 16, None)?;
    let mut culling = app_buffer(9, id, 0, count * 16, None)?;
    for i in 0..count {
        let at = i * 16;
        let p = parents[i] as i32;
        let world = if p < 0 {
            parent.unwrap_or_else(|| culling[at..at + 16].try_into().unwrap())
        } else {
            graphics[p as usize * 16..p as usize * 16 + 16]
                .try_into()
                .unwrap()
        };
        let matrix = math::multiply(world, local[at..at + 16].try_into().unwrap());
        culling[at..at + 16].copy_from_slice(&world);
        graphics[at..at + 16].copy_from_slice(&matrix);
    }
    app_buffer(9, id, 0, count * 16, Some(&culling))?;
    app_buffer(8, id, 0, count * 16, Some(&graphics))?;
    Ok(())
}

#[test]
fn typed_scene_matches_original_abi_across_views_hidden_rewind_and_billboards() {
    scoped(|| {
        let mut billboard_count = 0;
        for billboard in [false, true] {
            let old = fixture(billboard);
            let typed = app_clone(old).unwrap();
            for (index, time) in [0., 17., 1000., 17., 17.].into_iter().enumerate() {
                let input = input(time, index % 2 == 0);
                let enabled = if index % 2 == 0 {
                    [1., 1., 1.]
                } else {
                    [1., 0., 1.]
                };
                old_prepare(old, 3, Some(&enabled), &input).unwrap();
                app_prepare_frame(typed, 3, Some(&enabled), &input).unwrap();
                equal_scenes(old, typed);
                billboard_count += compare_hierarchy(old, typed);
                for occlusion in [Some(0.), Some(1.)] {
                    let (mut a, mut b) = (vec![999], vec![999]);
                    assert_eq!(
                        old_cull(old, occlusion, &mut a),
                        app_cull_collect(typed, occlusion, Some(&mut b))
                    );
                    assert_eq!(a, b);
                    equal_scenes(old, typed);
                }
                for source_visible in [true, false] {
                    let (mut a, mut b, mut am, mut bm) = (vec![], vec![], vec![], vec![]);
                    old_view(old, source_visible, &[-1, 0, 0], &enabled, &mut a, &mut am).unwrap();
                    app_publish_view_into(
                        typed,
                        native::SceneViewVisibility {
                            source_visible,
                            parents: &[-1, 0, 0],
                            enabled: &enabled,
                        },
                        &mut b,
                        &mut bm,
                    )
                    .unwrap();
                    assert_eq!(a, b);
                    exact(&am, &bm);
                }
            }
        }
        assert!(billboard_count > 0);
    });
}

#[test]
fn typed_frame_transport_preserves_all_ieee_words_without_new_validation() {
    scoped(|| {
        let old = fixture(false);
        let typed = app_clone(old).unwrap();
        let mut frame = input(-0., false);
        let bits = [
            0u64,
            0x8000_0000_0000_0000,
            1,
            0x7ff0_0000_0000_0000,
            0xfff0_0000_0000_0000,
            0x7ff8_0000_0000_0042,
            0xfff8_0000_0000_0042,
        ];
        frame.time = f64::from_bits(bits[5]);
        frame.force_hierarchy = -0.;
        frame.occlusion = f64::from_bits(bits[6]);
        frame.client_parent = std::array::from_fn(|i| f64::from_bits(bits[i % bits.len()]));
        frame.graphics_parent = std::array::from_fn(|i| f64::from_bits(bits[(i + 1) % bits.len()]));
        frame.billboard_camera = std::array::from_fn(|i| {
            std::array::from_fn(|j| f64::from_bits(bits[(i * 3 + j) % bits.len()]))
        });
        frame.camera_world = std::array::from_fn(|i| f64::from_bits(bits[(i + 2) % bits.len()]));
        frame.frustum = std::array::from_fn(|i| f64::from_bits(bits[i + 1]));
        frame.eye = std::array::from_fn(|i| f64::from_bits(bits[i + 3]));
        old_prepare(old, 3, Some(&[1.; 3]), &frame).unwrap();
        app_prepare_frame(typed, 3, Some(&[1.; 3]), &frame).unwrap();
        equal_scenes(old, typed);
    });
}

#[test]
fn typed_graphics_refresh_preserves_whole_publication_and_revisions() {
    scoped(|| {
        let old = fixture(false);
        let typed = app_clone(old).unwrap();
        let input = input(33., false);
        old_prepare(old, 3, Some(&[1.; 3]), &input).unwrap();
        app_prepare_frame(typed, 3, Some(&[1.; 3]), &input).unwrap();
        compare_hierarchy(old, typed);
        let mut parent = IDENTITY;
        parent[12] = -0.;
        parent[13] = 7.;
        for (count, parent) in [
            (3, Some(parent)),
            (3, None),
            (0, None),
            (4, None),
            (usize::MAX, None),
        ] {
            assert_eq!(
                old_graphics(old, count, parent),
                app_graphics_refresh(typed, count, parent)
            );
            equal_scenes(old, typed);
        }
    });
}

#[test]
fn typed_prepare_rejects_before_publication_and_preserves_hierarchy_failure_state() {
    scoped(|| {
        let old = fixture(true);
        let typed = app_clone(old).unwrap();
        let mut input = input(10., true);
        for (count, enabled) in [(3, &[1., 0.5, 1.][..]), (3, &[1.][..]), (25, &[1.; 3][..])] {
            assert_eq!(
                old_prepare(old, count, Some(enabled), &input),
                app_prepare_frame(typed, count, Some(enabled), &input)
            );
            equal_scenes(old, typed);
        }
        input.camera_available = false;
        old_prepare(old, 3, Some(&[1.; 3]), &input).unwrap();
        app_prepare_frame(typed, 3, Some(&[1.; 3]), &input).unwrap();
        compare_hierarchy(old, typed);
        input.camera_available = true;
        old_prepare(old, 3, None, &input).unwrap();
        app_prepare_frame(typed, 3, None, &input).unwrap();
        compare_hierarchy(old, typed);
    });
}

#[test]
fn typed_cull_and_view_failures_preserve_previous_outputs_and_phase_order() {
    scoped(|| {
        let old = fixture(false);
        let typed = app_clone(old).unwrap();
        let input = input(0., true);
        old_prepare(old, 3, None, &input).unwrap();
        app_prepare_frame(typed, 3, None, &input).unwrap();
        let (mut a, mut b) = (vec![99], vec![99]);
        assert_eq!(
            old_cull(old, None, &mut a),
            app_cull_collect(typed, None, Some(&mut b))
        );
        assert_eq!(a, b);
        equal_scenes(old, typed);
        let (mut av, mut bv, mut am, mut bm) = (vec![true], vec![true], vec![123.], vec![123.]);
        let parents = [-1, 0, 0, 0];
        let enabled = [1.; 4];
        assert_eq!(
            old_view(old, true, &parents, &enabled, &mut av, &mut am),
            app_publish_view_into(
                typed,
                native::SceneViewVisibility {
                    source_visible: true,
                    parents: &parents,
                    enabled: &enabled
                },
                &mut bv,
                &mut bm
            )
        );
        assert_eq!(av, bv);
        exact(&am, &bm);
        for id in [old, typed] {
            scene_select(id);
            with_scene((), |s| s.graphics.truncate(16));
        }
        assert_eq!(
            old_view(old, true, &[-1, 0, 0], &[1.; 3], &mut av, &mut am),
            app_publish_view_into(
                typed,
                native::SceneViewVisibility {
                    source_visible: true,
                    parents: &[-1, 0, 0],
                    enabled: &[1.; 3]
                },
                &mut bv,
                &mut bm
            )
        );
        assert_eq!(av, bv);
        exact(&am, &bm);
        let stale = 9999;
        assert_eq!(app_hierarchy(stale).status, scene_command_for(stale, 0));
        assert!(matches!(
            app_continue_hierarchy(stale, [0., 1.]),
            Err("Stale scene")
        ));
        assert_eq!(app_cull_collect(stale, Some(0.), None), Err("Stale scene"));
        assert_eq!(app_cull_collect(stale, None, None), Ok(-1));
    });
}

#[test]
fn road_trail_bends_after_sampling_without_accumulating_or_touching_authored_matrices() {
    scoped(|| {
        let id = fixture(false);
        let frame = input(17., false);
        let before = app_buffer(4, id, 0, 48, None).unwrap();
        app_with_scene_instance(id, |scene| {
            scene.road_trail(&[1], &[[0., -1., 0.], [4., 1., 6.]])?;
            for _ in 0..2 {
                scene.prepare_frame(3, Some(&[1.; 3]), &frame)?;
                assert_eq!(scene.hierarchy().status, 0);
                let local = scene.local(16, 16, None)?;
                assert_eq!((local[12], local[14]), (3., 3.));
            }
            scene.road_trail(&[], &[])?;
            scene.prepare_frame(3, Some(&[1.; 3]), &frame)?;
            assert_eq!(scene.hierarchy().status, 0);
            assert_eq!(scene.local(16, 16, None)?[12], 1.);
            Ok(())
        })
        .unwrap();
        assert_eq!(app_buffer(4, id, 0, 48, None).unwrap(), before);
    });
}

#[test]
fn fixed_chains_preserve_publication_and_invalidate_on_writes_and_parent_changes() {
    scoped(|| {
        let reference = fixture(false);
        let typed = app_clone(reference).unwrap();
        for step in 0..7 {
            let mut frame = input(step as f64, false);
            if step >= 3 {
                frame.graphics_parent[12] = 17.;
            }
            if step >= 5 {
                frame.client_parent[13] = -4.;
            }
            let enabled = [1., if step == 3 { 0. } else { 1. }, 1.];
            if step == 2 {
                for id in [typed, reference] {
                    app_buffer(4, id, 12, 1, Some(&[9.])).unwrap();
                }
            }
            // The legacy path writes the whole I/O column, forcing recomputation.
            old_prepare(reference, 3, Some(&enabled), &frame).unwrap();
            app_prepare_frame(typed, 3, Some(&enabled), &frame).unwrap();
            scene_select(typed);
            with_scene((), |s| {
                assert_eq!(s.fixed_chain[0], matches!(step, 1 | 4 | 6));
            });
            compare_hierarchy(reference, typed);
            equal_scenes(reference, typed);
        }
    });
}

#[test]
fn fixed_leaf_bounds_survive_republication_but_not_column_edits() {
    scoped(|| {
        let reference = fixture(false);
        let typed = app_clone(reference).unwrap();
        for step in 0..6 {
            let mut frame = input(step as f64, false);
            if step >= 4 {
                frame.graphics_parent[12] = 42.;
            }
            for id in [reference, typed] {
                if step == 2 {
                    app_buffer(10, id, 8, 1, Some(&[999.])).unwrap();
                }
                if step == 3 {
                    app_buffer(3, id, 49, 1, Some(&[-9.])).unwrap();
                }
            }
            old_prepare(reference, 3, None, &frame).unwrap();
            app_prepare_frame(typed, 3, None, &frame).unwrap();
            compare_hierarchy(reference, typed);
            assert_eq!(scene_command_for(reference, 5), 0);
            assert_eq!(scene_command_for(typed, 5), 0);
            equal_scenes(reference, typed);
            scene_select(typed);
            with_scene((), |s| assert!(s.leaf_bounds_current[1]));
        }
    });
}

#[test]
fn same_clock_track_publication_matches_independent_hierarchy_and_cull() {
    let mut world = bevy_ecs::world::World::new();
    let id = crate::app_runtime::in_world(&mut world, || {
        crate::app_runtime::prepare();
        fixture(false)
    });
    let entity = world.resource::<SceneIndex>().entity(id).unwrap();
    let mut source = world.get::<SceneColumns>(entity).unwrap().clone();
    let mut view = source.clone();
    let mut reference = source.clone();
    for time in [0., 12., 12., 2.] {
        source
            .instance()
            .prepare_frame(3, None, &input(time, false))
            .unwrap();
        assert_eq!(source.instance().hierarchy().status, 0);
        source.instance().cull_collect(None, None).unwrap();
        for target in [&mut view, &mut reference] {
            target.copy_controller_states_from(&source).unwrap();
            target
                .instance()
                .prepare_frame(3, None, &input(time, true))
                .unwrap();
        }
        assert!(view.reuse_track_hierarchy(&source));
        assert_eq!(reference.instance().hierarchy().status, 0);
        let (a, b) = (&view.scene, &reference.scene);
        for (left, right) in [
            (&a.local, &b.local),
            (&a.client, &b.client),
            (&a.graphics, &b.graphics),
            (&a.culling, &b.culling),
            (&a.inverse, &b.inverse),
            (&a.states, &b.states),
        ] {
            exact(left, right);
        }
        assert_eq!(a.graphics_revisions, b.graphics_revisions);
        assert_eq!(a.dirty, b.dirty);
        assert_eq!(a.flags, b.flags);
        let (mut x, mut y) = (Vec::new(), Vec::new());
        assert_eq!(
            view.instance().cull_collect(None, Some(&mut x)),
            reference.instance().cull_collect(None, Some(&mut y))
        );
        assert_eq!(x, y);
        exact(&view.scene.bounds, &reference.scene.bounds);
        assert_eq!(view.scene.visible, reference.scene.visible);
    }
    let mut frame = input(3., true);
    view.instance().prepare_frame(3, None, &frame).unwrap();
    assert!(!view.reuse_track_hierarchy(&source));
    frame.time = 2.;
    frame.graphics_parent[13] = 0.;
    view.instance().prepare_frame(3, None, &frame).unwrap();
    assert!(!view.reuse_track_hierarchy(&source));
    view.instance()
        .prepare_frame(3, Some(&[1., 0., 1.]), &input(2., true))
        .unwrap();
    assert!(!view.reuse_track_hierarchy(&source));
    view.instance()
        .prepare_frame(3, Some(&[1.; 3]), &input(2., true))
        .unwrap();
    assert!(view.reuse_track_hierarchy(&source));
    view.instance().serialized(12, 1, Some(&[3.])).unwrap();
    assert!(!view.reuse_track_hierarchy(&source));
    source.instance().play(3.).unwrap();
    assert!(!reference.reuse_track_hierarchy(&source));
}

#[test]
fn track_reuse_preserves_controller_epochs_and_rejects_mixed_ping_pong_spans() {
    let mut scene = allocate_scene([1, 0, 1, 2, 0], false, |_| true).unwrap();
    scene.meta[0] = -1;
    scene.flags[0] = 1;
    scene.states[3] = 1.;
    scene.prs[..8].copy_from_slice(&[0., 1., 1., 1., 0., 2., 0., 10.]);
    scene.prs[8] = -1.;
    scene.prs[13..18].copy_from_slice(&[1., 0., 2., 0., 10.]);
    scene.keys = prs::Keys::Wide(vec![0., 1., 2., 3., 0., 0., 10., 3., 4., 5., 0., 0.]);
    let mut source = SceneColumns { scene };
    let mut target = source.clone();
    for t in [1., 6., 13., 23., 6.] {
        source
            .instance()
            .prepare_frame(1, None, &input(t, false))
            .unwrap();
        assert_eq!(source.instance().hierarchy().status, 0);
        target.copy_controller_states_from(&source).unwrap();
        target
            .instance()
            .prepare_frame(1, None, &input(t, true))
            .unwrap();
        let mut reference = target.clone();
        assert_eq!(reference.instance().hierarchy().status, 0);
        assert!(target.reuse_track_hierarchy(&source));
        exact(&target.scene.local, &reference.scene.local);
        exact(&target.scene.graphics, &reference.scene.graphics);
        exact(&target.scene.states, &reference.scene.states);
    }
    source.instance().prs(17, 1, Some(&[3.])).unwrap();
    source
        .instance()
        .prepare_frame(1, None, &input(17., false))
        .unwrap();
    assert_eq!(source.instance().hierarchy().status, 0);
    let mut other = source.clone();
    other
        .instance()
        .prepare_frame(1, None, &input(17., true))
        .unwrap();
    assert!(!other.reuse_track_hierarchy(&source));
}

#[cfg(target_arch = "x86_64")]
#[test]
fn moving_parent_keeps_serialized_children_exact_across_clock_and_buffer_changes() {
    if !std::is_x86_feature_detected!("avx") {
        return;
    }
    const N: usize = 128;
    let mut s = allocate_scene([128, 127, 1, 2, 0], false, |_| true).unwrap();
    s.meta[0] = -1;
    s.meta[N + 1..2 * N].fill(127);
    s.meta[2 * N..3 * N].fill(127);
    s.meta[3 * N + 1..4 * N].fill(-1);
    for i in 1..N {
        s.children[i - 1] = i as i32;
        s.serialized[i * 16..i * 16 + 16].copy_from_slice(&IDENTITY);
        s.serialized[i * 16 + 12] = i as f64;
    }
    s.flags[..N].fill(1);
    s.states[3] = 1.;
    s.prs[..8].copy_from_slice(&[0., 1., 1., 1., 0., 2., 0., 10.]);
    s.prs[8] = -1.;
    s.prs[13] = -1.;
    s.input[3..15].copy_from_slice(&[1., 0., 0., 0., 1., 0., 0., 0., 1., 1., 1., 1.]);
    s.keys = prs::Keys::Wide(vec![0., 1., 2., 3., 0., 0., 10., 3., 4., 5., 0., 0.]);
    let mut source = SceneColumns { scene: s };
    let mut view = source.clone();
    let mut reference = source.clone();
    for (step, t) in [1., 3., 9., 10., 12., 21., 2., 2., 2., 2., 2., 2.]
        .into_iter()
        .enumerate()
    {
        source
            .instance()
            .prepare_frame(N, None, &input(t, false))
            .unwrap();
        assert_eq!(source.instance().hierarchy().status, 0);
        let time = if step == 0 { t } else { t + 1. };
        let mut frame = input(time, true);
        if step >= 3 {
            frame.graphics_parent[12] = 23.;
        }
        for target in [&mut view, &mut reference] {
            if step == 4 {
                target.instance().serialized(28, 1, Some(&[-0.])).unwrap();
            }
            if step == 5 {
                target.scene.exchange(5, 28, 1, Some(&[999.])).unwrap();
            }
            // At an unchanged sample time even one externally overwritten
            // word must invalidate reuse of the previous transform pair.
            if (8..=10).contains(&step) {
                let column = [6, 8, 9][step - 8];
                target.scene.exchange(column, 28, 1, Some(&[999.])).unwrap();
            }
            target.copy_controller_states_from(&source).unwrap();
            target.instance().prepare_frame(N, None, &frame).unwrap();
        }
        if step == 0 {
            assert!(view.reuse_track_hierarchy(&source));
        } else {
            assert_eq!(view.instance().hierarchy().status, 0);
        }
        assert!(view.scene.serialized_locals_ready);
        // Force the generic traversal at the identical per-node clock.
        reference.scene.io[io_word::USE_NODE_TIME] = 1.;
        for row in reference.scene.input.chunks_exact_mut(32) {
            row[15] = time;
        }
        assert_eq!(reference.instance().hierarchy().status, 0);
        let (a, b) = (&view.scene, &reference.scene);
        for (x, y) in [
            (&a.local, &b.local),
            (&a.client, &b.client),
            (&a.graphics, &b.graphics),
            (&a.culling, &b.culling),
            (&a.states, &b.states),
        ] {
            exact(x, y);
        }
        assert_eq!(a.graphics_revisions, b.graphics_revisions);
        assert_eq!(a.dirty, b.dirty);
        assert_eq!(a.flags, b.flags);
        view.instance().update_bounds().unwrap();
        reference.instance().update_bounds().unwrap();
        exact(&view.scene.bounds, &reference.scene.bounds);
    }
}

#[test]
fn camera_free_batch_preserves_visibility_assignments_and_event_order() {
    const N: usize = 7;
    for mask in 0..1usize << N {
        let mut s = allocate_scene([N as u32, 0, 0, 0, 0], false, |_| true).unwrap();
        s.meta[..N].copy_from_slice(&[-1, 0, 1, 0, -1, 4, 5]);
        s.meta[8 * N..9 * N].copy_from_slice(&[3, 1, 2, 3, 0, 2, 3]);
        s.visible.fill(1);
        for i in 0..N {
            s.flags[i] = ((mask >> i) & 1) as u8;
        }
        s.io[io_word::CULL_CAMERA] = 0.;
        let mut expected = s.clone();
        s.cull_start(true).unwrap();
        assert_eq!(s.cull_next(true), Ok(0));
        expected.cull_start(false).unwrap();
        let mut events = Vec::new();
        let mut assigned = Vec::new();
        loop {
            let status = expected.cull_next(false).unwrap();
            assigned.extend_from_slice(&expected.assign[..expected.assign_count]);
            if status == 0 {
                break;
            }
            events.push(expected.io[io_word::CALLBACK_NODE] as u32 * 2 + status as u32 - 1);
        }
        assert_eq!(s.visible, expected.visible);
        assert_eq!(s.classes, expected.classes);
        assert_eq!(s.reached, expected.reached);
        assert_eq!(&s.assign[..s.assign_count], assigned);
        assert_eq!(&s.events[..s.event_count], events);
    }
}
