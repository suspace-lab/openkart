use super::geometry::encode_layouts;
use super::patch_and_query::{
    motion_offsets, source_delta, source_metadata, try_patch_with_fields, PatchHeader, SourceField,
};
use super::*;
use serde_json::json;

fn node(id: u32, kind: &str, attrs: Value, children: Value) -> Value {
    json!({"id":id,"kind":kind,"attrs":attrs,"children":children,"meta":{}})
}
fn install(world: &mut World, input: &Value) -> Entity {
    let mut tree = Tree::read(input).unwrap();
    tree.relayout().unwrap();
    let e = world.spawn(tree).id();
    world.init_resource::<Trees>();
    world.resource_mut::<Trees>().handles.insert(1, e);
    e
}
fn install_authored(world: &mut World, input: &Value) -> Entity {
    let handle = create(world, &input.to_string()).unwrap();
    assert_eq!(handle, 1);
    entity(world, handle).unwrap()
}
fn authored_delta(tree: &Tree, packet: &mut Value) -> Vec<super::node::NodeEdit> {
    let rows = std::mem::take(packet["nodes"].as_array_mut().unwrap())
        .into_iter()
        .map(crate::tree_source::SourceInput::RawJson)
        .collect();
    source_delta(tree, &PatchHeader::from_wire(packet), rows)
        .unwrap()
        .0
}
fn fixture(rect: &str) -> Value {
    json!({"root":1,"nodes":[
        node(1,"Panel",json!([["windowRect","0 0 800 600"]]),json!([2])),
        node(2,"Panel",json!([["visible","false"],["windowRect",rect]]),json!([]))
    ],"defaults":{}})
}

fn assert_source(tree: &Tree, id: u32, wire: &Value) {
    let source = &tree.source_rows[&id];
    assert_eq!(source.kind, wire["kind"]);
    assert_eq!(json!(source.attrs), wire["attrs"]);
    assert_eq!(json!(source.children), wire["children"]);
    assert_eq!(
        source.meta,
        source_metadata(wire["meta"].as_object().unwrap())
    );
}

#[test]
fn authored_binding_errors_precede_unbound_rows_and_the_tree_header() {
    let bound = json!({"id":1,"kind":"Panel","attrs":[],"children":[],
        "meta":{"sourceBindings":true,"panelAnimation":{}}});
    let input = json!({"root":"bad","nodes":[null,bound]});
    assert_eq!(
        create(&mut World::new(), &input.to_string()).unwrap_err(),
        "Unexpected UI panel scale animation"
    );

    let mut world = World::new();
    let e = install(&mut world, &fixture("10 20 110 120"));
    let before = encode_layouts(&world.get::<Tree>(e).unwrap().layouts);
    let patch = json!({"root":1,"sourceRows":true,"nodes":[null,bound]});
    assert_eq!(
        try_patch_with_fields(&mut world, 1, &patch.to_string(), &[], &[]).unwrap_err(),
        "Unexpected UI panel scale animation"
    );
    assert_eq!(
        encode_layouts(&world.get::<Tree>(e).unwrap().layouts),
        before
    );
}

#[test]
fn packet_without_a_node_list_keeps_the_current_layout() {
    let mut world = World::new();
    let entity = install(&mut world, &fixture("10 20 110 120"));
    let tree = world.get::<Tree>(entity).unwrap();
    let layout = encode_layouts(&tree.layouts);
    let revision = tree.revision;
    for packet in ["null", "true", "[1]", r#"{"nodes":null}"#] {
        assert_eq!(
            try_patch_with_fields(&mut world, 1, packet, &[], &[]).unwrap(),
            revision
        );
        assert_eq!(
            encode_layouts(&world.get::<Tree>(entity).unwrap().layouts),
            layout
        );
    }
}

#[test]
fn accepted_source_fields_compare_exact_f64_bits_and_shape() {
    let field = |value: Value| SourceField::read(&value);
    assert_eq!(
        field(json!({"number":9007199254740993u64,"other":[true,null]})),
        field(json!({"other":[true,null],"number":9007199254740992.})),
    );
    assert_ne!(field(json!([0])), field(json!([-0.])));
    assert_ne!(field(json!({"field":null})), field(json!({})));
    assert_ne!(field(json!(["ab", "c"])), field(json!(["a", "bc"])));
}

#[test]
fn anchored_window_offset_is_preserved_on_initial_layout_and_updates() {
    let mut attached = node(3, "Panel", json!([["windowRect", "0 0 80 20"]]), json!([]));
    attached["meta"]["constraint"] = json!({"target":2,"edge":"below","offset":{"x":5,"y":37}});
    let input = json!({"root":1,"nodes":[
        node(1,"Panel",json!([["windowRect","0 0 800 600"]]),json!([2,3])),
        node(2,"Panel",json!([["windowRect","20 30 120 78"]]),json!([])),
        attached.clone()
    ],"defaults":{}});
    let mut world = World::new();
    let entity = install(&mut world, &input);
    let bounds = |world: &World| {
        world
            .get::<Tree>(entity)
            .unwrap()
            .layouts
            .iter()
            .find(|layout| layout.node == 3)
            .unwrap()
            .rect
            .array()
    };
    assert_eq!(bounds(&world), [25., 115., 80., 20.]);
    attached["meta"]["constraint"]["offset"] = json!({"x":0,"y":0});
    let packet = json!({"root":1,"sourceRows":true,"nodes":[attached]});
    try_patch_with_fields(&mut world, 1, &packet.to_string(), &[], &[]).unwrap();
    assert_eq!(bounds(&world), [20., 78., 80., 20.]);
}

#[test]
fn motion_offsets_commit_layout_and_source_rows_without_replacing_the_tree() {
    let mut world = World::new();
    let input = json!({"root":1,"nodes":[
        node(1,"Panel",json!([["windowRect","0 0 800 600"]]),json!([2])),
        {"id":2,"kind":"Panel","attrs":[["windowRect","10 20 110 70"]],"children":[3],
            "meta":{"motion":{"offset":[0,0],"clip":true}}},
        node(3,"Panel",json!([["windowRect","5 5 95 45"]]),json!([]))
    ],"defaults":{}});
    let e = install(&mut world, &input);
    for shift in [35.5, 14.25, 0.] {
        let mut row = input["nodes"][1].clone();
        row["meta"]["motion"]["offset"] = json!([0, shift]);
        let packet = json!({"root":1,"sourceRows":true,"nodes":[row]});
        let tree = world.get::<Tree>(e).unwrap();
        let mut header = packet.clone();
        let delta = authored_delta(tree, &mut header);
        assert!(motion_offsets(tree, &PatchHeader::from_wire(&header), Some(&delta)).is_some());
        let old_revision = tree.revision;
        let revision = try_patch_with_fields(&mut world, 1, &packet.to_string(), &[], &[]).unwrap();
        assert_eq!(revision, old_revision + 1);
        let tree = world.get::<Tree>(e).unwrap();
        let child = tree.layouts.iter().find(|layout| layout.node == 3).unwrap();
        assert_eq!(child.rect.array(), [15., 25. + shift, 90., 40.]);
        assert_eq!(child.clip.unwrap().array(), [10., 20., 100., 50.]);
        assert_eq!(
            tree.source_rows[&2].meta["motion"],
            SourceField::read(&json!({"offset":[0,shift],"clip":true}))
        );
        assert!(tree.paint_dirty);
    }

    let mut row = input["nodes"][1].clone();
    row["meta"]["motion"] = Value::Null;
    let packet = json!({"root":1,"sourceRows":true,"nodes":[row]});
    let tree = world.get::<Tree>(e).unwrap();
    let mut header = packet.clone();
    let delta = authored_delta(tree, &mut header);
    assert!(motion_offsets(tree, &PatchHeader::from_wire(&header), Some(&delta)).is_none());
    try_patch_with_fields(&mut world, 1, &packet.to_string(), &[], &[]).unwrap();
    let tree = world.get::<Tree>(e).unwrap();
    assert!(tree.nodes[&2].motion.is_none());
    assert_eq!(
        tree.source_rows[&2].meta["motion"],
        SourceField::read(&Value::Null)
    );
}

#[test]
fn authored_motion_and_text_update_together_and_keep_metadata_shape() {
    for compiled in [false, true] {
        let mut world = World::new();
        let mut input = fixture("10 20 110 120");
        input["nodes"][1]["attrs"][0][1] = json!("true");
        input["nodes"][1]["meta"] = json!({
            "sourceBindings":compiled, "imageAliases":{}, "slotBinding":null,
            "choice":false, "controlOwner":false, "action":false, "pageActions":false,
            "motion":{"offset":[0,0],"clip":true},
            "displayText":"old display", "layoutText":"old layout", "translatedText":"old translation",
            "customField":{"values":[0.0,true]}
        });
        let e = install_authored(&mut world, &input);
        let mut row = input["nodes"][1].clone();
        row["meta"]["motion"]["offset"] = json!([3, 5]);
        row["meta"]["displayText"] = json!("new");
        row["meta"]["layoutText"] = Value::Null;
        row["meta"]["translatedText"] = json!(12);
        let packet = |row: &Value| json!({"root":1,"sourceRows":true,"nodes":[row]});
        try_patch_with_fields(&mut world, 1, &packet(&row).to_string(), &[], &[]).unwrap();
        let tree = world.get::<Tree>(e).unwrap();
        let node = &tree.nodes[&2];
        assert_eq!(node.motion.as_ref().unwrap().offset, [3., 5.]);
        let text = &node.presentation.text;
        assert_eq!(text.display, "new");
        assert!(text.layout.is_empty());
        assert!(text.translated.is_empty());
        let accepted = &tree.source_rows[&2].meta;
        for key in ["displayText", "layoutText", "translatedText"] {
            assert_eq!(accepted[key], SourceField::read(&row["meta"][key]));
        }
        row["meta"]["customField"]["values"][0] = json!(-0.0);
        try_patch_with_fields(&mut world, 1, &packet(&row).to_string(), &[], &[]).unwrap();
        let tree = world.get::<Tree>(e).unwrap();
        let node = &tree.nodes[&2];
        assert_eq!(
            tree.source_rows[&2].meta["customField"],
            SourceField::read(&row["meta"]["customField"])
        );
        assert_eq!(
            serde_json::from_str::<Value>(node.metadata.as_ref().unwrap()["customField"].get())
                .unwrap()["values"][0]
                .as_f64()
                .unwrap()
                .to_bits(),
            (-0.0f64).to_bits()
        );

        row["meta"].as_object_mut().unwrap().remove("displayText");
        try_patch_with_fields(&mut world, 1, &packet(&row).to_string(), &[], &[]).unwrap();
        let tree = world.get::<Tree>(e).unwrap();
        assert!(tree.nodes[&2].presentation.text.display.is_empty());
        assert!(!tree.source_rows[&2].meta.contains_key("displayText"));
    }
}

#[test]
fn rejected_motion_offsets_keep_geometry_and_previously_accepted_inputs() {
    let mut world = World::new();
    let mut input = fixture("10 20 110 120");
    input["nodes"][1]["attrs"][0][1] = json!("true");
    input["nodes"][1]["meta"]["motion"] = json!({"offset":[0,0],"clip":true});
    let e = install(&mut world, &input);
    let mut row = input["nodes"][1].clone();
    row["meta"]["motion"]["offset"] = json!([0, 20]);
    let packet = json!({"root":1,"sourceRows":true,"nodes":[row]});
    world.get_mut::<Tree>(e).unwrap().revision = u32::MAX;
    let tree = world.get::<Tree>(e).unwrap();
    let mut header = packet.clone();
    let delta = authored_delta(tree, &mut header);
    assert!(motion_offsets(tree, &PatchHeader::from_wire(&header), Some(&delta)).is_some());
    let before = encode_layouts(&tree.layouts);
    assert_eq!(
        try_patch_with_fields(&mut world, 1, &packet.to_string(), &[], &[]).unwrap_err(),
        "UI revision overflow"
    );
    let tree = world.get::<Tree>(e).unwrap();
    assert_eq!(encode_layouts(&tree.layouts), before);
    assert_eq!(tree.nodes[&2].motion.as_ref().unwrap().offset, [0., 0.]);
    assert_source(tree, 2, &input["nodes"][1]);
    assert_eq!(tree.revision, u32::MAX);

    let mut header = packet;
    header["nodes"][0]["meta"]["motion"]["clip"] = json!(false);
    let delta = authored_delta(tree, &mut header);
    assert!(motion_offsets(tree, &PatchHeader::from_wire(&header), Some(&delta)).is_none());
}

#[test]
fn visibility_has_identical_layout_for_typed_and_complete_source_updates() {
    for typed in [false, true] {
        let mut world = World::new();
        let input = fixture("10 20 110 120");
        let e = install(&mut world, &input);
        let before = world.get::<Tree>(e).unwrap().revision;
        let mut child = input["nodes"][1].clone();
        child["attrs"][0][1] = json!("true");
        let packet =
            json!({"root":1,"sourceRows":true,"nodes":if typed {vec![]}else{vec![child.clone()]}});
        let fields = if typed { vec![0, 2, 4, 0, 4] } else { vec![] };
        let units = if typed {
            "true".encode_utf16().collect::<Vec<_>>()
        } else {
            vec![]
        };
        try_patch_with_fields(&mut world, 1, &packet.to_string(), &fields, &units).unwrap();
        let tree = world.get::<Tree>(e).unwrap();
        assert!(tree.revision > before);
        let mut expected_input = input.clone();
        expected_input["nodes"][1] = child;
        let mut expected = Tree::read(&expected_input).unwrap();
        expected.relayout().unwrap();
        assert_eq!(
            encode_layouts(&tree.layouts),
            encode_layouts(&expected.layouts)
        );
        assert_eq!(tree.source_rows[&2].attrs[0][1], "true");
    }
}

#[test]
fn failed_visibility_layout_never_commits_nodes_sources_or_raw_cache() {
    for typed in [false, true] {
        let mut world = World::new();
        let input = fixture("bad rectangle");
        let e = install(&mut world, &input);
        let tree = world.get::<Tree>(e).unwrap();
        let before = (
            encode_layouts(&tree.layouts),
            tree.revision,
            tree.source_rows.clone(),
            tree.raw_sources.rows.clone(),
        );
        let mut child = input["nodes"][1].clone();
        child["attrs"][0][1] = json!("true");
        let packet = json!({"root":1,"sourceRows":true,"nodes":if typed {vec![]}else{vec![child]}});
        let fields = if typed { vec![0, 2, 4, 0, 4] } else { vec![] };
        let units = if typed {
            "true".encode_utf16().collect::<Vec<_>>()
        } else {
            vec![]
        };
        assert!(
            try_patch_with_fields(&mut world, 1, &packet.to_string(), &fields, &units).is_err()
        );
        let tree = world.get::<Tree>(e).unwrap();
        assert_eq!(tree.nodes[&2].a("visible"), Some("false"));
        assert_eq!(
            (
                encode_layouts(&tree.layouts),
                tree.revision,
                tree.source_rows.clone(),
                tree.raw_sources.rows.clone()
            ),
            before
        );
    }
}

#[test]
fn invalid_patch_header_keeps_source_cache_and_original_error_order() {
    let mut world = World::new();
    let input = fixture("0 0 20 20");
    let e = install_authored(&mut world, &input);
    let tree = world.get::<Tree>(e).unwrap();
    let before = (
        tree.revision,
        encode_layouts(&tree.layouts),
        tree.source_rows.clone(),
        tree.raw_sources.rows.clone(),
        std::sync::Arc::clone(&tree.source_resources),
    );
    assert!(!before.3.is_empty());

    let child = &input["nodes"][1];
    for (packet, expected) in [
        (
            json!({"sourceRows":true,"nodes":[child,child],"remove":["bad"],"root":"bad"}),
            "Duplicate UI source row",
        ),
        (
            json!({"nodes":[{"id":2,"attrsPatch":[]}],"remove":["bad"],"root":"bad"}),
            "Invalid UI node identity",
        ),
        (
            json!({"nodes":[{"id":2,"attrsPatch":[]}],"remove":["bad"],"root":"bad","resources":{}}),
            "Invalid UI attribute patch",
        ),
        (
            json!({"nodes":[{"id":2,"attrsPatch":{"visible":"true"}}],"remove":[2,"bad"],"root":"1"}),
            "Invalid UI node identity",
        ),
    ] {
        assert_eq!(
            patch(&mut world, 1, &packet.to_string()).unwrap_err(),
            expected
        );
        let tree = world.get::<Tree>(e).unwrap();
        assert_eq!(tree.nodes[&2].a("visible"), Some("false"));
        assert_eq!(tree.revision, before.0);
        assert_eq!(encode_layouts(&tree.layouts), before.1);
        assert_eq!(tree.source_rows, before.2);
        assert_eq!(tree.raw_sources.rows, before.3);
        assert!(std::sync::Arc::ptr_eq(&tree.source_resources, &before.4));
    }
}

#[test]
fn explicit_resources_and_defaults_keep_patch_precedence() {
    let mut world = World::new();
    let mut input = fixture("0 0 20 20");
    input["defaults"]["taskbar"]["gap"] = json!(3);
    let e = install_authored(&mut world, &input);
    let packet =
        json!({"root":"1","resources":{},"defaults":{"taskbar":{"gap":9}},"remove":"ignored"});
    patch(&mut world, 1, &packet.to_string()).unwrap();
    assert_eq!(world.get::<Tree>(e).unwrap().defaults.taskbar.gap, 3.);
    let packet = json!({"defaults":{"taskbar":{"gap":9}}});
    patch(&mut world, 1, &packet.to_string()).unwrap();
    assert_eq!(world.get::<Tree>(e).unwrap().defaults.taskbar.gap, 9.);
}

#[test]
fn paint_and_full_patch_keep_their_validation_order() {
    let mut world = World::new();
    let input = fixture("0 0 20 20");
    let e = install(&mut world, &input);
    let original_revision = world.get::<Tree>(e).unwrap().revision;
    for (row, expected) in [
        (
            json!({"id":2,"attrsPatch":{"textColor":12},"metaPatch":[]}),
            "Invalid UI metadata patch",
        ),
        (
            json!({"id":2,"attrsPatch":{"visible":12},"metaPatch":[]}),
            "Invalid UI attribute value",
        ),
        (
            json!({"id":2,"kind":null,"children":"invalid","attrsPatch":[]}),
            "Invalid UI node type",
        ),
        (
            json!({"id":3,"kind":"Panel","meta":{},"attrsPatch":[]}),
            "Missing UI attributes",
        ),
    ] {
        let valid = json!({"id":1,"attrsPatch":{"color":"#ffffff"}});
        let packet = json!({"nodes":[valid,row]});
        assert_eq!(
            patch(&mut world, 1, &packet.to_string()).unwrap_err(),
            expected
        );
        let tree = world.get::<Tree>(e).unwrap();
        assert_eq!(tree.revision, original_revision);
        assert_eq!(tree.nodes[&1].a("color"), None);
        assert!(!tree.nodes.contains_key(&3));
    }
    let packet = json!({"nodes":[
        node(3,"Panel",json!([["windowRect","0 0 10 10"]]),json!([])),
        {"id":3,"attrsPatch":{"visible":"false"}},
        {"id":1,"children":[2,3]}
    ]});
    patch(&mut world, 1, &packet.to_string()).unwrap();
    let tree = world.get::<Tree>(e).unwrap();
    assert_eq!(tree.nodes[&3].a("visible"), Some("false"));
    assert_eq!(tree.nodes[&1].children, vec![2, 3]);
}

#[test]
fn decoded_metadata_preserves_error_order_rollback_and_explicit_clears() {
    let mut world = World::new();
    let mut input = fixture("0 0 20 20");
    input["nodes"][1]["meta"] = json!({"measuredSize":[7,null],"custom":-0.0});
    let entity = install(&mut world, &input);
    let before = world.get::<Tree>(entity).unwrap().revision;
    let mut row = json!({
        "id":2,
        "attrsPatch":{"nativeTextTabEdges":"0 1 2 3"},
        "metaPatch":{"measuredSize":[-1,null],"iconDefinition":1,"tabDefinition":{},"custom":0.0}
    });
    let packet = |row: &Value| json!({"nodes":[row]}).to_string();
    for (expected, correction) in [
        ("Invalid UI measured size", ["metaPatch", "measuredSize"]),
        (
            "Text tab edges require a TextButton",
            ["attrsPatch", "nativeTextTabEdges"],
        ),
        (
            "Invalid UI animation definition",
            ["metaPatch", "iconDefinition"],
        ),
        (
            "Missing UI tab animation phase",
            ["metaPatch", "tabDefinition"],
        ),
    ] {
        assert_eq!(patch(&mut world, 1, &packet(&row)).unwrap_err(), expected);
        let tree = world.get::<Tree>(entity).unwrap();
        assert_eq!(tree.revision, before);
        let node = &tree.nodes[&2];
        assert_eq!(node.presentation.measured_size, Some([Some(7.), None]));
        assert_eq!(node.metadata.as_ref().unwrap()["custom"].get(), "-0.0");
        row[correction[0]][correction[1]] = Value::Null;
    }
    patch(&mut world, 1, &packet(&row)).unwrap();
    let tree = world.get::<Tree>(entity).unwrap();
    let node = &tree.nodes[&2];
    assert_eq!(node.presentation.measured_size, None);
    assert_eq!(node.metadata.as_ref().unwrap()["custom"].get(), "0.0");
    assert!(node.animation_inputs.icon.is_none());

    let edited = node
        .patch(&json!({"id":2,"metaPatch":{
            "choiceBinding":{},
            "slotBinding":{"widget":4,"session":1},
            "hudBinding":{"session":2}
        }}))
        .unwrap();
    assert!(edited.choice_binding.as_ref().unwrap().is_err());
    assert_eq!(edited.slot_binding.as_ref().unwrap().owner, Ok((4, 1)));
    assert_eq!(edited.hud_binding.as_ref().unwrap().session, Ok(2));
    let retained = edited
        .patch(&json!({"id":2,"metaPatch":{"extension":true}}))
        .unwrap();
    assert!(retained.choice_binding.is_some());
    assert!(retained.slot_binding.is_some());
    assert!(retained.hud_binding.is_some());
    let cleared = retained
        .patch(&json!({"id":2,"metaPatch":{
            "choiceBinding":null,"slotBinding":null,"hudBinding":null
        }}))
        .unwrap();
    assert!(cleared.choice_binding.is_none());
    assert!(cleared.slot_binding.is_none());
    assert!(cleared.hud_binding.is_none());
}

#[test]
fn sparse_retained_metadata_matches_full_node_replacement() {
    let frame = json!({"texture":"frame","left":{"width":2},"right":{"width":3}});
    let mut metadata = json!({
        "frame":frame,"frames":[null,frame],"backing":frame,"leg":frame,"captionBg":frame,
        "comboFrames":[frame],"images":{"marker":"texture"},"imageSizes":{"marker":[3,4]},
        "character":{"cellSize":[4,8]},"graduation":{"size":[16,20]},
        "digitRoll":[{"previous":0,"current":1,"offset":-0.0}],
        "iconSize":[7,8],"adaptBoard":true,"viewportBackdrop":true,"paintNode":true,
        "button":true,"choice":true,"action":true,"owner":true,"scrollOwner":15,
        "hoverStateSource":17,"constraint":{"position":{"x":-0.0,"y":1}},
        "intrinsicChildren":[4,2],"hit":7,"image":[10,15],"buttonImageSize":[11,13]
    });
    let Value::Object(more) = json!({
        "positionedBitmap":{"x":2,"y":3,"unit":4,"baseline":5},
        "flow":{"axis":"vertical","origin":"firstChild","packing":"spread","gap":-0.0,"children":[4]},
        "coordinate":{"width":3,"height":4,"anchor":"right-bottom"},"horizontal":2,"scroll":3,
        "scrollFrames":{"previous":frame,"next":frame},
        "displayText":"display","layoutText":"layout","translatedText":"translated",
        "fontName":"default","font":{"height":12,"advances":{"A":7}},
        "widthFont":{"height":13,"advances":{"A":11}},
        "stateFonts":[null,{"name":"active","metrics":{"height":4}}],
        "iconMotion":{"x":2,"y":3,"scaleX":4,"scaleY":5},
        "iconState":12345678901234567890u64,"tab":{"x":7,"y":8,"scale":9},
        "extension":[-0.0,true]
    }) else {
        unreachable!("metadata fixture");
    };
    metadata.as_object_mut().unwrap().extend(more);
    let base = json!({"id":1,"kind":"Panel","attrs":[],"children":[],"meta":metadata});
    let original = Node::parse(&base).unwrap();
    for key in base["meta"].as_object().unwrap().keys() {
        for replacement in [
            Value::Null,
            json!(false),
            json!("2.5"),
            json!([-0.0, 9]),
            json!({}),
        ] {
            let mut full = base.clone();
            full["meta"][key] = replacement.clone();
            let expected = Node::parse(&full).unwrap();
            let mut delta = json!({"id":1,"metaPatch":{}});
            delta["metaPatch"][key] = replacement;
            let actual = original.patch(&delta).unwrap();
            assert_eq!(format!("{actual:?}"), format!("{expected:?}"), "{key}");
        }
    }
}

#[test]
fn motion_keeps_translation_fast_path_shape_and_clear() {
    let mut world = World::new();
    let mut input = fixture("10 20 110 120");
    input["nodes"][1]["attrs"][0][1] = json!("true");
    input["nodes"][1]["meta"]["motion"] = json!({"offset":[0,0],"clip":true});
    let e = install(&mut world, &input);
    let header = PatchHeader::from_wire(&json!({}));
    let mut row = json!({"id":2,"metaPatch":{"motion":{"offset":[0,5],"clip":true}}});
    let edit = super::node::NodeEdit::from_wire(row.clone());
    let tree = world.get::<Tree>(e).unwrap();
    assert!(motion_offsets(tree, &header, Some(&[edit])).is_some());
    row["extension"] = Value::Null;
    let edit = super::node::NodeEdit::from_wire(row.clone());
    assert!(motion_offsets(tree, &header, Some(&[edit])).is_none());
    patch(&mut world, 1, &json!({"nodes":[row]}).to_string()).unwrap();
    let tree = world.get::<Tree>(e).unwrap();
    assert_eq!(tree.nodes[&2].motion.as_ref().unwrap().offset, [0., 5.]);

    let clear = json!({"id":2,"metaPatch":{"motion":null}});
    let edit = super::node::NodeEdit::from_wire(clear.clone());
    assert!(motion_offsets(tree, &header, Some(&[edit])).is_none());
    patch(&mut world, 1, &json!({"nodes":[clear]}).to_string()).unwrap();
    assert!(world.get::<Tree>(e).unwrap().nodes[&2].motion.is_none());
}

#[test]
fn compiled_panel_curve_patches_keep_canonical_source_and_atomic_failure() {
    let mut world = World::new();
    let key = |tick, scale| {
        json!({"name":"Phase","attributes":[{"name":"tick","value":tick},
            {"name":"scale","value":scale}],"children":[]})
    };
    let pack = |last_tick| {
        json!({"name":"ButtonAni","children":[{"name":"Normal","children":[{
            "name":"ScaleTon","children":[key("0","-0 0 0"),key(last_tick,"1 0 2")]
        }]}]})
    };
    let mut panel = json!({"id":2,"kind":"TonPanel","attrs":[["windowRect","0 0 20 20"],
        ["panelAnimPack","scale"]],"children":[],"meta":{
        "sourceBindings":true,"panelAnimation":pack("100"),"choice":false,"slotBinding":null,
        "imageAliases":{},"controlOwner":false,"action":false,"pageActions":false
    }});
    let root = node(
        1,
        "Panel",
        json!([["windowRect", "0 0 800 600"]]),
        json!([2]),
    );
    let input = json!({"root":1,"nodes":[root,panel]});
    let e = install_authored(&mut world, &input);
    let state = |world: &World| {
        let tree = world.get::<Tree>(e).unwrap();
        let sample = tree.nodes[&2]
            .animation_inputs
            .panel
            .as_ref()
            .map(|phase| phase.sample(50.).unwrap());
        (
            tree.revision,
            sample,
            tree.source_rows[&2].meta.get("panelPhase").cloned(),
        )
    };
    let canonical = |pack| SourceField::read(&crate::tree_animation::panel_phase(&pack).unwrap());
    let (_, sample, field) = state(&world);
    assert_eq!(sample, Some([0.5, 1.]));
    assert_eq!(field, Some(canonical(pack("100"))));

    panel["meta"]["panelAnimation"] = pack("200");
    let packet = |row: &Value| json!({"sourceRows":true,"nodes":[row]});
    patch(&mut world, 1, &packet(&panel).to_string()).unwrap();
    let committed = state(&world);
    assert_eq!(committed.1, Some([0.25, 0.5]));
    assert_eq!(committed.2, Some(canonical(pack("200"))));

    panel["meta"]["panelAnimation"] = pack("0");
    assert_eq!(
        patch(&mut world, 1, &packet(&panel).to_string()).unwrap_err(),
        "Invalid UI panel scale animation",
    );
    assert_eq!(state(&world), committed);

    panel["meta"]["panelAnimation"] = Value::Null;
    panel["meta"]["panelPhase"] = crate::tree_animation::panel_phase(&pack("50")).unwrap();
    patch(&mut world, 1, &packet(&panel).to_string()).unwrap();
    assert_eq!(state(&world).1, Some([1., 2.]));
    panel["meta"].as_object_mut().unwrap().remove("panelPhase");
    patch(&mut world, 1, &packet(&panel).to_string()).unwrap();
    let (_, sample, field) = state(&world);
    assert_eq!((sample, field), (None, None));
}

#[test]
fn compiled_widget_layouts_keep_texture_fields_and_uv_defaults() {
    let mut world = World::new();
    let meta = |image| {
        json!({"sourceBindings":true,"layoutImage":image,"choice":false,
        "slotBinding":null,"imageAliases":{},"controlOwner":false,"action":false,"pageActions":false})
    };
    let mut digits = json!({"id":2,"kind":"TonCharPanel","children":[],
        "attrs":[["windowRect","0 0 40 20"],["fontSize","4 5"],["fontPos","-0 2"],
            ["fontStr","K1"],["allowVertical","true"],["centerAlign","true"]],
        "meta":meta(json!(["80.5",null]))});
    let gauge = json!({"id":3,"kind":"Graduation","children":[],
        "attrs":[["windowRect","0 0 40 20"],["uvRect","0 1 2 0"],["axis","-0 3"]],
        "meta":meta(json!([0,0]))});
    let root = node(
        1,
        "Panel",
        json!([["windowRect", "0 0 800 600"]]),
        json!([2, 3]),
    );
    let input = json!({"root":1,"nodes":[root,digits,gauge]});
    let e = install_authored(&mut world, &input);
    let tree = world.get::<Tree>(e).unwrap();
    let character = &tree.nodes[&2].presentation.character;
    assert_eq!(character.glyphs, vec![u32::from('K'), u32::from('1')]);
    assert_eq!(character.glyph_x.to_bits(), (-0.0_f64).to_bits());
    assert_eq!((character.glyph_width, character.row_width), (4., 80.5));
    let legacy_character = json!({"left":0,"top":0,"right":40,"fontWidth":4,"fontHeight":5,
        "fontX":-0.0,"fontY":2,"fontCharacters":"K1","spaceOffset":0,"centerAlign":true,
        "rightAlign":false,"rowWidth":80.5,"textureWidth":"80.5","textureHeight":null});
    assert_eq!(
        tree.source_rows[&2].meta["character"],
        SourceField::read(&legacy_character)
    );

    let graduation = &tree.nodes[&3].presentation.graduation;
    assert_eq!(graduation.uv, [0.; 4]);
    assert_eq!(graduation.axis_x.to_bits(), (-0.0_f64).to_bits());
    let legacy_gauge = json!({"width":40,"height":20,"axisX":-0.0,"axisY":3,
        "minDegree":0,"maxDegree":1,"minValue":0,"maxValue":1,
        "uv":{"left":null,"top":null,"right":null,"bottom":null}});
    assert_eq!(
        tree.source_rows[&3].meta["graduation"],
        SourceField::read(&legacy_gauge)
    );

    let packet = |digits: &Value| json!({"sourceRows":true,"nodes":[digits]});
    let before = tree.revision;
    digits["attrs"][3][1] = json!("");
    assert_eq!(
        patch(&mut world, 1, &packet(&digits).to_string()).unwrap_err(),
        "Missing UI fontStr"
    );
    let tree = world.get::<Tree>(e).unwrap();
    assert_eq!(tree.revision, before);
    assert_eq!(
        tree.source_rows[&2].meta["character"],
        SourceField::read(&legacy_character)
    );

    digits["meta"]["layoutImage"] = Value::Null;
    patch(&mut world, 1, &packet(&digits).to_string()).unwrap();
    let tree = world.get::<Tree>(e).unwrap();
    assert!(tree.nodes[&2].presentation.character.glyphs.is_empty());
    assert_eq!(
        tree.source_rows[&2].meta["character"],
        SourceField::read(&Value::Null)
    );
}

#[test]
fn compiled_widget_flags_keep_hit_mask_and_adaptation() {
    let mut world = World::new();
    let mut row = node(1, "Panel", json!([["windowRect", "0 0 40 20"]]), json!([]));
    row["meta"] = json!({"sourceBindings":true,"choice":false,"slotBinding":null,
        "imageAliases":{},"controlOwner":false,"action":true,"pageActions":true,
        "adaptBoard":true,"button":true,"hit":15});
    let e = install_authored(&mut world, &json!({"root":1,"nodes":[row]}));
    let state = |world: &World| {
        let tree = world.get::<Tree>(e).unwrap();
        let p = &tree.nodes[&1].presentation;
        assert_eq!(
            tree.source_rows[&1].meta["adaptBoard"],
            SourceField::read(&json!(p.adapt_board))
        );
        assert_eq!(
            tree.source_rows[&1].meta["button"],
            SourceField::read(&json!(p.button))
        );
        assert_eq!(
            tree.source_rows[&1].meta["hit"],
            SourceField::read(&json!(p.hit_mask))
        );
        (p.adapt_board, p.button, p.hit_mask)
    };
    assert_eq!(state(&world), (true, false, 2));

    row["kind"] = json!("ImageBoardButton");
    row["attrs"]
        .as_array_mut()
        .unwrap()
        .push(json!(["adaptWindowSize", "false"]));
    let packet = |row: &Value| json!({"sourceRows":true,"nodes":[row]});
    patch(&mut world, 1, &packet(&row).to_string()).unwrap();
    assert_eq!(state(&world), (false, true, 3));

    row["attrs"]
        .as_array_mut()
        .unwrap()
        .push(json!(["enable", "false"]));
    patch(&mut world, 1, &packet(&row).to_string()).unwrap();
    assert_eq!(state(&world), (false, true, 2));
}

#[test]
fn graduation_uv_recompiles_the_metadata_read_by_paint() {
    let mut world = World::new();
    let mut hand = node(
        1,
        "Graduation",
        json!([
            ["frame", "none"],
            ["windowRect", "0 0 8 8"],
            ["texture", "needle"],
            ["uvRect", "0 0 8 8"],
            ["defaultVal", "0"]
        ]),
        json!([]),
    );
    hand["meta"] = json!({"sourceBindings":true,"choice":false,"slotBinding":null,
        "imageAliases":{},"controlOwner":false,"action":false,"pageActions":false});
    let input = json!({"root":1,"nodes":[hand.clone()],"defaults":{"resources":{
        "assets":{"needle":{"id":"needle","width":8,"height":8}},"fonts":{},"frames":{}
    }}});
    let e = install_authored(&mut world, &input);
    hand["attrs"][3][1] = json!("2 0 6 8");
    let packet = json!({"root":1,"sourceRows":true,"nodes":[hand]});
    try_patch_with_fields(&mut world, 1, &packet.to_string(), &[], &[]).unwrap();
    let tree = world.get::<Tree>(e).unwrap();
    assert_eq!(
        tree.nodes[&1].presentation.graduation.uv,
        [0.25, 0., 0.75, 1.]
    );
}

#[test]
fn mixed_field_and_source_failure_keeps_the_entire_packet_retryable() {
    let mut world = World::new();
    let mut input = fixture("bad rectangle");
    input["nodes"][0]["attrs"]
        .as_array_mut()
        .unwrap()
        .push(json!(["textColor", "black"]));
    let e = install(&mut world, &input);
    let mut child = input["nodes"][1].clone();
    child["attrs"][0][1] = json!("true");
    let mut packet = json!({"root":1,"sourceRows":true,"nodes":[child]});
    let fields = [0, 1, 5, 0, 3];
    let units = [114, 101, 100];
    assert!(try_patch_with_fields(&mut world, 1, &packet.to_string(), &fields, &units).is_err());
    let tree = world.get::<Tree>(e).unwrap();
    assert_eq!(tree.nodes[&1].a("textColor"), Some("black"));
    assert_eq!(tree.source_rows[&1].attrs[1][1], "black");
    assert_eq!(tree.nodes[&2].a("visible"), Some("false"));
    packet["nodes"][0]["attrs"][1][1] = json!("10 20 110 120");
    try_patch_with_fields(&mut world, 1, &packet.to_string(), &fields, &units).unwrap();
    let tree = world.get::<Tree>(e).unwrap();
    assert_eq!(tree.nodes[&1].a("textColor"), Some("red"));
    assert_eq!(tree.source_rows[&1].attrs[1][1], "red");
    assert_eq!(tree.nodes[&2].a("visible"), Some("true"));
}

#[test]
fn typed_text_then_complete_source_revert_matches_a_fresh_tree() {
    let mut world = World::new();
    let mut label = node(1, "Label", json!([["text", "old"]]), json!([]));
    label["meta"] = json!({"layoutText":"old","translatedText":"old","displayText":"old"});
    let input = json!({"root":1,"nodes":[label.clone()]});
    let e = install(&mut world, &input);
    let typed = json!({"root":1,"sourceRows":true,"nodes":[]});
    try_patch_with_fields(
        &mut world,
        1,
        &typed.to_string(),
        &[0, 1, 1, 0, 3],
        &[110, 101, 119],
    )
    .unwrap();
    let cold = json!({"root":1,"sourceRows":true,"nodes":[label]});
    try_patch_with_fields(&mut world, 1, &cold.to_string(), &[], &[]).unwrap();
    let tree = world.get::<Tree>(e).unwrap();
    assert_eq!(tree.nodes[&1].a("text"), Some("old"));
    let content = &tree.nodes[&1].presentation.text;
    assert_eq!(
        [
            content.layout.as_str(),
            content.translated.as_str(),
            content.display.as_str()
        ],
        ["old"; 3]
    );
    for key in ["layoutText", "translatedText", "displayText"] {
        assert_eq!(
            tree.source_rows[&1].meta[key],
            SourceField::read(&json!("old")),
            "{key} must follow the source revert"
        );
    }
}

#[test]
fn typed_text_refreshes_new_glyph_metrics_using_the_source_compiler() {
    let mut world = World::new();
    let mut header = 0u16.to_le_bytes().to_vec();
    for value in [12u32, 7, 1, 0] {
        header.extend(value.to_le_bytes());
    }
    let registered =
        crate::compute::bytes(&mut world, 0, 0, &[header.len() as f64], &header).unwrap();
    let font = u32::from_le_bytes(registered[..4].try_into().unwrap());
    let mut label = node(
        1,
        "Label",
        json!([["frame", "none"], ["text", "A"]]),
        json!([]),
    );
    label["meta"] = json!({"sourceBindings":true,"choice":false,"slotBinding":null,"imageAliases":{},
        "controlOwner":false,"action":false,"pageActions":false,
        "layoutText":"A","translatedText":"A","displayText":"A"});
    let input = json!({"root":1,"nodes":[label],"defaults":{"resources":{"fonts":{"default":{"id":font}},"assets":{},"frames":{}}}});
    let e = install_authored(&mut world, &input);
    let packet = json!({"root":1,"sourceRows":true,"nodes":[]});
    try_patch_with_fields(&mut world, 1, &packet.to_string(), &[0, 1, 1, 0, 1], &[66]).unwrap();
    let tree = world.get::<Tree>(e).unwrap();
    assert_eq!(tree.nodes[&1].measure("B"), 7.);
    let expected_font = crate::compute::font_metadata(&world, font, "BBB…").unwrap();
    assert_eq!(
        tree.source_rows[&1].meta["font"],
        SourceField::read(&expected_font)
    );
}

#[test]
fn repeated_authored_row_rechecks_mutable_face_advances() {
    let mut world = World::new();
    let face = crate::compute::command(&mut world, 36, &[12., 0.]).unwrap()[0] as u32;
    let glyph = |world: &mut World, letter: char, advance: f64| {
        crate::compute::bytes(
            world,
            3,
            face,
            &[
                f64::from(u32::from(letter)),
                advance,
                0.,
                0.,
                1.,
                1.,
                0.,
                0.,
                0.,
            ],
            &[255],
        )
        .unwrap();
    };
    glyph(&mut world, 'A', 7.);
    glyph(&mut world, '…', 4.);

    let mut label = node(
        1,
        "Label",
        json!([["frame", "none"], ["windowRect", "0 0 100 20"]]),
        json!([]),
    );
    label["meta"] = json!({"sourceBindings":true,"choice":false,"slotBinding":null,
        "imageAliases":{},"controlOwner":false,"action":false,"pageActions":false,
        "layoutText":"A","translatedText":"A","displayText":"A"});
    let input = json!({"root":1,"nodes":[label],"defaults":{"resources":{
        "fonts":{"default":{"id":face}},"assets":{},"frames":{}}}});
    let entity = install_authored(&mut world, &input);
    let tree = world.get::<Tree>(entity).unwrap();
    assert_eq!(tree.nodes[&1].measure("A"), 7.);
    assert!(!tree.raw_sources.rows.contains_key(&1));

    glyph(&mut world, 'A', 13.);
    let packet = json!({"sourceRows":true,"nodes":[label]});
    patch(&mut world, 1, &packet.to_string()).unwrap();
    let tree = world.get::<Tree>(entity).unwrap();
    assert_eq!(tree.nodes[&1].measure("A"), 13.);
    assert!(!tree.raw_sources.rows.contains_key(&1));
}

#[test]
fn compiled_fonts_keep_layout_width_state_metrics_and_failed_patch_rollback() {
    let mut world = World::new();
    let register = |world: &mut World, height, width| {
        let mut header = 0u16.to_le_bytes().to_vec();
        for value in [height, width, 1u32, 0] {
            header.extend(value.to_le_bytes());
        }
        let registered =
            crate::compute::bytes(world, 0, 0, &[header.len() as f64], &header).unwrap();
        u32::from_le_bytes(registered[..4].try_into().unwrap())
    };
    let normal = register(&mut world, 12, 7);
    let width = register(&mut world, 13, 11);
    let over = register(&mut world, 14, 15);
    let mut button = json!({"id":1,"kind":"TextButton","children":[],"dialect":{"themedTextButton":true},
        "attrs":[["frame","none"],["windowRect","0 0 40 30"],["text","A"],["nativeTextWidthRender","width"],
            ["overTextRender","over"]],
        "meta":{"sourceBindings":true,"choice":false,"slotBinding":null,"imageAliases":{},
            "controlOwner":false,"action":false,"pageActions":false,
            "layoutText":"A","translatedText":"A","displayText":"A"}});
    let input = json!({"root":1,"nodes":[button],"defaults":{"resources":{"fonts":{
        "default":{"id":normal},"width":{"id":width},"over":{"id":over}
    }}}});
    let e = install_authored(&mut world, &input);
    let tree = world.get::<Tree>(e).unwrap();
    let main = &tree.nodes[&1];
    assert_eq!(
        (
            main.measure("A"),
            main.height(),
            main.presentation.text.auto_width()
        ),
        (7., 12., 11.)
    );
    let over_state = main.for_text_state(1).unwrap();
    assert_eq!((over_state.measure("A"), over_state.height()), (15., 14.));
    let expected = crate::compute::font_metadata(&world, over, "AAA…").unwrap();
    assert_eq!(
        tree.source_rows[&1].meta["stateFonts"],
        SourceField::read(&json!([null,{"name":"over","metrics":expected},null,null])),
    );
    let before = tree.source_rows[&1].meta.clone();
    button["attrs"][4][1] = json!("missing");
    let packet = |button: &Value| json!({"sourceRows":true,"nodes":[button]});
    assert_eq!(
        patch(&mut world, 1, &packet(&button).to_string()).unwrap_err(),
        "Missing UI button font missing",
    );
    let tree = world.get::<Tree>(e).unwrap();
    assert_eq!(tree.source_rows[&1].meta, before);
    assert_eq!(tree.nodes[&1].for_text_state(1).unwrap().measure("A"), 15.);

    button["attrs"][4][1] = json!("default");
    patch(&mut world, 1, &packet(&button).to_string()).unwrap();
    let tree = world.get::<Tree>(e).unwrap();
    assert!(tree.nodes[&1].for_text_state(1).is_none());
    assert_eq!(tree.nodes[&1].presentation.text.auto_width(), 11.);
}

#[test]
fn typed_text_uses_the_latest_authored_font_when_no_face_is_registered() {
    let mut world = World::new();
    let mut label = node(1, "Label", json!([["text", "A"]]), json!([]));
    label["meta"] = json!({
        "layoutText":"A", "translatedText":"A", "displayText":"A",
        "font":{"height":9,"advances":{"A":3,"B":5}},
        "widthFont":{"height":9,"advances":{"A":7,"B":10}},
    });
    let e = install(&mut world, &json!({"root":1,"nodes":[label]}));
    let compiled = json!({"nodes":[{"id":1,"metaPatch":{
        "font":{"height":12,"advances":{"B":6}},
        "widthFont":{"height":12,"advances":{"B":11}},
    }}]});
    try_patch_with_fields(&mut world, 1, &compiled.to_string(), &[], &[]).unwrap();

    let packet = json!({"root":1,"sourceRows":true,"nodes":[]});
    try_patch_with_fields(&mut world, 1, &packet.to_string(), &[0, 1, 1, 0, 1], &[66]).unwrap();
    let tree = world.get::<Tree>(e).unwrap();
    assert_eq!(tree.nodes[&1].measure("B"), 6.);
    assert_eq!(tree.nodes[&1].presentation.text.auto_width(), 11.);
    assert_eq!(
        tree.source_rows[&1].meta["font"],
        SourceField::read(&compiled["nodes"][0]["metaPatch"]["font"])
    );
}

#[test]
fn failed_text_dependency_packet_keeps_metadata_for_an_atomic_retry() {
    let mut world = World::new();
    let mut input = fixture("bad rectangle");
    input["nodes"][0]["attrs"]
        .as_array_mut()
        .unwrap()
        .push(json!(["text", "old"]));
    input["nodes"][0]["meta"] =
        json!({"layoutText":"old","translatedText":"old","displayText":"old"});
    let e = install(&mut world, &input);
    let mut child = input["nodes"][1].clone();
    child["attrs"][0][1] = json!("true");
    let mut packet = json!({"root":1,"sourceRows":true,"nodes":[child]});
    let fields = [0, 1, 1, 0, 3];
    let units = [110, 101, 119];
    assert!(try_patch_with_fields(&mut world, 1, &packet.to_string(), &fields, &units).is_err());
    let tree = world.get::<Tree>(e).unwrap();
    assert_source(tree, 1, &input["nodes"][0]);
    assert_eq!(tree.nodes[&1].presentation.text.display, "old");
    packet["nodes"][0]["attrs"][1][1] = json!("10 20 110 120");
    try_patch_with_fields(&mut world, 1, &packet.to_string(), &fields, &units).unwrap();
    let tree = world.get::<Tree>(e).unwrap();
    let content = &tree.nodes[&1].presentation.text;
    assert_eq!(
        [
            content.layout.as_str(),
            content.translated.as_str(),
            content.display.as_str()
        ],
        ["new"; 3]
    );
    for key in ["layoutText", "translatedText", "displayText"] {
        assert_eq!(
            tree.source_rows[&1].meta[key],
            SourceField::read(&json!("new"))
        );
    }
}

#[test]
fn complete_source_metadata_removal_matches_fresh_layout_and_missing_keys() {
    let mut world = World::new();
    let mut panel = node(
        1,
        "Panel",
        json!([["windowRect", "0 0 100 100"]]),
        json!([]),
    );
    panel["meta"] = json!({"constraint":{"position":{"x":50,"y":60}},"hit":1,"optional":null});
    let input = json!({"root":1,"nodes":[panel.clone()]});
    let e = install(&mut world, &input);
    panel["meta"] = json!({"optional":null});
    let packet = json!({"root":1,"sourceRows":true,"nodes":[panel.clone()]});
    try_patch_with_fields(&mut world, 1, &packet.to_string(), &[], &[]).unwrap();
    let tree = world.get::<Tree>(e).unwrap();
    let mut expected = Tree::read(&json!({"root":1,"nodes":[panel]})).unwrap();
    expected.relayout().unwrap();
    assert_eq!(
        encode_layouts(&tree.layouts),
        encode_layouts(&expected.layouts)
    );
    assert!(tree.nodes[&1].presentation.constraints.position.is_none());
    assert_eq!(tree.nodes[&1].presentation.hit_mask, 0);
    assert_eq!(
        tree.nodes[&1]
            .metadata
            .as_ref()
            .unwrap()
            .get("optional")
            .map(|value| value.get()),
        Some("null")
    );
}

#[test]
fn removed_node_can_rejoin_with_new_bindings_without_reusing_cached_state() {
    let mut world = World::new();
    let input = fixture("10 20 110 120");
    let e = install(&mut world, &input);
    let mut root = input["nodes"][0].clone();
    root["children"] = json!([]);
    let remove = json!({"root":1,"sourceRows":true,"nodes":[root.clone()],"remove":[2]});
    try_patch_with_fields(&mut world, 1, &remove.to_string(), &[], &[]).unwrap();
    let tree = world.get::<Tree>(e).unwrap();
    assert!(!tree.nodes.contains_key(&2));
    assert!(!tree.source_rows.contains_key(&2));
    assert!(!tree.raw_sources.rows.contains_key(&2));
    root["children"] = json!([2]);
    let child = node(
        2,
        "Label",
        json!([["windowRect", "30 40 130 140"], ["text", "new"]]),
        json!([]),
    );
    let rejoin = json!({"root":1,"sourceRows":true,"nodes":[root,child]});
    try_patch_with_fields(&mut world, 1, &rejoin.to_string(), &[], &[]).unwrap();
    let tree = world.get::<Tree>(e).unwrap();
    assert_eq!(tree.nodes[&2].kind, "Label");
    assert_eq!(tree.nodes[&2].a("text"), Some("new"));
    assert_eq!(tree.source_rows[&2].kind, "Label");
}

#[test]
fn metadata_shape_replacement_remains_atomic_when_new_layout_is_invalid() {
    let mut world = World::new();
    let mut panel = node(
        1,
        "Panel",
        json!([["windowRect", "0 0 100 100"]]),
        json!([]),
    );
    panel["meta"] = json!({"constraint":{"position":{"x":50,"y":60}},"hit":1});
    let input = json!({"root":1,"nodes":[panel.clone()]});
    let e = install(&mut world, &input);
    let before = encode_layouts(&world.get::<Tree>(e).unwrap().layouts);
    panel["meta"] = json!({});
    panel["attrs"][0][1] = json!("invalid rectangle");
    let mut packet = json!({"root":1,"sourceRows":true,"nodes":[panel]});
    assert!(try_patch_with_fields(&mut world, 1, &packet.to_string(), &[], &[]).is_err());
    let tree = world.get::<Tree>(e).unwrap();
    assert_eq!(encode_layouts(&tree.layouts), before);
    assert_eq!(
        tree.nodes[&1].presentation.constraints.position,
        Some([50., 60.])
    );
    assert_eq!(tree.nodes[&1].presentation.hit_mask, 1);
    assert_source(tree, 1, &input["nodes"][0]);
    packet["nodes"][0]["attrs"][0][1] = json!("0 0 100 100");
    try_patch_with_fields(&mut world, 1, &packet.to_string(), &[], &[]).unwrap();
    assert_eq!(
        world.get::<Tree>(e).unwrap().nodes[&1]
            .presentation
            .hit_mask,
        0
    );
}

#[test]
fn typed_presentation_changes_follow_the_accepted_metadata_shape() {
    let mut world = World::new();
    let mut input = fixture("10 20 110 120");
    input["nodes"][1]["meta"] = json!({
        "images":{"badge":"first"},"imageSizes":{"badge":["-0",18]},
        "iconSize":[12,9],"button":true,"hoverStateSource":1
    });
    let entity = install(&mut world, &input);
    let tree = world.get::<Tree>(entity).unwrap();
    let presentation = &tree.nodes[&2].presentation;
    assert!(presentation.button);
    assert_eq!(presentation.image("badge"), Some("first"));
    assert_eq!(
        presentation.image_size("badge")[0].to_bits(),
        (-0.0f64).to_bits()
    );
    assert_eq!(presentation.icon_size, Some([12., 9.]));

    let mut row = input["nodes"][1].clone();
    row["meta"]["images"]["badge"] = json!("second");
    row["meta"]["iconSize"] = Value::Null;
    row["meta"]["hoverStateSource"] = json!("2");
    let packet = json!({"nodes":[row],"sourceRows":true});
    try_patch_with_fields(&mut world, 1, &packet.to_string(), &[], &[]).unwrap();
    let tree = world.get::<Tree>(entity).unwrap();
    let presentation = &tree.nodes[&2].presentation;
    assert_eq!(presentation.image("badge"), Some("second"));
    assert_eq!(presentation.icon_size, None);
    assert_eq!(presentation.hover_state_source, 2);
    assert_source(tree, 2, &packet["nodes"][0]);

    let mut replacement = packet;
    replacement["nodes"][0]["meta"] = json!({});
    try_patch_with_fields(&mut world, 1, &replacement.to_string(), &[], &[]).unwrap();
    let tree = world.get::<Tree>(entity).unwrap();
    let presentation = &tree.nodes[&2].presentation;
    assert!(!presentation.button);
    assert_eq!(presentation.image("badge"), None);
    assert_eq!(presentation.hover_state_source, 0);
    assert_source(tree, 2, &replacement["nodes"][0]);
}

#[test]
fn hud_digit_and_gauge_visibility_match_full_layout_without_replacing_ancestors() {
    let mut input = json!({"root":1,"nodes":[
        node(1,"Panel",json!([["windowRect","0 0 100 100"],["visible","true"]]),json!([2,3])),
        node(2,"CharPanel",json!([["hudSourceTemplate","test"],["windowRect","0 0 20 20"]]),json!([])),
        node(3,"Panel",json!([["hudSourceTemplate","test"],["windowRect","0 0 40 10"],["visible","false"]]),json!([]))
    ]});
    input["nodes"][0]["meta"]["hit"] = json!(1);
    for parent_hidden in [false, true] {
        input["nodes"][0]["attrs"][1] = json!(["visible", (!parent_hidden).to_string()]);
        let mut fast = World::new();
        let mut full = World::new();
        let e = install(&mut fast, &input);
        install(&mut full, &input);
        let parent = fast.get::<Tree>(e).unwrap().nodes[&1].kind.as_ptr();
        for show in [false, true, false] {
            let mut update = json!({"nodes":[
                {"id":2,"attrsPatch":{"visible":show.to_string(),"text":"42"}},
                {"id":3,"attrsPatch":{"visible":(!show).to_string(),"hudFillX":"0.5"}}
            ]});
            let revision = patch(&mut fast, 1, &update.to_string()).unwrap();
            update["defaults"] = json!({});
            assert_eq!(patch(&mut full, 1, &update.to_string()).unwrap(), revision);
            assert_eq!(geometry(&fast, 1).unwrap(), geometry(&full, 1).unwrap());
            assert_eq!(hit(&fast, 1, 5., 5., 1).unwrap(), u32::from(!parent_hidden));
            let tree = fast.get::<Tree>(e).unwrap();
            assert_eq!(tree.nodes[&1].kind.as_ptr(), parent);
            assert_eq!(tree.nodes[&2].hidden(), !show);
            assert_eq!(tree.nodes[&3].hidden(), show);
            assert_eq!(tree.layouts.len(), if parent_hidden { 0 } else { 2 });
            assert!(tree.paint_dirty);
        }
    }
}

#[test]
fn hud_visibility_rolls_back_all_staged_rows_on_layout_failure() {
    let mut input = fixture("bad rectangle");
    input["nodes"][1]["attrs"]
        .as_array_mut()
        .unwrap()
        .push(json!(["hudSlotIcon", "true"]));
    let mut world = World::new();
    let e = install(&mut world, &input);
    let before = geometry(&world, 1).unwrap();
    let revision = world.get::<Tree>(e).unwrap().revision;
    let packet = json!({"nodes":[
        {"id":1,"attrsPatch":{"hudOpacity":"0.5"}},
        {"id":2,"attrsPatch":{"visible":"true"}}
    ]});
    assert!(patch(&mut world, 1, &packet.to_string()).is_err());
    let tree = world.get::<Tree>(e).unwrap();
    assert_eq!(tree.revision, revision);
    assert_eq!(tree.nodes[&1].a("hudOpacity"), None);
    assert!(tree.nodes[&2].hidden());
    assert_eq!(geometry(&world, 1).unwrap(), before);
}

#[test]
fn hud_visibility_keeps_fades_hit_targets_and_containers_on_full_path() {
    for case in ["fade", "hit", "container", "motion", "ordinary"] {
        let mut input = fixture("0 0 30 30");
        if case != "ordinary" {
            input["nodes"][1]["attrs"]
                .as_array_mut()
                .unwrap()
                .push(json!(["hudSourceTemplate", "test"]));
        }
        match case {
            "fade" => input["nodes"][1]["attrs"]
                .as_array_mut()
                .unwrap()
                .push(json!(["useAlphaFade", "true"])),
            "hit" => input["nodes"][1]["meta"]["hit"] = json!(1),
            "motion" => input["nodes"][1]["meta"]["motion"] = json!({"offset":[0,0],"clip":true}),
            "container" => {
                input["nodes"][1]["children"] = json!([3]);
                input["nodes"].as_array_mut().unwrap().push(node(
                    3,
                    "Panel",
                    json!([["windowRect", "0 0 10 10"]]),
                    json!([]),
                ));
            }
            _ => {}
        }
        let mut world = World::new();
        let e = install(&mut world, &input);
        let parent = world.get::<Tree>(e).unwrap().nodes[&1].kind.as_ptr();
        patch(
            &mut world,
            1,
            r#"{"nodes":[{"id":2,"attrsPatch":{"visible":"true"}}]}"#,
        )
        .unwrap();
        let tree = world.get::<Tree>(e).unwrap();
        assert_ne!(tree.nodes[&1].kind.as_ptr(), parent, "{case}");
        assert_eq!(tree.fade_starts.contains_key(&2), case == "fade");
        assert_eq!(
            hit(&world, 1, 5., 5., 1).unwrap(),
            if case == "hit" { 2 } else { 0 }
        );
        assert_eq!(tree.layouts.len(), if case == "container" { 3 } else { 2 });
    }
}

#[test]
fn sliding_window_preserves_ancestors_and_rolls_back_fades() {
    let mut input = fixture("0 0 10 10");
    input["nodes"][1]["attrs"]
        .as_array_mut()
        .unwrap()
        .push(json!(["useAlphaFade", "true"]));
    let mut fast = World::new();
    let mut full = World::new();
    let e = install(&mut fast, &input);
    let other = install(&mut full, &input);
    let before = geometry(&fast, 1).unwrap();
    let mut update = json!({"nodes":[
        {"id":1,"attrsPatch":{"hudOpacity":"0.5"}},
        {"id":2,"attrsPatch":{"visible":"true","windowRect":"bad rectangle"}}
    ]});
    assert!(patch(&mut fast, 1, &update.to_string()).is_err());
    assert_eq!(geometry(&fast, 1).unwrap(), before);
    let tree = fast.get::<Tree>(e).unwrap();
    assert!(tree.fade_starts.is_empty());
    assert!(tree.nodes[&2].hidden());
    assert_eq!(tree.nodes[&1].a("hudOpacity"), None);
    // Successful slides only touch the child. The failed batch above also
    // exercised rollback of the parent paint edit.
    update["nodes"].as_array_mut().unwrap().remove(0);
    let parent = tree.nodes[&1].kind.as_ptr();
    for rect in ["-5 0 5 10", "0 0 10 10"] {
        update["nodes"][0]["attrsPatch"]["windowRect"] = json!(rect);
        let revision = patch(&mut fast, 1, &update.to_string()).unwrap();
        let mut reference = update.clone();
        reference["defaults"] = json!({});
        assert_eq!(
            patch(&mut full, 1, &reference.to_string()).unwrap(),
            revision
        );
        assert_eq!(geometry(&fast, 1).unwrap(), geometry(&full, 1).unwrap());
        let tree = fast.get::<Tree>(e).unwrap();
        assert_eq!(tree.nodes[&1].kind.as_ptr(), parent);
        assert_eq!(
            tree.fade_starts,
            full.get::<Tree>(other).unwrap().fade_starts
        );
    }
}
