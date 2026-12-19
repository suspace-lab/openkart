use super::*;

fn compiled_metadata(
    world: &World,
    row: &Value,
    resources: &SourceResources,
    defaults: &LayoutDefaults,
) -> Map<String, Value> {
    let SourceInput::Compiled(source) = compile(world, row.clone(), resources, defaults).unwrap()
    else {
        panic!("expected compiled source bindings");
    };
    let mut metadata = source.metadata;
    let Value::Object(presentation) = json!(source.presentation.as_ref()) else {
        panic!("expected compiled presentation bindings");
    };
    metadata.extend(presentation);
    if let Some(panel) = source.panel {
        metadata.insert("panelPhase".into(), panel.authored_json());
    }
    metadata
}

#[test]
fn compiled_presentation_fields_keep_canonical_values() {
    let mut frame = compile_frame(&attrs(&json!({"attributes":[
        {"name":"texture","value":"ui_01"},
        {"name":"clientType","value":"transFill"}
    ]})))
    .unwrap();
    frame.caption = Rect {
        x: -0.,
        y: f64::NAN,
        w: f64::INFINITY,
        h: f64::NEG_INFINITY,
    };
    frame.caption_left_margin = -0.;
    frame.border[0] = 42.;
    let mut alternate = frame.clone();
    alternate.client_type = FrameClient::Fill;
    let mut optional = frame.clone();
    optional.client_type = FrameClient::None;

    let image_size = ImageSize([serde_json::Number::from_f64(-0.), None]);
    let mut bindings = PresentationBindings {
        frames: FrameBindings {
            frame: Some(frame),
            frames: vec![Some(alternate.clone()), None],
            backing: None,
            caption_bg: Some(optional),
            leg: None,
            combo_frames: vec![Some(alternate), None],
            scroll_frames: Some(ScrollFrameBindings {
                previous: None,
                next: None,
                thumb: None,
            }),
        },
        images: ImageBindings {
            images: BTreeMap::from([
                ("track".into(), Some(SourceImageId::Name("asset".into()))),
                (
                    "numeric".into(),
                    Some(SourceImageId::Number(serde_json::Number::from(u64::MAX))),
                ),
                ("missing".into(), None),
            ]),
            image_sizes: BTreeMap::from([("track".into(), image_size.clone())]),
            image: None,
            button_image_size: Some(image_size.clone()),
        },
    };

    let compare = |bindings: &PresentationBindings| {
        let typed = bindings.source_metadata();
        let wire = serde_json::to_value(bindings).unwrap();
        assert_eq!(
            typed,
            source_field::source_metadata(wire.as_object().unwrap())
        );
        typed
    };
    let initial = compare(&bindings);
    assert!(!initial.contains_key("image"));
    bindings.images.image = Some(None);
    let cleared = compare(&bindings);
    assert_eq!(cleared["image"], SourceField::read(&Value::Null));
    bindings.images.image = Some(Some(image_size));
    let selected = compare(&bindings);
    assert_ne!(selected["image"], cleared["image"]);
    bindings.frames.frame.as_mut().unwrap().caption.x = 0.;
    assert_ne!(compare(&bindings)["frame"], selected["frame"]);
}

#[test]
fn authored_tab_frame_follows_activation_and_explicit_selection() {
    let node = |selected, enabled| {
        Node::parse(&json!({"id":1,"kind":"TabButton","children":[],
            "attrs":[["frame","PlaneTabLeft"],["altFrame","PlaneTabLeftSelected"],
                ["actived","true"],["selected",selected],["enable",enabled]],
            "meta":{}}))
        .unwrap()
    };
    assert_eq!(
        active_frame(&node("true", "true"), &SourceResources::default()),
        Some("PlaneTabLeftSelected")
    );
    assert_eq!(
        active_frame(&node("false", "true"), &SourceResources::default()),
        Some("PlaneTabLeft")
    );
    assert_eq!(
        active_frame(&node("true", "false"), &SourceResources::default()),
        Some("PlaneTabLeft")
    );
    let authored = Node::parse(&json!({"id":1,"kind":"TabButton","children":[],
        "attrs":[["frame","PlaneTabLeft"],["altFrame","PlaneTabLeftSelected"],["actived","true"]],
        "meta":{}}))
    .unwrap();
    assert_eq!(
        active_frame(&authored, &SourceResources::default()),
        Some("PlaneTabLeftSelected")
    );
}

#[test]
fn transparent_frame_client_spellings_compile_to_one_paint_mode() {
    let frame = |client_type| {
        let raw = json!({"attributes": [
            {"name": "texture", "value": "ui_01"},
            {"name": "clientUV", "value": "0 511 512 512"},
            {"name": "clientType", "value": client_type}
        ]});
        serde_json::to_value(compile_frame(&attrs(&raw)).unwrap()).unwrap()
    };
    assert_eq!(frame("trans")["clientType"], "transFill");
    assert_eq!(
        frame("trans")["client"],
        json!({"x":0.,"y":511.,"width":512.,"height":1.})
    );
    assert_eq!(frame("trans"), frame("transFill"));
}

#[test]
fn left_top_texture_button_uses_the_normal_state_size() {
    let row = json!({"id":1,"kind":"ImageButton","children":[],
        "attrs":[["leftTopTex","0 70"],["autoLoadImage","slot_@zz"]],
        "meta":{"sourceBindings":true,"choice":false,"slotBinding":null,
            "imageAliases":{"slot_1@zz":"resolved_slot"},
            "buttonImageSize":["-0",18],
            "controlOwner":false,"action":true,"pageActions":false}});
    let resources = json!({"assets":{
        "resolved_slot":{"id":"normal","width":326,"height":67},
        "slot_2@zz":{"id":63,"width":312,"height":69}
    }});
    let resources = SourceResources::from_wire(&resources);
    let compiled = compiled_metadata(
        &World::new(),
        &row,
        &resources,
        &LayoutDefaults::from_wire(&Value::Null),
    );
    assert_eq!(compiled["image"], json!([326, 67]));
    assert_eq!(compiled["images"]["slot_1@zz"], "normal");
    assert_eq!(compiled["images"]["slot_2@zz"], 63);
    assert_eq!(compiled["imageSizes"]["slot_2@zz"], json!([312, 69]));
    assert_eq!(compiled["buttonImageSize"], json!(["-0", 18]));
    let mut fixed = row;
    fixed["meta"]["layoutImage"] = json!(["-0", 52]);
    fixed["attrs"][0] = json!(["windowSize", "196 66"]);
    fixed["attrs"]
        .as_array_mut()
        .unwrap()
        .push(json!(["nativeImageButtonSize", "true"]));
    let compiled = compiled_metadata(
        &World::new(),
        &fixed,
        &resources,
        &LayoutDefaults::from_wire(&Value::Null),
    );
    assert_eq!(compiled["image"], json!(["-0", 52]));
    assert_eq!(compiled["buttonImageSize"], json!([326, 67]));
}

#[test]
fn skin_policy_drives_default_frames_missing_fallback_combo_and_font_resolution() {
    let frame_def = |name: &str, texture: &str| {
        json!({"name": name, "children": [{"attributes": [
            {"name": "texture", "value": texture},
            {"name": "clientUV", "value": "0 0 10 10"}
        ]}]})
    };
    let resources = json!({
        "frames": {"children": [
            frame_def("TextButton", "ui_btn"),
            frame_def("DropDownButton", "ui_drop"),
            frame_def("NoFrameWarn", "ui_warn")
        ]},
        "assets": {
            "ui_btn": {"id": 1, "width": 16, "height": 16},
            "ui_drop": {"id": 2, "width": 16, "height": 16},
            "ui_warn": {"id": 3, "width": 16, "height": 16}
        },
        "fonts": {
            "default": {"id": 0, "height": 12},
            "bold14": {"id": 0, "height": 14}
        },
        "skin": {
            "widgetFrames": {
                "TextButton": "TextButton",
                "comboDropDownButton": "DropDownButton"
            },
            "missingFrameFallback": "NoFrameWarn",
            "comboRespectsShowFlag": true,
            "fontStyleFallback": true
        }
    });
    let resources = SourceResources::from_wire(&resources);
    let missing = json!({"id": 1, "kind": "Window", "children": [],
        "attrs": [["frame", "EmptyFill"]],
        "meta": {"sourceBindings": true, "choice": false, "slotBinding": null, "imageAliases": {},
            "controlOwner": false, "action": false, "pageActions": false}});
    let missing_compiled = compiled_metadata(
        &World::new(),
        &missing,
        &resources,
        &LayoutDefaults::from_wire(&Value::Null),
    );
    assert_eq!(missing_compiled["frame"]["texture"], "ui_warn");

    let combo_visible = json!({"id": 2, "kind": "ComboBox", "children": [],
        "attrs": [],
        "meta": {"sourceBindings": true, "choice": true, "slotBinding": null, "imageAliases": {},
            "controlOwner": false, "action": true, "pageActions": false}});
    let combo_compiled = compiled_metadata(
        &World::new(),
        &combo_visible,
        &resources,
        &LayoutDefaults::from_wire(&Value::Null),
    );
    assert_eq!(combo_compiled["comboFrames"][0]["texture"], "ui_drop");

    let combo_hidden = json!({"id": 3, "kind": "ComboBox", "children": [],
        "attrs": [["showDropDownButton", "false"]],
        "meta": {"sourceBindings": true, "choice": true, "slotBinding": null, "imageAliases": {},
            "controlOwner": false, "action": true, "pageActions": false}});
    let combo_hidden_compiled = compiled_metadata(
        &World::new(),
        &combo_hidden,
        &resources,
        &LayoutDefaults::from_wire(&Value::Null),
    );
    assert_eq!(combo_hidden_compiled["comboFrames"][0]["texture"], "");

    let get_bold = |k: &str| match k {
        "fontStyle" => Some("bold"),
        "fontSize" => Some("14"),
        _ => None,
    };
    assert_eq!(resolved_font_name(get_bold, &resources, None), "bold14");
    let mut text = Map::new();
    let attrs = BTreeMap::from([
        ("fontStyle".into(), "bold".into()),
        ("fontSize".into(), "14".into()),
    ]);
    let compiled = compile_text_fonts(
        &World::new(),
        "TextButton",
        &attrs,
        false,
        &resources,
        &mut text,
    )
    .unwrap();
    assert_eq!(compiled.name.as_deref(), Some("bold14"));
    let get_unknown = |k: &str| match k {
        "fontStyle" => Some("missing"),
        "fontSize" => Some("99"),
        _ => None,
    };
    assert_eq!(resolved_font_name(get_unknown, &resources, None), "default");
}

#[test]
fn compiled_frame_layout_keeps_the_number_projection() {
    let mut frame = compile_frame(&BTreeMap::new()).unwrap();
    frame.left.x = -0.;
    frame.left.w = f64::INFINITY;
    frame.caption.h = f64::NEG_INFINITY;
    frame.client.w = 17.5;
    frame.client.h = 18.25;
    frame.caption_left_margin = f64::NAN;
    frame.bottom_right_margin = -0.;
    let projected = FrameSource::from_wire(&json!(&frame)).unwrap();
    let scroll = frame.scroll_extent();
    let direct = frame.for_layout();
    assert_eq!(json!(&direct), json!(&projected));
    assert_eq!(direct.border(), projected.border());
    assert_eq!(direct.client_extent, projected.client_extent);
    assert_eq!(direct.left.x.to_bits(), (-0.0_f64).to_bits());
    assert_eq!(direct.bottom_right_margin.to_bits(), (-0.0_f64).to_bits());
    assert_eq!(scroll, [17.5, 18.25]);
}
