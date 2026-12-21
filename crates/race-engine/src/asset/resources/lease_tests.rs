use super::*;

fn canonical() -> Arc<AssetGraph> {
    Arc::new(AssetGraph {
        root: json!({"root":{"$objectValue":1}}),
        objects: BTreeMap::from([(
            1,
            json!({"kind":"node","className":"Relement","name":"root","position":[0,0,0],"scale":[1,1,1],"slots":[null,null,null,null,null,null,null,null,null,null,null],"children":[]}),
        )]).into(),
        fields: BTreeMap::from([(2, json!({"mesh":[1,2,3,4]}).into())]),
        base: None,
        road_records: Default::default(),
    })
}
fn options() -> Value {
    json!({"roots":[1],"serialized":[],"poses":[],"invisible":[],"matrixOnly":[],"alpha":[],"z":[]})
}

#[test]
fn variants_share_immutable_payload_and_isolate_changed_rows() {
    let base = canonical();
    let mut a = crate::asset_core_scene::variant(&base, &options()).unwrap();
    let b = crate::asset_core_scene::variant(&base, &options()).unwrap();
    assert!(a.objects.is_empty());
    assert!(a.fields.is_empty());
    assert!(std::ptr::eq(a.field(2).unwrap(), base.field(2).unwrap()));
    a.object_mut(1).unwrap()["position"] = json!([2, 3, 4]);
    assert_eq!(a.objects.len(), 1);
    assert_eq!(b.object(1).unwrap()["position"], json!([0, 0, 0]));
    assert_eq!(base.object(1).unwrap()["position"], json!([0, 0, 0]));
    let materialized = AssetGraph {
        root: a.root.clone(),
        objects: a
            .objects_view()
            .into_iter()
            .map(|(id, value)| (id, value.clone()))
            .collect::<BTreeMap<_, _>>()
            .into(),
        fields: a
            .fields_view()
            .into_iter()
            .map(|(id, value)| (id, value.clone()))
            .collect(),
        base: None,
        road_records: Default::default(),
    };
    assert_eq!(
        serde_json::to_string(&a).unwrap(),
        serde_json::to_string(&materialized).unwrap()
    );
    let nested = AssetGraph::derived(&Arc::new(a));
    assert!(Arc::ptr_eq(nested.base.as_ref().unwrap(), &base));
    assert_eq!(nested.object(1).unwrap()["position"], json!([2, 3, 4]));
}

#[test]
fn owner_first_release_and_failed_override_leave_shared_graph_valid() {
    let base = canonical();
    let weak = Arc::downgrade(&base);
    let a = crate::asset_core_scene::variant(&base, &options()).unwrap();
    let mut invalid = options();
    invalid["serialized"] = json!([[999,{"position":[1,2,3],"scale":[1,1,1]}]]);
    assert!(crate::asset_core_scene::variant(&base, &invalid).is_err());
    assert_eq!(base.object(1).unwrap()["position"], json!([0, 0, 0]));
    drop(base);
    assert!(weak.upgrade().is_some());
    assert_eq!(a.field(2).unwrap()["mesh"], json!([1, 2, 3, 4]));
    drop(a);
    assert!(weak.upgrade().is_none());
}

#[test]
fn retained_handles_share_one_registry_and_retire_independently() {
    for owner_first in [true, false] {
        let before = resource_asset_stats();
        let mut graph = canonical().as_ref().clone();
        graph.object_mut(1).unwrap()["transform"] =
            json!([[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]);
        let owner = ResourceAsset::from_graph(graph, 123).unwrap();
        let mut copy = owner.retain().unwrap();
        let (a, b) = (owner.handle(), copy.handle());
        assert_ne!(a, b);
        assert!(Arc::ptr_eq(
            &asset_graph(a).unwrap(),
            &asset_graph(b).unwrap()
        ));
        assert_eq!(resource_asset_stats()[0], before[0] + 2.);
        assert_eq!(resource_asset_stats()[1], before[1] + 123.);
        assert!(copy.scene_scale(99, &[1.; 3]).is_err());
        assert!(Arc::ptr_eq(
            &asset_graph(a).unwrap(),
            &asset_graph(b).unwrap()
        ));
        copy.scene_scale(1, &[2.; 3]).unwrap();
        assert_eq!(
            asset_graph(b).unwrap().object(1).unwrap()["nativeSerializedScale"],
            json!([2., 2., 2.])
        );
        assert!(asset_graph(a).unwrap().object(1).unwrap()["nativeSerializedScale"].is_null());
        let (first, last) = if owner_first {
            (owner, copy)
        } else {
            (copy, owner)
        };
        let (old, live) = (first.handle(), last.handle());
        drop(first);
        assert_eq!(
            asset_graph(old).err().as_deref(),
            Some("Stale native resource handle")
        );
        assert!(Arc::ptr_eq(&asset_graph(live).unwrap(), &last.graph));
        assert_eq!(
            resource_asset_stats()[1],
            before[1] + if owner_first { 0. } else { 123. }
        );
        drop(last);
        assert!(asset_graph(live).is_err());
        assert_eq!(resource_asset_stats(), before);
    }
}

#[test]
fn offline_motion_checks_the_session_before_resolving_roots() {
    let mut world = bevy::prelude::World::new();
    world.insert_resource(crate::simulation::Owner {
        active: true,
        generation: 1,
        ..Default::default()
    });
    let graph = canonical();
    assert_eq!(
        crate::asset_core_scene::sample_track_motion(&mut world, &graph, &[999], &[0.]),
        Err("Offline motion sampling requires an idle runtime")
    );
}

#[test]
fn pet_face_lookup_preserves_order_duplicates_and_invalid_ids() {
    for (map, expected) in [
        (json!([3, 1, 3, 0]), Ok(vec![3, 1, 3, 0])),
        (json!([1.5]), Err("invalid Pet face identity".to_owned())),
    ] {
        let mut graph = canonical().as_ref().clone();
        graph.root = json!({"className":"PetSequence","map":map});
        let asset = ResourceAsset::from_graph(graph, 0).unwrap();
        assert_eq!(asset.pet_faces().map_err(|e| e.to_string()), expected);
    }
}

#[test]
fn sessions_register_independent_leases_over_prepared_data() {
    let graph = canonical();
    let first = ResourceAsset::from_shared_graph(graph.clone(), 0).unwrap();
    let second = ResourceAsset::from_shared_graph(graph.clone(), 0).unwrap();
    assert_ne!(first.handle(), second.handle());
    assert!(Arc::ptr_eq(&asset_graph(first.handle()).unwrap(), &graph));
    drop(first);
    assert!(Arc::ptr_eq(&asset_graph(second.handle()).unwrap(), &graph));
}
