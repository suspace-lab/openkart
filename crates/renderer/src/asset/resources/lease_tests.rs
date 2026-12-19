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
