//! Finite, authored metadata fixtures for the topology contract. These are not
//! original archive samples and do not certify model/skin/visual admission.
use super::*;
use crate::{
    actor_animation_owner::WorldAnimations,
    actor_model::{Actor, ActorUpdateContext, PoseCollector},
    world_scene::{ModelParts, SceneAssets, SceneInstance, ViewPacket},
};
use bevy::ecs::storage::SparseSetIndex;

fn reference(id: u16) -> Value {
    json!({"encoding":"new", "id":id, "$object":id})
}

fn element(class: &str, name: &str, children: &[u16]) -> Value {
    json!({
        "className":class, "name":name, "children":children.iter().map(|id|reference(*id)).collect::<Vec<_>>(),
        "transform":{"basis":[[1,0,0],[0,1,0],[0,0,1]],"translation":[0,0,0],"scale":[1,1,1]},
        "nodeEnabled":1, "serializedBoundsOverride":0, "cullingTraversalMode":3,
        "slots":[null,null,null,null,null,null,null,null,null,null,null], "sortDepthBias":0,
    })
}

pub(crate) fn graph() -> Arc<AssetGraph> {
    let mut objects = BTreeMap::from([
        (10, element("ReCharacter", "character", &[20, 30, 40, 50])),
        (20, element("ReToonSkinned", "body", &[])),
        (30, element("Relement", "eyebrow", &[31])),
        (31, element("ReToonRigid", "part", &[32])),
        (32, element("ReTriList", "part", &[])),
        (40, element("Relement", "head", &[41, 42, 43, 44])),
        (50, element("Relement", "head", &[51, 52, 53, 54])),
    ]);
    for id in [41, 42, 43, 44, 51, 52, 53, 54] {
        objects.insert(id, element("Relement", "socket", &[]));
    }
    objects.get_mut(&20).unwrap()["transform"]["translation"] = json!([1.25, 2.5, -3]);
    objects.get_mut(&50).unwrap()["nodeEnabled"] = json!(0);
    Arc::new(AssetGraph {
        root: json!({"root":reference(10)}),
        objects: objects.into(),
        fields: BTreeMap::new(),
        base: None,
        road_records: Default::default(),
    })
}

pub(crate) fn descriptor() -> Value {
    json!({"schema":1,"toonTexture":0,"bodyTexture":1,"faces":[[0,2],[1,3]],
        "convertClientCoordinates":true,
        "transition":{"coldTransition":7,"control":{"kind":"single"},"reverse":false}})
}

fn pose_actor(skeleton: &[f64]) -> Actor {
    let (mut assets, mut instance, mut packet) = (
        SceneAssets::default(),
        SceneInstance::default(),
        ViewPacket::default(),
    );
    let mut model = ModelParts {
        session: 1,
        assets: &mut assets,
        instance: &mut instance,
        view: &mut packet,
    };
    let mut wire = skeleton.to_vec();
    // The real Actor node reader/update is used here, with no character rigs,
    // outlines, draws, wheels or morphs. Visual admission has a separate gate.
    wire.extend([0.; 5]);
    let mut reader = actor_math::Reader { data: &wire, at: 0 };
    let mut world = World::new();
    let actor = Actor::read(&mut model, &mut reader, &mut WorldAnimations(&mut world)).unwrap();
    assert_eq!(reader.at, wire.len());
    actor
}

fn update(actor: &mut Actor) {
    let (mut geometries, mut materials, mut draws) = (vec![], vec![], vec![]);
    let mut collector = PoseCollector::default();
    let mut world = World::new();
    let mut animations = WorldAnimations(&mut world);
    let mut context = ActorUpdateContext {
        geometries: &mut geometries,
        materials: &mut materials,
        draws: &mut draws,
        pose_collector: &mut collector,
        animations: &mut animations,
        gpu_skin: false,
        race_outline_aa: false,
        outline_settings: Default::default(),
        viewport: [256., 192.],
    };
    let identity = actor_math::wide(actor_math::ID);
    actor.update(23, &mut context, identity, identity).unwrap();
}

fn world() -> World {
    let mut world = World::new();
    world.init_resource::<crate::views::Handles>();
    world.init_resource::<crate::views::Handles>();
    world.insert_resource(crate::simulation::Owner {
        generation: 3,
        active: true,
        ..Default::default()
    });
    world
}

fn view(world: &mut World) -> u32 {
    let view = crate::views::create_view(world).unwrap();
    crate::world_scene::create(world, view, 3, false).unwrap();
    view
}

fn install(world: &mut World, view: u32, graph: Arc<AssetGraph>) -> NativeCharacterAdmission {
    let plan = character(graph, &descriptor()).unwrap();
    let actor = crate::world_scene::append_actor(world, view, pose_actor(&plan.skeleton)).unwrap();
    let entity = crate::world_scene::get_model(world, view)
        .unwrap()
        .instance
        .actors[actor as usize];
    let runtime = u32::try_from(world.id().sparse_set_index()).unwrap();
    let admission = plan.topology.admission(runtime, view, actor);
    world.entity_mut(entity).insert(plan.topology);
    admission
}

#[test]
fn native_character_preserves_authored_order_virtual_draw_nodes_and_equal_names() {
    let plan = character(graph(), &descriptor()).unwrap();
    assert_eq!(plan.skeleton[0], 22.);
    let parents = plan.skeleton[1..]
        .chunks_exact(19)
        .map(|row| row[0] as i32)
        .collect::<Vec<_>>();
    assert_eq!(
        parents,
        [-1, 0, 1, 2, 3, 4, 4, 3, 7, 8, 8, 8, 3, 12, 12, 12, 12, 3, 17, 17, 17, 17]
    );
    assert_eq!(
        plan.config["models"][0]["nodes"],
        json!([
            [10, 3, -1, -1],
            [20, 4, 5, 6],
            [30, 7, -1, -1],
            [31, 8, 9, 10],
            [32, 11, 11, -1],
            [40, 12, -1, -1],
            [41, 13, -1, -1],
            [42, 14, -1, -1],
            [43, 15, -1, -1],
            [44, 16, -1, -1],
            [50, 17, -1, -1],
            [51, 18, -1, -1],
            [52, 19, -1, -1],
            [53, 20, -1, -1],
            [54, 21, -1, -1]
        ])
    );
    assert_eq!(plan.config["models"][0]["faceNodes"], json!([31]));
    assert_eq!(plan.config["models"][0]["outlineRoot"], 2);
    let first = plan.topology.socket(0, 5, 0, &[2, 3]).unwrap();
    let headband = plan.topology.socket(0, 5, 0, &[3, 3]).unwrap();
    assert_eq!((first.object, first.node), (44, 16));
    assert_eq!((headband.object, headband.node), (54, 21));
    assert_ne!(
        first, headband,
        "equal source names cannot collapse Object47 identity"
    );
    assert_eq!(plan.topology.admission(0, 5, 0).root.object, 10);
}

#[test]
fn native_character_keeps_coordinate_conversion_below_runtime_placement_and_parent_visibility() {
    let plan = character(graph(), &descriptor()).unwrap();
    let mut actor = pose_actor(&plan.skeleton);
    actor.input[39] = 1.;
    actor.input[12..28].copy_from_slice(&[
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 7., 8., 9., 1.,
    ]);
    update(&mut actor);
    assert_eq!(&actor.matrices[4][12..15], &[8.25, 5., 6.5]);
    assert_eq!(
        &actor.matrices[4][0..12],
        &[1., 0., 0., 0., 0., 0., -1., 0., 0., 1., 0., 0.]
    );
    assert!(actor.visible[16]);
    assert!(!actor.visible[17]);
    assert!(
        !actor.visible[21],
        "disabled authored parent hides its socket"
    );
    assert!(!actor.attachment_parent_visible(21).unwrap());
    actor.input[40] = 1.;
    actor.input[41] = 0.;
    update(&mut actor);
    assert!(actor.visible.iter().all(|visible| !*visible));

    let mut config = descriptor();
    config["convertClientCoordinates"] = json!(false);
    let plan = character(graph(), &config).unwrap();
    let mut actor = pose_actor(&plan.skeleton);
    update(&mut actor);
    assert_eq!(&actor.matrices[4][12..15], &[1.25, 2.5, -3.]);
}

#[test]
fn native_character_uses_original_f32_local_rounding_and_keeps_translation_negative_zero() {
    let mut source = graph();
    let node = Arc::get_mut(&mut source)
        .unwrap()
        .objects
        .get_mut(&20)
        .unwrap();
    node["transform"] = json!({"basis":[[1.0000000596046448,0,0],[0,1,0],[0,0,1]],"scale":[3,1,1],"translation":[16777217,-0.0,0]});
    let plan = character(source, &descriptor()).unwrap();
    let local = &plan.skeleton[4 + 4 * 19..20 + 4 * 19];
    assert_eq!(
        local[0], 3.000000238418579,
        "multiply before the original f32 rounding site"
    );
    assert_eq!(
        local[12], 16777217.,
        "authored translation is not prematurely rounded"
    );
    assert_eq!(local[13].to_bits(), (-0f64).to_bits());
    let mut actor = pose_actor(&plan.skeleton);
    update(&mut actor);
    assert_eq!(
        actor.matrices[4][12], 16777216.,
        "client multiplication rounds each operand"
    );
}

#[test]
fn native_character_node_scope_rejects_foreign_actor_view_object_and_stale_session() {
    let source = graph();
    let mut world = world();
    let first = view(&mut world);
    let other = view(&mut world);
    let a = install(&mut world, first, source.clone());
    let b = install(&mut world, first, source.clone());
    let c = install(&mut world, other, source);
    let node = character_socket(&world, first, a.actor, &[3, 3]).unwrap();
    assert_eq!(
        validate_character_node(&world, first, a.actor, &node).unwrap(),
        21
    );
    assert!(validate_character_node(&world, first, b.actor, &node).is_err());
    assert!(validate_character_node(&world, other, c.actor, &node).is_err());
    assert!(validate_character_node(
        &world,
        first,
        a.actor,
        &NativeNodeRef { object: 44, ..node }
    )
    .is_err());
    assert!(
        validate_character_node(&world, first, a.actor, &NativeNodeRef { node: 16, ..node })
            .is_err()
    );
    assert!(
        validate_character_node(&world, first, a.actor, &NativeNodeRef { schema: 2, ..node })
            .is_err()
    );
    assert!(character_socket(&world, first, a.actor, &[3, 99]).is_err());
    world.resource_mut::<crate::simulation::Owner>().generation = 4;
    assert!(validate_character_node(&world, first, a.actor, &node).is_err());
}

#[test]
fn native_character_node_scope_rejects_another_runtime_with_identical_local_handles() {
    let source = graph();
    let (mut first_world, mut second_world) = (world(), world());
    let first_view = view(&mut first_world);
    let second_view = view(&mut second_world);
    let first = install(&mut first_world, first_view, source.clone());
    let second = install(&mut second_world, second_view, source);
    let first_node = character_socket(&first_world, first_view, first.actor, &[3, 3]).unwrap();
    let second_node = character_socket(&second_world, second_view, second.actor, &[3, 3]).unwrap();
    // crate::views::Handles are local to each real Main World. This deliberate collision is
    // the counterexample that cannot be covered by two views in the same World.
    assert_eq!(
        (
            first_node.view,
            first_node.actor,
            first_node.object,
            first_node.node
        ),
        (
            second_node.view,
            second_node.actor,
            second_node.object,
            second_node.node
        )
    );
    assert_ne!(first_node.runtime, second_node.runtime);
    assert_eq!(first.runtime, first_node.runtime);
    assert_eq!(first.root.runtime, first_node.runtime);
    assert_eq!(second.runtime, second_node.runtime);
    let roundtrip: NativeNodeRef =
        serde_json::from_str(&serde_json::to_string(&first_node).unwrap()).unwrap();
    assert_eq!(roundtrip, first_node);
    assert!(validate_character_node(&second_world, second_view, second.actor, &roundtrip).is_err());
    assert!(validate_character_node(&first_world, first_view, first.actor, &second_node).is_err());
    assert_eq!(
        validate_character_node(&first_world, first_view, first.actor, &first_node).unwrap(),
        21
    );
    assert_eq!(
        validate_character_node(&second_world, second_view, second.actor, &second_node).unwrap(),
        21
    );
    // Rejected lookups are reads and cannot publish or advance either actor.
    assert_eq!(
        crate::world_scene::actor(&first_world, first_view, first.actor as usize)
            .unwrap()
            .input,
        crate::world_scene::actor(&second_world, second_view, second.actor as usize)
            .unwrap()
            .input
    );
}

#[test]
fn native_character_node_requires_the_live_actor_component_and_matching_topology() {
    let mut world = world();
    let view = view(&mut world);
    let admitted = install(&mut world, view, graph());
    let node = character_socket(&world, view, admitted.actor, &[3, 3]).unwrap();
    let entity = crate::world_scene::get_model(&world, view)
        .unwrap()
        .instance
        .actors[admitted.actor as usize];
    let actor = world.entity_mut(entity).take::<Actor>().unwrap();
    assert!(character_socket(&world, view, admitted.actor, &[3, 3]).is_err());
    assert!(validate_character_node(&world, view, admitted.actor, &node).is_err());
    world.entity_mut(entity).insert(actor);
    assert_eq!(
        validate_character_node(&world, view, admitted.actor, &node).unwrap(),
        21
    );
    {
        let mut actor = world.get_mut::<Actor>(entity).unwrap();
        actor.matrices.pop();
    }
    assert!(validate_character_node(&world, view, admitted.actor, &node).is_err());
    assert!(character_socket(&world, view, admitted.actor, &[3, 3]).is_err());
    // An entity bearing only the immutable tag is not a resident actor either.
    world.entity_mut(entity).remove::<Actor>();
    assert!(validate_character_node(&world, view, admitted.actor, &node).is_err());
    world.despawn(entity);
    assert!(validate_character_node(&world, view, admitted.actor, &node).is_err());
}

#[test]
fn native_character_removed_view_revokes_nodes_before_deferred_model_disposal() {
    let source = graph();
    let mut world = world();
    let view = view(&mut world);
    let admitted = install(&mut world, view, source.clone());
    let node = character_socket(&world, view, admitted.actor, &[3, 3]).unwrap();
    assert_eq!(Arc::strong_count(&source), 2);
    crate::views::remove_view(&mut world, view).unwrap();
    assert!(crate::world_scene::get_model(&world, view).is_some());
    assert!(character_socket(&world, view, admitted.actor, &[3, 3]).is_err());
    assert!(validate_character_node(&world, view, admitted.actor, &node).is_err());
    assert_eq!(
        Arc::strong_count(&source),
        2,
        "pending disposal still owns its source lease"
    );
    crate::world_scene::dispose(&mut world, view).unwrap();
    assert_eq!(Arc::strong_count(&source), 1);
    crate::world_scene::dispose(&mut world, view).unwrap();
    assert_eq!(
        Arc::strong_count(&source),
        1,
        "repeated cleanup cannot retire another owner's source"
    );
}

#[test]
fn native_character_instances_share_source_but_own_pose_and_release_their_last_source_lease() {
    let source = graph();
    let weak = Arc::downgrade(&source);
    let mut world = world();
    let first = view(&mut world);
    let a = install(&mut world, first, source.clone());
    let b = install(&mut world, first, source.clone());
    let stale = character_socket(&world, first, a.actor, &[3, 3]).unwrap();
    assert_eq!(Arc::strong_count(&source), 3);
    {
        let first_actor =
            crate::world_scene::actor_mut(&mut world, first, a.actor as usize).unwrap();
        first_actor.input[39] = 1.;
        first_actor.input[12..28].copy_from_slice(&[
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 11., 0., 0., 1.,
        ]);
        update(first_actor);
    }
    update(crate::world_scene::actor_mut(&mut world, first, b.actor as usize).unwrap());
    assert_eq!(
        crate::world_scene::actor(&world, first, a.actor as usize)
            .unwrap()
            .matrices[4][12],
        12.25
    );
    assert_eq!(
        crate::world_scene::actor(&world, first, b.actor as usize)
            .unwrap()
            .matrices[4][12],
        1.25
    );
    crate::views::remove_view(&mut world, first).unwrap();
    crate::world_scene::dispose(&mut world, first).unwrap();
    crate::world_scene::dispose(&mut world, first).unwrap();
    assert_eq!(Arc::strong_count(&source), 1);
    assert!(character_socket(&world, first, a.actor, &[3, 3]).is_err());
    for _ in 0..20 {
        let current = view(&mut world);
        assert_ne!(current, first);
        let admitted = install(&mut world, current, source.clone());
        assert!(validate_character_node(&world, current, admitted.actor, &stale).is_err());
        crate::views::remove_view(&mut world, current).unwrap();
        crate::world_scene::dispose(&mut world, current).unwrap();
        assert_eq!(
            world
                .query::<&NativeCharacterTopology>()
                .iter(&world)
                .count(),
            0
        );
        assert_eq!(Arc::strong_count(&source), 1);
    }
    drop(source);
    assert!(weak.upgrade().is_none());
}

#[test]
fn native_character_rejects_shared_cyclic_dangling_or_mismatched_source_identity_atomically() {
    let source = graph();
    let original = serde_json::to_string(source.as_ref()).unwrap();
    for (label, replacement) in [
        ("shared", reference(20)),
        ("cycle", reference(10)),
        ("dangling", reference(999)),
        ("mismatched", json!({"id":41,"$object":42})),
        ("out of range", json!({"id":65536,"$object":65536})),
    ] {
        let mut bad = AssetGraph::derived(&source);
        bad.object_mut(40).unwrap()["children"][0] = replacement;
        assert!(character(Arc::new(bad), &descriptor()).is_err(), "{label}");
        assert_eq!(
            Arc::strong_count(&source),
            1,
            "failed candidate must release its source lease"
        );
    }
    assert_eq!(serde_json::to_string(source.as_ref()).unwrap(), original);
    assert!(
        character(source.clone(), &descriptor()).is_ok(),
        "a rejected candidate does not poison reentry"
    );
}

#[test]
fn native_character_rejects_noncharacter_unsupported_bounds_missing_skin_and_invalid_transform() {
    for (object, key, value) in [
        (10, "className", json!("ReKart")),
        (10, "serializedBoundsOverride", json!(1)),
        (10, "cullingTraversalMode", json!(2)),
        (20, "className", json!("ReToonRigid")),
        (40, "nodeEnabled", json!(-1)),
        (41, "className", json!("RePet2")),
        (
            20,
            "transform",
            json!({"basis":[[1,0,0],[0,1,0],[0,0,1]],"scale":[1,1,1],"translation":[{"$float32":2139095040u32},0,0]}),
        ),
    ] {
        let mut graph = graph();
        Arc::get_mut(&mut graph)
            .unwrap()
            .objects
            .get_mut(&object)
            .unwrap()[key] = value;
        assert!(character(graph, &descriptor()).is_err(), "{object}.{key}");
    }
}

#[test]
fn native_character_schema_has_no_host_topology_or_inline_transition_escape() {
    for (key, value) in [
        ("schema", json!(2)),
        ("nodes", json!([])),
        ("convertClientCoordinates", json!(1)),
        ("faces", json!([[0, 2], [0, 3]])),
    ] {
        let mut config = descriptor();
        config[key] = value;
        assert!(character(graph(), &config).is_err(), "{key}");
    }
    for (key, value) in [
        ("coldTransition", json!(0)),
        ("coldTransition", json!(4294967296u64)),
        ("clips", json!([0])),
        ("reverse", json!(1)),
    ] {
        let mut config = descriptor();
        config["transition"][key] = value;
        assert!(character(graph(), &config).is_err(), "transition.{key}");
    }
    let mut config = descriptor();
    config["transition"]["award"] = json!({"coldTransition":7,"active":false});
    assert!(character(graph(), &config).is_err());
}

#[test]
fn native_character_bounds_native_node_count_and_hierarchy_before_actor_admission() {
    let mut wide = graph();
    let source = Arc::get_mut(&mut wide).unwrap();
    let ids = (100..4300).collect::<Vec<u16>>();
    for id in &ids {
        source
            .objects
            .insert(*id, element("Relement", "socket", &[]));
    }
    source.objects.get_mut(&40).unwrap()["children"] =
        json!(ids.iter().map(|id| reference(*id)).collect::<Vec<_>>());
    assert!(character(wide, &descriptor())
        .err()
        .unwrap()
        .contains("node budget"));
    let mut deep = graph();
    let source = Arc::get_mut(&mut deep).unwrap();
    source.objects.get_mut(&40).unwrap()["children"] = json!([reference(100)]);
    for id in 100..360 {
        let next = if id == 359 { vec![] } else { vec![id + 1] };
        source
            .objects
            .insert(id, element("Relement", "socket", &next));
    }
    assert!(character(deep, &descriptor())
        .err()
        .unwrap()
        .contains("hierarchy depth"));
}

/// Finite source scenes exercise the real bank, ProcessFX and attached-source
/// owners. They do not stand in for P872 assets or certify headband pixels.
struct HeadBandFixture {
    world: World,
    view: u32,
    actor: u32,
    node: NativeNodeRef,
    owner: u32,
    sources: [u32; 4],
    scenes: [u32; 4],
}

fn create_headband_owner(world: &mut World) -> u32 {
    // Match the native decoration packet: kind, spawn, end, slot count, loop period.
    crate::process_fx::create(world, "decoration", &[2., 0., 0., 4., 0.], "").unwrap()
}

fn headband_fixture(socket_enabled: bool) -> HeadBandFixture {
    use crate::asset_core_scene::{bank, Banks};
    use openkart_simulation::app_runtime as core;
    let mut world = world();
    let view = view(&mut world);
    let scenes: [u32; 4] = core::in_world(&mut world, || {
        core::prepare();
        std::array::from_fn(|_| core::batch(&[39], &[1., 0., 1., 0., 0., 1.]).unwrap()[0] as u32)
    });
    for scene in scenes {
        let entity = world.resource::<core::SceneIndex>().entity(scene).unwrap();
        let mut columns = world.get_mut::<core::SceneColumns>(entity).unwrap();
        let mut instance = columns.instance();
        let mut metadata = [0.; 12];
        metadata[0] = -1.; // one root, never a self-parented uninitialized row
        metadata[3] = -1.; // no authored visibility controller
        metadata[8] = 1.;
        instance
            .compat_buffer(0, 0, metadata.len(), Some(&metadata))
            .unwrap();
        instance
            .compat_buffer(4, 0, 16, Some(&actor_math::wide(actor_math::ID)))
            .unwrap();
    }
    let bank_graph = AssetGraph {
        root: Value::Null,
        objects: Default::default(),
        fields: BTreeMap::new(),
        base: None,
        road_records: Default::default(),
    };
    let banks = scenes
        .iter()
        .map(|_| bank::create(&mut world, bank::Bank::new(&bank_graph, &[]).unwrap()))
        .collect::<Vec<_>>();
    world.init_resource::<Banks>();
    for (scene, bank) in scenes.iter().zip(&banks) {
        world
            .resource_mut::<Banks>()
            .insert(3, *scene, bank.clone());
    }
    let sources =
        crate::world_scene::with_model::<_, &'static str>(&mut world, view, |model, _| {
            let mut parent = actor_math::wide(actor_math::ID).to_vec();
            parent.push(0.);
            let mut sources = [0; 4];
            for (slot, scene) in scenes.iter().enumerate() {
                let source =
                    crate::world_scene::source(model, *scene, &parent, &[-1., 1., -1., 0., 0.])?;
                model.instance.sources[source as usize].bank =
                    Some(bank::Binding::new(banks[slot].clone(), 0));
                sources[slot] = source;
            }
            Ok(sources)
        })
        .unwrap();
    let mut source = graph();
    Arc::get_mut(&mut source)
        .unwrap()
        .objects
        .get_mut(&50)
        .unwrap()["nodeEnabled"] = json!(1);
    Arc::get_mut(&mut source)
        .unwrap()
        .objects
        .get_mut(&54)
        .unwrap()["nodeEnabled"] = json!(u8::from(socket_enabled));
    let admitted = install(&mut world, view, source);
    update(crate::world_scene::actor_mut(&mut world, view, admitted.actor as usize).unwrap());
    let node = character_socket(&world, view, admitted.actor, &[3, 3]).unwrap();
    let owner = create_headband_owner(&mut world);
    let rows = scenes.map(|scene| [3, scene, 1]);
    crate::process_fx::command(
        &mut world,
        owner,
        5,
        &[],
        &serde_json::to_string(&rows).unwrap(),
    )
    .unwrap();
    HeadBandFixture {
        world,
        view,
        actor: admitted.actor,
        node,
        owner,
        sources,
        scenes,
    }
}

fn refresh_headband(fixture: &mut HeadBandFixture, time: u32) -> [bool; 4] {
    use bevy::ecs::system::SystemState;
    let mut preparation =
        SystemState::<crate::world_scene::AttachedPreparation>::new(&mut fixture.world);
    preparation
        .get_mut(&mut fixture.world)
        .refresh(fixture.view, time)
        .unwrap();
    preparation.apply(&mut fixture.world);
    let model = crate::world_scene::get_model(&fixture.world, fixture.view).unwrap();
    fixture
        .sources
        .map(|source| model.instance.sources[source as usize].visible)
}

fn headband_resets(world: &mut World) -> u64 {
    world
        .query::<&crate::asset_core_scene::bank::BankState>()
        .iter(world)
        .map(|bank| bank.invocation)
        .sum()
}

#[test]
fn native_character_headband_socket_drives_four_existing_slots_and_parent_visibility() {
    let mut fixture = headband_fixture(true);
    assert_eq!((fixture.node.object, fixture.node.node), (54, 21));
    attach_head_band(
        &mut fixture.world,
        fixture.view,
        fixture.actor,
        &fixture.node,
        fixture.sources,
        fixture.owner,
    )
    .unwrap();
    assert!(crate::world_scene::get_model(&fixture.world, fixture.view)
        .unwrap()
        .instance
        .sources
        .iter()
        .all(|source| source.sample_hidden));
    assert_eq!(
        refresh_headband(&mut fixture, 10),
        [true, false, false, false]
    );
    assert_eq!(headband_resets(&mut fixture.world), 0);
    for (state, time, visible, resets) in [
        (0., 20, [false, true, false, false], 1),
        (1., 30, [false, false, true, false], 2),
        (2., 35, [false, false, true, false], 2),
        (3., 40, [false, false, false, true], 3),
    ] {
        crate::process_fx::command(
            &mut fixture.world,
            fixture.owner,
            4,
            &[state, time as f64],
            "",
        )
        .unwrap();
        assert_eq!(refresh_headband(&mut fixture, time), visible);
        assert_eq!(
            headband_resets(&mut fixture.world),
            resets,
            "slot changes reset once; same slot keeps its clock"
        );
    }
    crate::process_fx::command(&mut fixture.world, fixture.owner, 2, &[50.], "").unwrap();
    assert_eq!(
        refresh_headband(&mut fixture, 50),
        [true, false, false, false]
    );
    assert_eq!(
        headband_resets(&mut fixture.world),
        7,
        "reset visits all four existing scene banks"
    );
    let actor =
        crate::world_scene::actor_mut(&mut fixture.world, fixture.view, fixture.actor as usize)
            .unwrap();
    actor.input[40] = 1.;
    actor.input[41] = 0.;
    update(actor);
    assert_eq!(refresh_headband(&mut fixture, 60), [false; 4]);
    assert_eq!(
        headband_resets(&mut fixture.world),
        7,
        "visibility is not another animation owner"
    );
}

#[test]
fn native_character_headband_cleanup_keeps_other_pose_writers_and_revokes_own_lease() {
    use openkart_simulation::app_runtime as core;
    let mut fixture = headband_fixture(true);
    attach_head_band(
        &mut fixture.world,
        fixture.view,
        fixture.actor,
        &fixture.node,
        fixture.sources,
        fixture.owner,
    )
    .unwrap();
    let scene = fixture
        .world
        .resource::<core::SceneIndex>()
        .entity(fixture.scenes[2])
        .unwrap();
    let foreign_owner = u32::MAX - 1;
    let pose = core::ScenePose::World(actor_math::wide(actor_math::ID));
    fixture
        .world
        .get_mut::<core::SceneColumns>(scene)
        .unwrap()
        .instance()
        .pose_override(foreign_owner, 0, Some(pose))
        .unwrap();
    crate::process_fx::command(&mut fixture.world, fixture.owner, 2, &[100.], "").unwrap();
    {
        let mut columns = fixture.world.get_mut::<core::SceneColumns>(scene).unwrap();
        let mut instance = columns.instance();
        assert!(
            instance
                .pose_override(fixture.owner, 0, Some(pose))
                .is_err(),
            "the headband reset cannot release a different writer's lease"
        );
        instance.release_pose_owner(foreign_owner);
        instance
            .pose_override(fixture.owner, 0, Some(pose))
            .unwrap();
    }
    assert!(crate::process_fx::drop_owner(
        &mut fixture.world,
        fixture.owner
    ));
    assert!(!crate::process_fx::drop_owner(
        &mut fixture.world,
        fixture.owner
    ));
    {
        let mut columns = fixture.world.get_mut::<core::SceneColumns>(scene).unwrap();
        let mut instance = columns.instance();
        instance
            .pose_override(foreign_owner, 0, Some(pose))
            .unwrap();
        instance.release_pose_owner(fixture.owner);
        assert!(
            instance
                .pose_override(fixture.owner, 0, Some(pose))
                .is_err(),
            "stale cleanup cannot release a new writer's lease"
        );
        instance.release_pose_owner(foreign_owner);
    }
    crate::views::remove_view(&mut fixture.world, fixture.view).unwrap();
    crate::world_scene::dispose(&mut fixture.world, fixture.view).unwrap();
    assert!(
        validate_character_node(&fixture.world, fixture.view, fixture.actor, &fixture.node)
            .is_err()
    );
    assert_eq!(
        fixture
            .world
            .query::<&NativeCharacterTopology>()
            .iter(&fixture.world)
            .count(),
        0
    );
    assert_eq!(crate::process_fx::count(&fixture.world), 0);
}

#[test]
fn native_character_headband_anchor_visibility_includes_the_socket_itself() {
    let mut fixture = headband_fixture(false);
    let actor =
        crate::world_scene::actor(&fixture.world, fixture.view, fixture.actor as usize).unwrap();
    assert!(
        actor
            .attachment_parent_visible(fixture.node.node as usize)
            .unwrap(),
        "the legacy scene-child rule intentionally omits this socket's own visibility"
    );
    assert!(!actor.visible[fixture.node.node as usize]);
    attach_head_band(
        &mut fixture.world,
        fixture.view,
        fixture.actor,
        &fixture.node,
        fixture.sources,
        fixture.owner,
    )
    .unwrap();
    assert_eq!(
        refresh_headband(&mut fixture, 10),
        [false; 4],
        "a native socket is the anchor, not the legacy mounted scene-child node"
    );
    crate::process_fx::command(&mut fixture.world, fixture.owner, 4, &[3., 20.], "").unwrap();
    assert_eq!(refresh_headband(&mut fixture, 20), [false; 4]);
}

#[test]
fn native_character_headband_scope_failure_preserves_sources_and_allows_valid_retry() {
    let mut fixture = headband_fixture(true);
    // The foreign runtime needs only its real Actor/Node owner. Do not create
    // a second compatibility Core in the same thread to test a rejected node.
    let mut foreign_world = world();
    let foreign_view = view(&mut foreign_world);
    let foreign = install(&mut foreign_world, foreign_view, graph());
    let foreign_node =
        character_socket(&foreign_world, foreign_view, foreign.actor, &[3, 3]).unwrap();
    assert_eq!(
        (
            fixture.view,
            fixture.actor,
            fixture.node.object,
            fixture.node.node
        ),
        (
            foreign_view,
            foreign.actor,
            foreign_node.object,
            foreign_node.node
        )
    );
    let before = crate::process_fx::command(&mut fixture.world, fixture.owner, 0, &[], "").unwrap();
    let failure = attach_head_band(
        &mut fixture.world,
        fixture.view,
        fixture.actor,
        &foreign_node,
        fixture.sources,
        fixture.owner,
    );
    assert!(matches!(failure, Err(NativeAttachmentError::Scope(_))));
    let failure = attach_head_band(
        &mut fixture.world,
        fixture.view,
        fixture.actor,
        &fixture.node,
        fixture.sources,
        u32::MAX,
    );
    assert!(matches!(failure, Err(NativeAttachmentError::Scope(_))));
    let random = crate::process_fx::create(&mut fixture.world, "random", &[123.], "").unwrap();
    let failure = attach_head_band(
        &mut fixture.world,
        fixture.view,
        fixture.actor,
        &fixture.node,
        fixture.sources,
        random,
    );
    assert!(matches!(failure, Err(NativeAttachmentError::Scope(_))));
    assert!(crate::process_fx::drop_owner(&mut fixture.world, random));
    assert!(
        crate::world_scene::get_model(&fixture.world, fixture.view)
            .unwrap()
            .instance
            .sources
            .iter()
            .all(|source| !source.sample_hidden),
        "rejected admission cannot change source sampling policy"
    );
    assert_eq!(
        crate::process_fx::command(&mut fixture.world, fixture.owner, 0, &[], "").unwrap(),
        before
    );
    assert_eq!(headband_resets(&mut fixture.world), 0);
    attach_head_band(
        &mut fixture.world,
        fixture.view,
        fixture.actor,
        &fixture.node,
        fixture.sources,
        fixture.owner,
    )
    .unwrap();
    assert_eq!(
        refresh_headband(&mut fixture, 10),
        [true, false, false, false]
    );
}

fn reject_headband_binding_and_retry(fixture: &mut HeadBandFixture, sources: [u32; 4], owner: u32) {
    let snapshot =
        |world: &mut World, owner| crate::process_fx::command(world, owner, 0, &[], "").unwrap();
    let source_policy = |world: &World| {
        crate::world_scene::get_model(world, fixture.view)
            .unwrap()
            .instance
            .sources
            .iter()
            .map(|source| (source.visible, source.sample_hidden, source.graphics_auto))
            .collect::<Vec<_>>()
    };
    let before_owner = snapshot(&mut fixture.world, owner);
    let before_actual_owner = snapshot(&mut fixture.world, fixture.owner);
    let before_sources = source_policy(&fixture.world);
    let before_resets = headband_resets(&mut fixture.world);
    let result = attach_head_band(
        &mut fixture.world,
        fixture.view,
        fixture.actor,
        &fixture.node,
        sources,
        owner,
    );
    assert!(
        matches!(result, Err(NativeAttachmentError::Scope(ref error)) if !error.is_empty()),
        "slot/source ownership mismatch must reject before attachment publication"
    );
    assert_eq!(source_policy(&fixture.world), before_sources);
    assert!(before_sources
        .iter()
        .all(|(_, sample_hidden, _)| !sample_hidden));
    assert_eq!(snapshot(&mut fixture.world, owner), before_owner);
    assert_eq!(
        snapshot(&mut fixture.world, fixture.owner),
        before_actual_owner
    );
    assert_eq!(headband_resets(&mut fixture.world), before_resets);
    // The existing one-shot attachment transaction would reject this retry if
    // any attachment rows had been published by the failed attempt.
    attach_head_band(
        &mut fixture.world,
        fixture.view,
        fixture.actor,
        &fixture.node,
        fixture.sources,
        fixture.owner,
    )
    .unwrap();
    assert_eq!(refresh_headband(fixture, 10), [true, false, false, false]);
    crate::process_fx::command(&mut fixture.world, fixture.owner, 4, &[0., 20.], "").unwrap();
    assert_eq!(refresh_headband(fixture, 20), [false, true, false, false]);
    assert_eq!(headband_resets(&mut fixture.world), before_resets + 1);
}

#[test]
fn native_character_headband_binding_rejects_swapped_slot_sources_before_publication() {
    let mut fixture = headband_fixture(true);
    let mut sources = fixture.sources;
    sources.swap(0, 1);
    let owner = fixture.owner;
    reject_headband_binding_and_retry(&mut fixture, sources, owner);
}

#[test]
fn native_character_headband_binding_rejects_unbound_same_kind_owner_before_publication() {
    let mut fixture = headband_fixture(true);
    let owner = create_headband_owner(&mut fixture.world);
    let sources = fixture.sources;
    reject_headband_binding_and_retry(&mut fixture, sources, owner);
}

#[test]
fn native_character_headband_binding_rejects_same_kind_owner_bound_to_other_scenes() {
    use openkart_simulation::app_runtime as core;
    let mut fixture = headband_fixture(true);
    // Additional scenes belong to the same existing Core and Main World.
    let other_scenes: [u32; 4] = core::in_world(&mut fixture.world, || {
        std::array::from_fn(|_| core::batch(&[39], &[1., 0., 1., 0., 0., 1.]).unwrap()[0] as u32)
    });
    assert!(other_scenes
        .iter()
        .all(|scene| !fixture.scenes.contains(scene)));
    let owner = create_headband_owner(&mut fixture.world);
    let rows = other_scenes.map(|scene| [3, scene, 1]);
    crate::process_fx::command(
        &mut fixture.world,
        owner,
        5,
        &[],
        &serde_json::to_string(&rows).unwrap(),
    )
    .unwrap();
    let sources = fixture.sources;
    reject_headband_binding_and_retry(&mut fixture, sources, owner);
}

fn rebind_headband_scenes(
    world: &mut World,
    owner: u32,
    rows: &[[u32; 3]],
) -> Result<Vec<f64>, &'static str> {
    // Exercise the same transaction used by public op5 without constructing
    // a rejecting RuntimeError, which is unavailable on native hosts.
    use bevy::ecs::system::SystemState;
    let mut state = SystemState::<crate::process_fx::DecorationParams>::new(world);
    let result = state
        .get_mut(world)
        .bind_scenes_checked(owner, &serde_json::to_string(rows).unwrap());
    state.apply(world);
    result
}

fn reject_headband_rebinding(fixture: &mut HeadBandFixture, rows: &[[u32; 3]]) {
    let snapshot =
        |world: &mut World| crate::process_fx::command(world, fixture.owner, 0, &[], "").unwrap();
    let source_policy = |world: &World| {
        crate::world_scene::get_model(world, fixture.view)
            .unwrap()
            .instance
            .sources
            .iter()
            .map(|source| (source.visible, source.sample_hidden, source.graphics_auto))
            .collect::<Vec<_>>()
    };
    let before_owner = snapshot(&mut fixture.world);
    let before_sources = source_policy(&fixture.world);
    let before_resets = headband_resets(&mut fixture.world);
    assert_eq!(
        rebind_headband_scenes(&mut fixture.world, fixture.owner, rows),
        Err("Head band scene bindings attached"),
        "live attachments must retain their original slot-to-scene reset identities"
    );
    assert_eq!(snapshot(&mut fixture.world), before_owner);
    assert_eq!(source_policy(&fixture.world), before_sources);
    assert_eq!(headband_resets(&mut fixture.world), before_resets);
    crate::process_fx::validate_headband_bindings(
        &fixture.world,
        fixture.owner,
        &fixture.scenes.map(|scene| [3, scene, 1]),
    )
    .unwrap();
}

#[test]
fn native_character_headband_rebind_rejects_swapped_attached_slots() {
    let mut fixture = headband_fixture(true);
    attach_head_band(
        &mut fixture.world,
        fixture.view,
        fixture.actor,
        &fixture.node,
        fixture.sources,
        fixture.owner,
    )
    .unwrap();
    assert_eq!(
        refresh_headband(&mut fixture, 10),
        [true, false, false, false]
    );
    let mut rows = fixture.scenes.map(|scene| [3, scene, 1]);
    rows.swap(0, 1);
    reject_headband_rebinding(&mut fixture, &rows);
    crate::process_fx::command(&mut fixture.world, fixture.owner, 4, &[0., 20.], "").unwrap();
    assert_eq!(
        refresh_headband(&mut fixture, 20),
        [false, true, false, false]
    );
    assert_eq!(headband_resets(&mut fixture.world), 1);
}

#[test]
fn native_character_headband_rebind_rejects_another_scene_group_after_attachment() {
    use openkart_simulation::app_runtime as core;
    let mut fixture = headband_fixture(true);
    attach_head_band(
        &mut fixture.world,
        fixture.view,
        fixture.actor,
        &fixture.node,
        fixture.sources,
        fixture.owner,
    )
    .unwrap();
    let other_scenes: [u32; 4] = core::in_world(&mut fixture.world, || {
        std::array::from_fn(|_| core::batch(&[39], &[1., 0., 1., 0., 0., 1.]).unwrap()[0] as u32)
    });
    assert!(other_scenes
        .iter()
        .all(|scene| !fixture.scenes.contains(scene)));
    reject_headband_rebinding(&mut fixture, &other_scenes.map(|scene| [3, scene, 1]));
    assert_eq!(
        refresh_headband(&mut fixture, 10),
        [true, false, false, false]
    );
}

#[test]
fn native_character_headband_rebind_is_idempotent_and_reset_does_not_release_bindings() {
    let mut fixture = headband_fixture(true);
    attach_head_band(
        &mut fixture.world,
        fixture.view,
        fixture.actor,
        &fixture.node,
        fixture.sources,
        fixture.owner,
    )
    .unwrap();
    let rows = fixture.scenes.map(|scene| [3, scene, 1]);
    let before = crate::process_fx::command(&mut fixture.world, fixture.owner, 0, &[], "").unwrap();
    rebind_headband_scenes(&mut fixture.world, fixture.owner, &rows).unwrap();
    assert_eq!(
        crate::process_fx::command(&mut fixture.world, fixture.owner, 0, &[], "").unwrap(),
        before
    );
    assert_eq!(headband_resets(&mut fixture.world), 0);
    crate::process_fx::command(&mut fixture.world, fixture.owner, 2, &[100.], "").unwrap();
    assert_eq!(headband_resets(&mut fixture.world), 4);
    assert_eq!(
        refresh_headband(&mut fixture, 100),
        [true, false, false, false]
    );
    rebind_headband_scenes(&mut fixture.world, fixture.owner, &rows).unwrap();
    assert_eq!(headband_resets(&mut fixture.world), 4);
    let mut swapped = rows;
    swapped.swap(0, 1);
    reject_headband_rebinding(&mut fixture, &swapped);
}

#[test]
fn native_character_headband_rebind_preserves_unattached_legacy_binding_commands() {
    let mut fixture = headband_fixture(true);
    let rows = fixture.scenes.map(|scene| [3, scene, 1]);
    let mut swapped = rows;
    swapped.swap(0, 1);
    rebind_headband_scenes(&mut fixture.world, fixture.owner, &swapped).unwrap();
    crate::process_fx::validate_headband_bindings(&fixture.world, fixture.owner, &swapped).unwrap();
    assert!(crate::world_scene::get_model(&fixture.world, fixture.view)
        .unwrap()
        .instance
        .sources
        .iter()
        .all(|source| !source.sample_hidden));
    assert_eq!(headband_resets(&mut fixture.world), 0);
    rebind_headband_scenes(&mut fixture.world, fixture.owner, &rows).unwrap();
    attach_head_band(
        &mut fixture.world,
        fixture.view,
        fixture.actor,
        &fixture.node,
        fixture.sources,
        fixture.owner,
    )
    .unwrap();
    assert_eq!(
        refresh_headband(&mut fixture, 10),
        [true, false, false, false]
    );
}

#[test]
fn native_character_headband_rebind_retains_scene_identity_until_actual_view_disposal() {
    let mut fixture = headband_fixture(true);
    attach_head_band(
        &mut fixture.world,
        fixture.view,
        fixture.actor,
        &fixture.node,
        fixture.sources,
        fixture.owner,
    )
    .unwrap();
    let mut swapped = fixture.scenes.map(|scene| [3, scene, 1]);
    swapped.swap(0, 1);
    crate::views::remove_view(&mut fixture.world, fixture.view).unwrap();
    assert!(
        validate_character_node(&fixture.world, fixture.view, fixture.actor, &fixture.node)
            .is_err()
    );
    reject_headband_rebinding(&mut fixture, &swapped);
    crate::world_scene::dispose(&mut fixture.world, fixture.view).unwrap();
    assert!(crate::world_scene::get_model(&fixture.world, fixture.view).is_none());
    rebind_headband_scenes(&mut fixture.world, fixture.owner, &swapped).unwrap();
    crate::process_fx::validate_headband_bindings(&fixture.world, fixture.owner, &swapped).unwrap();
    assert_eq!(headband_resets(&mut fixture.world), 0);
    assert!(crate::process_fx::drop_owner(
        &mut fixture.world,
        fixture.owner
    ));
    assert!(!crate::process_fx::drop_owner(
        &mut fixture.world,
        fixture.owner
    ));
    assert_eq!(
        rebind_headband_scenes(&mut fixture.world, fixture.owner, &swapped),
        Err("Decoration owner disposed")
    );
    assert_eq!(crate::process_fx::count(&fixture.world), 0);
}

#[test]
fn native_character_headband_rebind_preserves_live_legacy_attachment_identity_too() {
    let mut fixture = headband_fixture(true);
    let mut bindings = vec![u32::MAX];
    for (slot, source) in fixture.sources.into_iter().enumerate() {
        bindings.extend([
            source,
            fixture.actor,
            fixture.node.node,
            fixture.owner,
            slot as u32,
            1,
        ]);
    }
    crate::world_scene::attachments(&mut fixture.world, fixture.view, &bindings).unwrap();
    let rows = fixture.scenes.map(|scene| [3, scene, 1]);
    rebind_headband_scenes(&mut fixture.world, fixture.owner, &rows).unwrap();
    let mut swapped = rows;
    swapped.swap(0, 1);
    reject_headband_rebinding(&mut fixture, &swapped);
}

// The public ABI34 adapters carry NS-1 on reserved integer prefixes. These
// tests exercise that exact wire reader, in addition to the topology helpers
// above. Rejecting query errors are Strings and are safe on native CPU hosts.
#[derive(Debug, PartialEq)]
struct QueryState {
    input: [f64; 64],
    matrices: Vec<[f64; 16]>,
    visible: Vec<bool>,
    prepared_time: Option<f64>,
    publication_revision: u64,
    resource_generation: u64,
    sealed: bool,
    pose_revision: u32,
    math_ports: u64,
    actors: Vec<Entity>,
    views: usize,
    entities: usize,
    generation: u32,
    active: bool,
}

fn query_state(world: &World, view: u32, actor: u32) -> QueryState {
    let model = crate::world_scene::get_model(world, view).unwrap();
    let resident = crate::world_scene::actor(world, view, actor as usize).unwrap();
    let owner = world.resource::<crate::simulation::Owner>();
    QueryState {
        input: resident.input,
        matrices: resident.matrices.clone(),
        visible: resident.visible.clone(),
        prepared_time: model.view.prepared_time,
        publication_revision: model.view.revision,
        resource_generation: model.view.resource_generation,
        sealed: model.view.sealed,
        pose_revision: model.instance.race_pose_revision,
        math_ports: model.instance.math_ports,
        actors: model.instance.actors.clone(),
        views: world.resource::<crate::views::Handles>().views.len(),
        entities: world.entities().len() as usize,
        generation: owner.generation,
        active: owner.active,
    }
}

fn validate_request(node: NativeNodeRef) -> Vec<u32> {
    vec![
        QUERY,
        1,
        2,
        node.schema,
        node.runtime,
        node.view,
        node.actor,
        node.object as u32,
        node.node,
    ]
}

#[test]
fn native_character_query_wire_preserves_ns1_admission_socket_and_validation_contracts() {
    assert_eq!(QUERY, 0xffff_ffff);
    assert_eq!(ATTACH, 0xffff_fffe);
    let mut world = world();
    let view = view(&mut world);
    let admitted = install(&mut world, view, graph());
    update(crate::world_scene::actor_mut(&mut world, view, admitted.actor as usize).unwrap());
    let before = query_state(&world, view, admitted.actor);
    let manifest = query(&world, view, admitted.actor, &[QUERY, 1, 0]).unwrap();
    assert_eq!(
        &manifest[..8],
        &[
            1.,
            admitted.runtime as f64,
            view as f64,
            admitted.actor as f64,
            22.,
            15.,
            10.,
            3.
        ]
    );
    assert_eq!(
        &manifest[8..],
        &[
            10., 3., 20., 4., 30., 7., 31., 8., 32., 11., 40., 12., 41., 13., 42., 14., 43., 15.,
            44., 16., 50., 17., 51., 18., 52., 19., 53., 20., 54., 21.,
        ]
    );
    assert_eq!(manifest.len(), 8 + 15 * 2);
    assert_eq!(
        query(&world, view, admitted.actor, &[QUERY, 1, 1]).unwrap(),
        vec![
            1.,
            admitted.runtime as f64,
            view as f64,
            admitted.actor as f64,
            10.,
            3.
        ]
    );
    assert_eq!(
        query(&world, view, admitted.actor, &[QUERY, 1, 1, 3, 3]).unwrap(),
        vec![
            1.,
            admitted.runtime as f64,
            view as f64,
            admitted.actor as f64,
            54.,
            21.
        ]
    );
    assert_eq!(
        query(&world, view, admitted.actor, &[QUERY, 1, 1, 2, 3]).unwrap(),
        vec![
            1.,
            admitted.runtime as f64,
            view as f64,
            admitted.actor as f64,
            44.,
            16.
        ]
    );
    let node = NativeNodeRef {
        schema: 1,
        runtime: admitted.runtime,
        view,
        actor: admitted.actor,
        object: 54,
        node: 21,
    };
    assert_eq!(
        query(&world, view, admitted.actor, &validate_request(node)).unwrap(),
        vec![21.]
    );
    assert_eq!(
        query_state(&world, view, admitted.actor),
        before,
        "cold queries cannot advance pose, placement, publication, or owner state"
    );
}

#[test]
fn native_character_query_wire_rejects_schema_length_operation_and_path_without_writes() {
    let source = graph();
    let mut world = world();
    let view = view(&mut world);
    let admitted = install(&mut world, view, source.clone());
    let node = character_socket(&world, view, admitted.actor, &[3, 3]).unwrap();
    let valid = validate_request(node);
    let mut overlong = valid.clone();
    overlong.push(0);
    let mut deep = vec![QUERY, 1, 1];
    deep.extend([0; 257]);
    let rejected = vec![
        vec![],
        vec![QUERY],
        vec![QUERY, 1],
        vec![ATTACH, 1, 0],
        vec![QUERY, 0, 0],
        vec![QUERY, 2, 0],
        vec![QUERY, 1, 3],
        vec![QUERY, 1, u32::MAX],
        vec![QUERY, 1, 0, 0],
        vec![QUERY, 1, 2],
        valid[..8].to_vec(),
        overlong,
        vec![QUERY, 1, 1, 3, 99],
        vec![QUERY, 1, 1, u32::MAX],
        deep,
    ];
    let before = query_state(&world, view, admitted.actor);
    let leases = Arc::strong_count(&source);
    for request in rejected {
        assert!(
            query(&world, view, admitted.actor, &request).is_err(),
            "request {request:?}"
        );
        assert_eq!(query_state(&world, view, admitted.actor), before);
        assert_eq!(
            Arc::strong_count(&source),
            leases,
            "failed queries retain no new source leases"
        );
    }
    assert_eq!(
        query(&world, view, admitted.actor, &valid).unwrap(),
        vec![21.],
        "rejections leave a valid query retryable"
    );
}

#[test]
fn native_character_query_wire_rejects_foreign_scopes_and_object_node_tampering() {
    let source = graph();
    let (mut first_world, mut second_world) = (world(), world());
    let first_view = view(&mut first_world);
    let second_view = view(&mut second_world);
    let first = install(&mut first_world, first_view, source.clone());
    let second = install(&mut second_world, second_view, source.clone());
    assert_eq!((first_view, first.actor), (second_view, second.actor));
    assert_ne!(first.runtime, second.runtime);
    let node = character_socket(&first_world, first_view, first.actor, &[3, 3]).unwrap();
    let wire = validate_request(node);
    let before_foreign = query_state(&second_world, second_view, second.actor);
    assert!(
        query(&second_world, second_view, second.actor, &wire).is_err(),
        "matching view/actor/Object47/node numbers do not cross Main Worlds"
    );
    assert_eq!(
        query_state(&second_world, second_view, second.actor),
        before_foreign
    );

    let sibling = install(&mut first_world, first_view, source.clone());
    let other_view = view(&mut first_world);
    let other = install(&mut first_world, other_view, source);
    let before = query_state(&first_world, first_view, first.actor);
    assert!(query(&first_world, first_view, sibling.actor, &wire).is_err());
    assert!(query(&first_world, other_view, other.actor, &wire).is_err());
    assert!(query(&first_world, first_view, u32::MAX, &wire).is_err());
    // Prefix fields are checked separately from the six-field NativeNodeRef.
    for (index, value) in [
        (3, 2),
        (4, second.runtime),
        (5, other_view),
        (6, sibling.actor),
        (7, 44),
        (7, 65536),
        (8, 16),
        (8, 22),
        (8, u32::MAX),
    ] {
        let mut bad = wire.clone();
        bad[index] = value;
        assert!(
            query(&first_world, first_view, first.actor, &bad).is_err(),
            "tampered wire field {index}={value}"
        );
        assert_eq!(query_state(&first_world, first_view, first.actor), before);
    }
    assert_eq!(
        query(&first_world, first_view, first.actor, &wire).unwrap(),
        vec![21.]
    );
}

#[test]
fn native_character_query_wire_revokes_released_views_and_stale_sessions() {
    let source = graph();
    let mut world = world();
    let old_view = view(&mut world);
    let admitted = install(&mut world, old_view, source.clone());
    let node = character_socket(&world, old_view, admitted.actor, &[3, 3]).unwrap();
    let requests = vec![
        vec![QUERY, 1, 0],
        vec![QUERY, 1, 1, 3, 3],
        validate_request(node),
    ];
    // Test both session predicates without going through a rejecting RuntimeError.
    for (active, generation) in [(false, 3), (true, 4)] {
        {
            let mut owner = world.resource_mut::<crate::simulation::Owner>();
            owner.active = active;
            owner.generation = generation;
        }
        let before = query_state(&world, old_view, admitted.actor);
        for request in &requests {
            assert!(query(&world, old_view, admitted.actor, request).is_err());
            assert_eq!(query_state(&world, old_view, admitted.actor), before);
        }
    }
    {
        let mut owner = world.resource_mut::<crate::simulation::Owner>();
        owner.active = true;
        owner.generation = 3;
    }
    crate::views::remove_view(&mut world, old_view).unwrap();
    assert!(
        crate::world_scene::get_model(&world, old_view).is_some(),
        "view revocation precedes deferred model cleanup"
    );
    let before = query_state(&world, old_view, admitted.actor);
    for request in &requests {
        assert!(query(&world, old_view, admitted.actor, request).is_err());
        assert_eq!(query_state(&world, old_view, admitted.actor), before);
    }
    assert_eq!(Arc::strong_count(&source), 2);
    crate::world_scene::dispose(&mut world, old_view).unwrap();
    assert_eq!(Arc::strong_count(&source), 1);
    for request in &requests {
        assert!(query(&world, old_view, admitted.actor, request).is_err());
    }
    let current_view = view(&mut world);
    assert_ne!(current_view, old_view);
    let current = install(&mut world, current_view, source.clone());
    assert!(
        query(&world, current_view, current.actor, &requests[2]).is_err(),
        "a new view cannot revive the previous view's native node"
    );
    assert!(query(&world, current_view, current.actor, &[QUERY, 1, 0]).is_ok());
    crate::views::remove_view(&mut world, current_view).unwrap();
    crate::world_scene::dispose(&mut world, current_view).unwrap();
    assert_eq!(Arc::strong_count(&source), 1);
}

#[test]
fn native_character_headband_public_attachment_wire_reuses_existing_four_slot_owner() {
    let mut fixture = headband_fixture(true);
    let node = fixture.node;
    let mut wire = vec![
        ATTACH,
        1,
        fixture.actor,
        node.schema,
        node.runtime,
        node.view,
        node.actor,
        node.object as u32,
        node.node,
        fixture.owner,
    ];
    wire.extend(fixture.sources);
    assert_eq!(wire.len(), 14);
    // Success does not construct RuntimeError; malformed public attachment errors
    // are tested in host, while the checked CPU failure cases above stay valid.
    attach_wire(&mut fixture.world, fixture.view, &wire).unwrap();
    assert_eq!(
        refresh_headband(&mut fixture, 10),
        [true, false, false, false]
    );
    crate::process_fx::command(&mut fixture.world, fixture.owner, 4, &[3., 20.], "").unwrap();
    assert_eq!(
        refresh_headband(&mut fixture, 20),
        [false, false, false, true]
    );
    crate::views::remove_view(&mut fixture.world, fixture.view).unwrap();
    crate::world_scene::dispose(&mut fixture.world, fixture.view).unwrap();
    assert_eq!(
        fixture
            .world
            .query::<&NativeCharacterTopology>()
            .iter(&fixture.world)
            .count(),
        0
    );
    assert_eq!(
        crate::process_fx::count(&fixture.world),
        1,
        "the view borrows the application's ProcessFX owner"
    );
    assert!(crate::process_fx::drop_owner(
        &mut fixture.world,
        fixture.owner
    ));
    assert_eq!(crate::process_fx::count(&fixture.world), 0);
}

#[test]
fn native_character_upload_gate_rejects_revoked_views_and_sessions_before_admission() {
    let source = graph();
    let plan = character(source.clone(), &descriptor()).unwrap();
    let mut world = world();
    let view = view(&mut world);
    let snapshot = |world: &World| {
        let model = crate::world_scene::get_model(world, view).unwrap();
        let owner = world.resource::<crate::simulation::Owner>();
        (
            model.instance.actors.clone(),
            (
                model.instance.geometries.len(),
                model.instance.materials.len(),
                model.instance.draws.len(),
                model.instance.sources.len(),
            ),
            (
                model.view.prepared_time,
                model.view.revision,
                model.view.resource_generation,
                model.view.sealed,
                model.instance.race_pose_revision,
                model.instance.math_ports,
            ),
            (owner.generation, owner.active),
            (
                world.resource::<crate::views::Handles>().views.len(),
                world.entities().len(),
            ),
        )
    };
    let before = snapshot(&world);
    let admitted = character_view(&world, view).unwrap();
    assert_eq!(admitted.session, 3);
    assert!(
        admitted.instance.actors.is_empty(),
        "upload must be allowed before an actor exists"
    );
    assert_eq!(snapshot(&world), before);
    assert_eq!(Arc::strong_count(&source), 2);

    for (active, generation) in [(false, 3), (true, 4)] {
        {
            let mut owner = world.resource_mut::<crate::simulation::Owner>();
            owner.active = active;
            owner.generation = generation;
        }
        let before = snapshot(&world);
        assert_eq!(
            character_view(&world, view).err().unwrap(),
            "Stale native character session"
        );
        assert_eq!(snapshot(&world), before);
        assert_eq!(
            Arc::strong_count(&source),
            2,
            "admission checks cannot acquire source leases"
        );
    }
    {
        let mut owner = world.resource_mut::<crate::simulation::Owner>();
        owner.active = true;
        owner.generation = 3;
    }
    assert!(
        character_view(&world, view).is_ok(),
        "rejection leaves a live view retryable"
    );
    crate::views::remove_view(&mut world, view).unwrap();
    assert!(
        crate::world_scene::get_model(&world, view).is_some(),
        "deferred model is still retained"
    );
    let before = snapshot(&world);
    assert_eq!(
        character_view(&world, view).err().unwrap(),
        "Stale native character view"
    );
    assert_eq!(snapshot(&world), before);
    assert_eq!(Arc::strong_count(&source), 2);
    crate::world_scene::dispose(&mut world, view).unwrap();
    assert!(character_view(&world, view).is_err());
    drop(plan);
    assert_eq!(
        Arc::strong_count(&source),
        1,
        "failed admission retains no hidden graph owner"
    );
}
