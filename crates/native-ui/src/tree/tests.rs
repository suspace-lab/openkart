use super::geometry::encode_layouts;
use super::patch_and_query::try_patch_with_fields;
use super::*;

#[cfg(test)]
mod class_contract_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn repeated_window_queries_preserve_precedence_defaults_and_validation() {
        let mut world = World::new();
        let source = json!({"root":1,"defaults":{},"nodes":[{
            "id":1,"kind":"Panel","children":[],"meta":{},
            "attrs":[["windowRect","2 3 12 23"],["windowSize","8 9"]]
        }]});
        let owner = create(&mut world, &source.to_string()).unwrap();
        let tree = get(&world, owner).unwrap();
        let mut node = tree.nodes[&1].clone();
        let layout = |n: &Node| {
            tree.window(n, Rect::default(), [None, None])
                .map(Rect::array)
        };
        assert_eq!(layout(&node).unwrap(), [2., 3., 10., 20.]);
        node.attrs.remove("windowRect");
        assert_eq!(layout(&node).unwrap(), [0., 0., 8., 9.]);
        node.attrs.insert("adjust".into(), "1 2".into());
        assert_eq!(layout(&node).unwrap(), [1., 2., 8., 9.]);
        node.attrs.insert("anchor".into(), "1".into());
        assert!(layout(&node).is_err());
        node.attrs.remove("anchor");
        node.attrs.insert("adjust".into(), "1e100 0".into());
        assert!(layout(&node).is_err());
    }

    #[test]
    fn scrollbar_authored_minimum_constrains_the_thumb_and_travel() {
        for (height, thumb, travel) in [(100., 25., 75.), (20., 20., 0.)] {
            let mut world = World::new();
            let source = json!({"root":1,"defaults":{},"nodes":[{
                "id":1,"kind":"ScrollBar","children":[],"meta":{},
                "attrs":[["windowRect",format!("0 0 16 {height}")], ["scrollType","vertical"],
                         ["minScrollButtonHeight","25"], ["scrollExtent","1000"], ["value","0.5"]]
            }]});
            let owner = create(&mut world, &source.to_string()).unwrap();
            let slider = super::geometry::slider(&world, owner, 1).unwrap();
            assert_eq!(
                &slider[12..18],
                &[0., (travel / 2_f64).floor(), 16., thumb, travel, 1.]
            );
        }
    }

    #[test]
    fn grid_classes_resize_their_outer_window_and_place_cards_identically() {
        let mut expected = None;
        for kind in ["GridSelector", "GridSelectorEx", "GridSelectorDivLoad"] {
            let mut world = World::new();
            let source = json!({
                "root":1, "defaults":{}, "nodes":[
                    {"id":1,"kind":kind,"attrs":[["windowRect","12 30 400 400"],["alignSize","2"],["maxLine","1"],["alignMargin","4 6"],["clientMargin","2 3 5 7"]],"children":[2,3],"meta":{}},
                    {"id":2,"kind":"Panel","attrs":[["windowRect","0 0 50 60"]],"children":[],"meta":{}},
                    {"id":3,"kind":"Panel","attrs":[["windowRect","0 0 50 60"]],"children":[],"meta":{}}
                ]
            });
            let owner = create(&mut world, &source.to_string()).unwrap();
            let tree = get(&world, owner).unwrap();
            let actual = tree
                .layouts
                .iter()
                .map(|row| row.rect.array())
                .collect::<Vec<_>>();
            assert_eq!(
                actual,
                [
                    [12., 30., 111., 70.],
                    [14., 33., 50., 60.],
                    [68., 33., 50., 60.]
                ]
            );
            assert_eq!(tree.arrangements[&1].children.len(), 2);
            if let Some(expected) = &expected {
                assert_eq!(&actual, expected);
            } else {
                expected = Some(actual);
            }
            remove(&mut world, owner).unwrap();
        }
    }

    #[test]
    fn framed_grid_can_reserve_space_for_static_header() {
        let mut world = World::new();
        let source = json!({
            "root": 1, "defaults": {}, "nodes":[
                {"id":1,"kind":"GridSelector","attrs":[["windowRect","12 30 400 400"],["fitGridHeader","true"],["clientMargin","2 -10 5 7"]],"children":[2,3],
                    "meta":{"frame":{"caption":{"height":5},"bottom":{"height":5}}}},
                {"id":2,"kind":"Panel","attrs":[["windowRect","0 0 50 60"]],"children":[],"meta":{}},
                {"id":3,"kind":"Label","attrs":[["windowRect","0 -40 50 -20"]],"children":[],"dialect":{"staticChild":true},"meta":{}}
            ]
        });
        let owner = create(&mut world, &source.to_string()).unwrap();
        let tree = get(&world, owner).unwrap();
        let actual = tree
            .layouts
            .iter()
            .map(|row| row.rect.array())
            .collect::<Vec<_>>();
        assert_eq!(
            actual,
            [
                [12., 30., 57., 107.],
                [14., 65., 50., 60.],
                [12., 35., 50., 20.]
            ]
        );
    }

    #[test]
    fn aligned_grid_realigns_after_resizing_to_cards() {
        let mut world = World::new();
        let source = json!({
            "root": 1, "defaults": {}, "nodes": [
                {"id": 1, "kind": "Container", "attrs": [["windowRect", "0 0 748 556"]], "children": [2], "meta": {}},
                {"id": 2, "kind": "GridSelector", "attrs": [
                    ["windowRect", "0 0 340 430"],
                    ["align", "hcenter"],
                    ["alignSize", "1"],
                    ["maxLine", "4"],
                    ["clientMargin", "0 -1 0 0"],
                    ["alignMargin", "0 0"]
                ], "children": [3, 4], "meta": {}},
                {"id": 3, "kind": "Panel", "attrs": [["windowRect", "0 0 750 128"]], "children": [], "meta": {}},
                {"id": 4, "kind": "Panel", "attrs": [["windowRect", "0 0 750 128"]], "children": [], "meta": {}}
            ]
        });
        let owner = create(&mut world, &source.to_string()).unwrap();
        let tree = get(&world, owner).unwrap();
        assert_eq!(
            tree.layouts
                .iter()
                .map(|row| row.rect.array())
                .collect::<Vec<_>>(),
            [
                [0., 0., 748., 556.],
                [-1., 0., 750., 255.],
                [-1., -1., 750., 128.],
                [-1., 127., 750., 128.],
            ]
        );
        remove(&mut world, owner).unwrap();

        let centered = json!({
            "root": 1, "defaults": {}, "nodes": [
                {"id": 1, "kind": "Container", "attrs": [["windowRect", "0 0 400 300"]], "children": [2], "meta": {}},
                {"id": 2, "kind": "GridSelector", "attrs": [
                    ["windowRect", "0 0 100 100"],
                    ["align", "center"],
                    ["alignSize", "1"],
                    ["maxLine", "2"],
                    ["clientMargin", "0 0 0 0"],
                    ["alignMargin", "0 0"]
                ], "children": [3], "meta": {}},
                {"id": 3, "kind": "Panel", "attrs": [["windowRect", "0 0 200 60"]], "children": [], "meta": {}}
            ]
        });
        let owner = create(&mut world, &centered.to_string()).unwrap();
        let tree = get(&world, owner).unwrap();
        assert_eq!(
            tree.layouts
                .iter()
                .map(|row| row.rect.array())
                .collect::<Vec<_>>(),
            [
                [0., 0., 400., 300.],
                [100., 120., 200., 60.],
                [100., 120., 200., 60.],
            ]
        );
    }

    #[test]
    fn measured_label_can_center_on_the_authored_vertical_anchor() {
        let mut world = World::new();
        let source = json!({
            "root":1,"nodes":[
                {"id":1,"kind":"Container","attrs":[["windowRect","0 0 800 600"]],"children":[2],"meta":{}},
                {"id":2,"kind":"Label","attrs":[["windowRect","300 20 531 21"],["autoSizing","true"]],
                 "children":[],"meta":{"layoutText":"M","font":{"height":12,"advances":{"M":12}},
                 "constraint":{"centerOnAuthoredRectY":true}}}
            ],"defaults":{}
        });
        let owner = create(&mut world, &source.to_string()).unwrap();
        let tree = get(&world, owner).unwrap();
        assert_eq!(
            tree.layouts
                .iter()
                .find(|row| row.node == 2)
                .unwrap()
                .rect
                .array(),
            [300., 14., 12., 12.]
        );
    }

    #[test]
    fn auto_sized_label_measures_its_framed_client() {
        let mut world = World::new();
        let source = json!({
            "root":1,"nodes":[
                {"id":1,"kind":"Container","attrs":[["windowRect","0 0 800 600"]],"children":[2],"meta":{}},
                {"id":2,"kind":"Label","attrs":[["windowRect","101 167 122 168"],["autoSizing","true"]],
                 "children":[],"meta":{"layoutText":"30","font":{"height":12,"advances":{"3":6,"0":6}},
                 "frame":{"left":{"width":3},"right":{"width":4},"caption":{"height":5},"bottom":{"height":2}}}}
            ],"defaults":{}
        });
        let owner = create(&mut world, &source.to_string()).unwrap();
        let tree = get(&world, owner).unwrap();
        let label = tree.layouts.iter().find(|row| row.node == 2).unwrap();
        assert_eq!(label.rect.array(), [101., 167., 19., 19.]);
        assert_eq!(
            tree.nodes[&2].client(label.rect).array(),
            [104., 172., 12., 12.]
        );
    }

    #[test]
    fn static_children_use_the_client_origin_without_moving_the_arranged_items() {
        for (kind, extra) in [("GridSelectorEx", "alignSize"), ("TabControl", "tabGap")] {
            let mut world = World::new();
            let source = json!({
                "root":1, "defaults":{}, "nodes":[
                    {"id":1,"kind":kind,"attrs":[["windowRect","12 30 112 90"],[extra,"2"]],"children":[2,3],"meta":{}},
                    {"id":2,"kind":"Panel","attrs":[["windowRect","0 0 50 20"]],"children":[],"meta":{}},
                    {"id":3,"kind":"Label","attrs":[["windowRect","5 -10 34 0"]],"children":[],"dialect":{"staticChild":true},"meta":{}}
                ]
            });
            let owner = create(&mut world, &source.to_string()).unwrap();
            let tree = get(&world, owner).unwrap();
            assert_eq!(tree.arrangements[&1].children.len(), 1);
            assert_eq!(
                tree.layouts
                    .iter()
                    .find(|l| l.node == 3)
                    .unwrap()
                    .rect
                    .array(),
                [17., 20., 29., 10.]
            );
            assert!(tree
                .layouts
                .iter()
                .find(|l| l.node == 3)
                .unwrap()
                .clip
                .is_none());
            remove(&mut world, owner).unwrap();
        }
    }

    #[test]
    fn menu_input_keeps_the_popup_through_gaps_and_excludes_uncovered_corners() {
        let mut world = World::new();
        let source = json!({
            "root":1, "defaults":{}, "nodes":[
                {"id":1,"kind":"Panel","attrs":[["windowRect","0 0 800 600"]],"children":[2],"meta":{}},
                {"id":2,"kind":"MenuButton","attrs":[["windowRect","20 40 80 80"],["menuName","popup"],["menuLeftTop","40 50"],["foldType","mouseOn"],["nativeMenuTrigger","true"]],"children":[3],"meta":{}},
                {"id":3,"kind":"Panel","attrs":[["name","popup"],["windowRect","0 0 100 80"]],"children":[],"meta":{}}
            ]
        });
        let owner = create(&mut world, &source.to_string()).unwrap();
        assert_eq!(get(&world, owner).unwrap().layouts.len(), 2);
        for step in 0..=10 {
            let t = f64::from(step) / 10.;
            let output = menu(&mut world, owner, 0, 0, 50. + 120. * t, 60. + 70. * t).unwrap();
            assert_eq!(output[0], 2);
            assert_eq!(get(&world, owner).unwrap().layouts.len(), 3);
        }
        // Moving to an uncovered corner starts the 300ms grace timer; the popup
        // stays open before 300ms and folds once 300ms elapse.
        assert_eq!(menu(&mut world, owner, 0, 0, 21., 165.).unwrap()[0], 2);
        let e = entity(&world, owner).unwrap();
        world.get_mut::<Tree>(e).unwrap().frame_time = 300.0;
        assert_eq!(menu(&mut world, owner, 0, 0, 21., 165.).unwrap()[0], 0);
        assert_eq!(get(&world, owner).unwrap().layouts.len(), 2);
        let update = json!({"nodes":[{"id":2,"attrsPatch":{"foldType":"click"}}]});
        patch(&mut world, owner, &update.to_string()).unwrap();
        assert_eq!(menu(&mut world, owner, 0, 0, 50., 60.).unwrap()[0], 0);
        assert_eq!(menu(&mut world, owner, 1, 2, 0., 0.).unwrap()[0], 2);
        assert_eq!(menu(&mut world, owner, 1, 2, 0., 0.).unwrap()[0], 0);
        remove(&mut world, owner).unwrap();
    }
}

#[cfg(test)]
mod measured_size_tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Value {
        json!({"root":1,"nodes":[
            {"id":1,"kind":"Panel","attrs":[["windowRect","0 0 800 600"]],"children":[2],"meta":{}},
            {"id":2,"kind":"Panel","attrs":[["windowRect","10 20 110 70"]],"children":[],"meta":{"measuredSize":[null,90]}}
        ],"defaults":{}})
    }

    #[test]
    fn fullscreen_layout_uses_the_view_space_and_nested_client_space() {
        let mut input = json!({"root":1,"nodes":[
            {"id":1,"kind":"Panel","attrs":[["windowRect","fullscreen"]],"children":[2],"meta":{}},
            {"id":2,"kind":"Panel","attrs":[["windowRect","10 20 210 120"]],"children":[3],"meta":{}},
            {"id":3,"kind":"Panel","attrs":[["leftTopWH","fullscreen"]],"children":[4],"meta":{}},
            {"id":4,"kind":"Panel","attrs":[["windowRect","fullscreen"]],"children":[],"meta":{}}
        ]});
        for (width, height) in [
            (800, 600),
            (1024, 768),
            (1400, 1050),
            (1600, 900),
            (1920, 1080),
        ] {
            input["coordinateSpace"] = json!({"width":width,"height":height});
            let mut tree = Tree::read(&input).unwrap();
            tree.relayout().unwrap();
            assert_eq!(
                tree.frame[..4],
                [width as f64, height as f64, width as f64, height as f64]
            );
            let rectangles = tree
                .layouts
                .iter()
                .map(|row| row.rect.array())
                .collect::<Vec<_>>();
            assert_eq!(
                rectangles,
                [
                    [0., 0., width as f64, height as f64],
                    [10., 20., 200., 100.],
                    [10., 20., 200., 100.],
                    [10., 20., 200., 100.]
                ]
            );
        }
        input["coordinateSpace"]["width"] = json!(0);
        assert!(Tree::read(&input).is_err());
    }

    #[test]
    fn list_default_flows_vertically_and_keeps_the_authored_join() {
        let mut input = json!({"root":1,"nodes":[
            {"id":1,"kind":"Panel","attrs":[["windowRect","0 0 800 600"]],"children":[2],"meta":{}},
            {"id":2,"kind":"List","attrs":[["windowRect","0 0 386 132"],["listGap","-10"]],"children":[3,4],"meta":{}},
            {"id":3,"kind":"ImageButton","attrs":[["windowSize","335 78"]],"children":[],"meta":{}},
            {"id":4,"kind":"ImageButton","attrs":[["windowSize","335 78"]],"children":[],"meta":{}}
        ],"defaults":{}});
        for (axis, vertical, position, max_scroll) in [
            (None, true, [0., 68., 335., 78.], 14.),
            (Some("horizon"), false, [325., 0., 335., 78.], 274.),
        ] {
            if let Some(axis) = axis {
                input["nodes"][1]["attrs"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(["scrollType", axis]));
            }
            let mut tree = Tree::read(&input).unwrap();
            tree.relayout().unwrap();
            let list = &tree.arrangements[&2];
            assert_eq!(list.vertical, vertical);
            assert_eq!(list.children[1].array(), position);
            assert_eq!(list.max_scroll, max_scroll);
        }
    }

    #[test]
    fn rigid_scroll_only_lays_out_and_hits_whole_items_at_native_stops() {
        for (kind, axis, size, margin, gap, threshold, point) in [
            (
                "List",
                "vertical",
                "30 68",
                ("listMargin", "0 1 0 2"),
                "listGap",
                12.,
                (5., 55.),
            ),
            (
                "TabControl",
                "horizon",
                "68 30",
                ("tabMargin", "1 0 2 0"),
                "tabGap",
                20.,
                (55., 5.),
            ),
        ] {
            for (rigid, auto_align, offset, visible, start, masked_hit) in [
                (true, false, threshold - 0.25, &[2, 3][..], 7., 0),
                (true, false, threshold, &[3, 4][..], 7., 0),
                (true, false, 100., &[4, 5][..], 7., 0),
                (true, true, 0., &[2, 3][..], 9., 0),
                (false, false, 0., &[2, 3, 4][..], 7., 4),
            ] {
                let mut input = json!({"root":1,"defaults":{},"nodes":[
                    {"id":1,"kind":kind,"attrs":[["windowSize",size],["scrollType",axis],margin,
                        [gap,"4"],["scrollButtonSize","6 6"],["rigidScroll",rigid.to_string()]],
                     "children":[2,3,4,5,6],"meta":{"scroll":offset}},
                    {"id":2,"kind":"Button","attrs":[["windowSize","20 20"]],"children":[],"meta":{"hit":1}},
                    {"id":3,"kind":"Button","attrs":[["windowSize","20 20"]],"children":[],"meta":{"hit":1}},
                    {"id":4,"kind":"Button","attrs":[["windowSize","20 20"]],"children":[],"meta":{"hit":1}},
                    {"id":5,"kind":"Button","attrs":[["windowSize","20 20"]],"children":[],"meta":{"hit":1}},
                    {"id":6,"kind":"Button","attrs":[["windowSize","5 5"],["layoutRole","chrome"]],"children":[],"meta":{}}
                ]});
                if !auto_align {
                    input["nodes"][0]["attrs"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!(["autoAlign", "false"]));
                }
                let mut world = World::new();
                let handle = create(&mut world, &input.to_string()).unwrap();
                let tree = get(&world, handle).unwrap();
                let a = &tree.arrangements[&1];
                assert_eq!(a.children.len(), 4);
                assert_eq!(a.max_scroll, if rigid { 43. } else { 39. });
                assert_eq!(tree.nodes[&1].children, vec![2, 3, 4, 5, 6]);
                assert!(tree.layouts.iter().any(|l| l.node == 6));
                let rows = tree
                    .layouts
                    .iter()
                    .filter(|l| (2..=5).contains(&l.node))
                    .collect::<Vec<_>>();
                assert_eq!(
                    rows.iter().map(|l| l.node).collect::<Vec<_>>(),
                    visible,
                    "{kind} at {offset}"
                );
                let axis_position = |l: &Layout| if a.vertical { l.rect.y } else { l.rect.x };
                assert_eq!(axis_position(rows[0]), start);
                assert_eq!(axis_position(rows[1]), start + 24.);
                assert_eq!(
                    super::geometry::hit(&world, handle, point.0, point.1, 1).unwrap(),
                    masked_hit
                );
            }
        }
    }

    #[test]
    fn horizontal_rigid_tab_control_reaches_the_final_card_when_max_scroll_is_below_the_first_step()
    {
        // An exchange grid holds six 70px cards with a 5px gap in a 429px
        // horizontal rigid TabControl (394px view, 56px max scroll).
        let mut input = json!({"root":1,"defaults":{},"nodes":[
            {"id":1,"kind":"Container","attrs":[["windowRect","0 0 800 600"]],"children":[2],"meta":{}},
            {"id":2,"kind":"TabControl","attrs":[
                ["name","exchangegrid"],["windowRect","1 22 430 112"],["scrollType","horizon"],
                ["tabGap","5"],["scrollButtonSize","15 80"],["viewMargin","-5 -5 0 0"],
                ["rigidScroll","true"],["autoAlign","false"],["hideScrollAtNoScrollableArea","false"]
            ],"children":[3,4,5,6,7,8],"meta":{"scroll":0}},
            {"id":3,"kind":"Button","attrs":[["name","plant-shop:3886"],["windowSize","70 70"]],"children":[],"meta":{"hit":1}},
            {"id":4,"kind":"Button","attrs":[["name","plant-shop:3932"],["windowSize","70 70"]],"children":[],"meta":{"hit":1}},
            {"id":5,"kind":"Button","attrs":[["name","plant-shop:3934"],["windowSize","70 70"]],"children":[],"meta":{"hit":1}},
            {"id":6,"kind":"Button","attrs":[["name","plant-shop:3888"],["windowSize","70 70"]],"children":[],"meta":{"hit":1}},
            {"id":7,"kind":"Button","attrs":[["name","plant-shop:3890"],["windowSize","70 70"]],"children":[],"meta":{"hit":1}},
            {"id":8,"kind":"Button","attrs":[["name","plant-shop:3889"],["windowSize","70 70"]],"children":[],"meta":{"hit":1}}
        ]});
        let mut world = World::new();
        let handle = create(&mut world, &input.to_string()).unwrap();
        let tree = get(&world, handle).unwrap();
        let arrangement = tree.arrangements[&2].clone();
        assert!(!arrangement.vertical);
        assert_eq!(arrangement.max_scroll, 56.);
        let view = arrangement.view.unwrap();
        assert_eq!(view.w, 394.);
        assert_eq!(
            arrangement.rigid_visibility,
            Some(vec![true, true, true, true, true, false])
        );
        let card_rows = |tree: &Tree| {
            tree.layouts
                .iter()
                .filter(|layout| (3..=8).contains(&layout.node))
                .map(|layout| (layout.node, layout.rect.array()))
                .collect::<Vec<_>>()
        };
        let rows = card_rows(get(&world, handle).unwrap());
        assert_eq!(
            rows.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![3, 4, 5, 6, 7]
        );
        assert_eq!(rows[0].1, [21., 27., 70., 70.]);
        assert_eq!(rows[4].1, [321., 27., 70., 70.]);
        assert_eq!(hit(&world, handle, 356., 62., 1).unwrap(), 7);

        let apply_scroll = |world: &mut World, offset: f64| {
            let mut tree = get_mut(world, handle).unwrap();
            tree.nodes.get_mut(&2).unwrap().presentation.layout.scroll = offset;
            tree.relayout().unwrap();
        };
        let nav = crate::compute::command(&mut world, 30, &[]).unwrap()[0];
        for wheel in [false, true] {
            let delta = if wheel {
                let scaled = crate::compute::command(
                    &mut world,
                    31,
                    &[nav, 0., 120., 0., 0., 0., 12., view.w, 0.],
                )
                .unwrap();
                assert_eq!(scaled[0], 120.);
                assert_eq!(scaled[1], 1.);
                scaled[0]
            } else {
                let event = crate::compute::command(
                    &mut world,
                    31,
                    &[
                        nav,
                        8.,
                        1.,
                        1.,
                        arrangement.max_scroll,
                        view.w,
                        view.h,
                        0.,
                        0.,
                    ],
                )
                .unwrap();
                assert_eq!(event[0], view.w);
                event[0]
            };
            let offset = crate::compute::command(
                &mut world,
                31,
                &[nav, 9., 1., arrangement.max_scroll, 0., delta],
            )
            .unwrap()[0];
            assert_eq!(offset, 56., "{wheel}");
            apply_scroll(&mut world, offset);
            let tree = get(&world, handle).unwrap();
            assert_eq!(
                tree.arrangements[&2].rigid_visibility,
                Some(vec![false, true, true, true, true, true]),
                "{wheel}"
            );
            let rows = card_rows(tree);
            assert_eq!(
                rows.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
                vec![4, 5, 6, 7, 8],
                "{wheel}"
            );
            assert_eq!(rows[0].1, [40., 27., 70., 70.], "{wheel}");
            let last = rows[4].1;
            assert_eq!(last, [340., 27., 70., 70.], "{wheel}");
            assert_eq!(
                hit(&world, handle, last[0] + 35., last[1] + 35., 1).unwrap(),
                8,
                "{wheel}"
            );

            let back = if wheel {
                let scaled = crate::compute::command(
                    &mut world,
                    31,
                    &[nav, 0., -120., 0., 0., 400., 12., view.w, 0.],
                )
                .unwrap();
                scaled[0]
            } else {
                let event = crate::compute::command(
                    &mut world,
                    31,
                    &[
                        nav,
                        8.,
                        1.,
                        -1.,
                        arrangement.max_scroll,
                        view.w,
                        view.h,
                        0.,
                        offset,
                    ],
                )
                .unwrap();
                event[0]
            };
            let offset = crate::compute::command(
                &mut world,
                31,
                &[nav, 9., 1., arrangement.max_scroll, 56., back],
            )
            .unwrap()[0];
            assert_eq!(offset, 0., "{wheel}");
            apply_scroll(&mut world, offset);
            let tree = get(&world, handle).unwrap();
            assert_eq!(
                tree.arrangements[&2].rigid_visibility,
                Some(vec![true, true, true, true, true, false]),
                "{wheel}"
            );
            let rows = card_rows(tree);
            assert_eq!(
                rows.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
                vec![3, 4, 5, 6, 7],
                "{wheel}"
            );
            assert_eq!(rows[0].1, [21., 27., 70., 70.], "{wheel}");
        }
        input["nodes"][1]["attrs"] = json!([["name", "exchangegrid"]]);
        assert!(Tree::read(&input).is_ok());
    }

    #[test]
    fn viewport_axes_keep_authored_offsets_and_scroll_inside_the_owner_clip() {
        for (axis, vertical, extent, position) in [
            ("vertical", true, 62., [17., 17., 150., 100.]),
            ("horizontal", false, 57., [2., 32., 150., 100.]),
        ] {
            let input = json!({"root":1,"nodes":[
                {"id":1,"kind":"Panel","attrs":[["windowRect","0 0 800 600"]],"children":[2],"meta":{}},
                {"id":2,"kind":"ViewportPanel","attrs":[["windowRect","10 20 110 70"],["scrollType",axis]],"children":[3],"meta":{"scroll":15,"sourceBindings":true,"choice":false,"slotBinding":null,"imageAliases":{},"controlOwner":false,"action":false,"pageActions":false}},
                {"id":3,"kind":"Panel","attrs":[["windowRect","7 12 157 112"]],"children":[],"meta":{}}
            ],"defaults":{}});
            let mut world = World::new();
            let handle = super::create(&mut world, &input.to_string()).unwrap();
            let tree = super::get(&world, handle).unwrap();
            let viewport = &tree.arrangements[&2];
            assert_eq!(viewport.vertical, vertical);
            assert!(viewport.scrollable);
            assert_eq!(viewport.max_scroll, extent);
            assert_eq!(viewport.children[0].array(), [7., 12., 150., 100.]);
            assert_eq!(tree.nodes[&2].presentation.hit_mask & 4, 4);
            let child = tree.layouts.iter().find(|layout| layout.node == 3).unwrap();
            assert_eq!(child.rect.array(), position);
            assert_eq!(child.clip.unwrap().array(), [10., 20., 100., 50.]);
        }
    }

    #[test]
    fn measured_resize_uses_retained_intrinsic_extent_and_can_be_removed() {
        let mut input = fixture();
        let tree = Tree::read(&input).unwrap();
        assert_eq!(
            tree.intrinsic(2, Rect::default(), 0).unwrap().array(),
            [10., 20., 100., 90.]
        );
        input["nodes"][1]["meta"]["measuredSize"] = Value::Null;
        let tree = Tree::read(&input).unwrap();
        assert_eq!(
            tree.intrinsic(2, Rect::default(), 0).unwrap().array(),
            [10., 20., 100., 50.]
        );
    }

    #[test]
    fn rejected_resize_keeps_accepted_tree_and_release_drops_all_state() {
        let input = fixture();
        let mut tree = Tree::read(&input).unwrap();
        tree.relayout().unwrap();
        let before = encode_layouts(&tree.layouts);
        let mut world = World::new();
        let entity = world.spawn(tree).id();
        world.init_resource::<Trees>();
        world.resource_mut::<Trees>().handles.insert(1, entity);
        for invalid in [
            json!([null, -1]),
            json!(["100", 90]),
            json!([100]),
            json!({"height":90}),
        ] {
            let mut child = input["nodes"][1].clone();
            child["meta"]["measuredSize"] = invalid;
            let packet = json!({"root":1,"sourceRows":true,"nodes":[child]});
            assert!(try_patch_with_fields(&mut world, 1, &packet.to_string(), &[], &[]).is_err());
            assert_eq!(
                encode_layouts(&world.get::<Tree>(entity).unwrap().layouts),
                before
            );
        }
        remove(&mut world, 1).unwrap();
        assert_eq!(stats(&world), vec![0.; 5]);
        assert!(world.get::<Tree>(entity).is_none());
    }

    #[test]
    fn selected_text_tab_expands_after_flow_without_moving_its_neighbor() {
        let mut input = json!({"root":1,"nodes":[
            {"id":1,"kind":"Panel","attrs":[["windowRect","0 0 800 600"]],"children":[2,3],"meta":{"flow":{"axis":"horizontal"}}},
            {"id":2,"kind":"TextButton","attrs":[["windowRect","0 0 100 20"],["nativeTextWidth","true"],["nativeTextWidthPadding","25"],["nativeTextTabEdges","-2 -2 2 2"],["selected","false"]],"children":[],"meta":{"translatedText":"AA","widthFont":{"advances":{"A":10}}}},
            {"id":3,"kind":"TextButton","attrs":[["windowRect","0 0 100 20"]],"children":[],"meta":{}}
        ],"defaults":{"preview":{"tabTextPadding":10}}});
        let mut normal = Tree::read(&input).unwrap();
        normal.relayout().unwrap();
        let rectangle = |tree: &Tree, id| {
            tree.layouts
                .iter()
                .find(|layout| layout.node == id)
                .unwrap()
                .rect
        };
        assert_eq!(normal.intrinsic(2, Rect::default(), 0).unwrap().w, 45.);
        let neighbor = rectangle(&normal, 3);
        input["nodes"][1]["attrs"][4][1] = json!("true");
        let mut selected = Tree::read(&input).unwrap();
        selected.relayout().unwrap();
        assert_eq!(
            rectangle(&selected, 2),
            Rect {
                x: -2.,
                y: -2.,
                w: 49.,
                h: 24.
            }
        );
        assert_eq!(rectangle(&selected, 3), neighbor);
        assert_eq!(selected.intrinsic(2, Rect::default(), 0).unwrap().w, 45.);
        input["nodes"][1]["attrs"][3][1] = json!("0 1 NaN 2");
        assert!(Tree::read(&input).is_err());
    }

    #[test]
    fn tab_control_hides_chrome_when_hide_scroll_at_no_scrollable_area_fits_even_with_force_flag() {
        let make_tree = |tabs: usize| {
            let mut nodes = vec![json!({
                "id": 1,
                "kind": "TabControl",
                "attrs": [
                    ["windowRect", "0 0 200 24"],
                    ["scrollType", "horizon"],
                    ["scrollButtonSize", "18 18"],
                    ["tabGap", "0"],
                    ["forceScrollVisible", "true"],
                    ["hideScrollAtNoScrollableArea", "true"]
                ],
                "children": (2..=tabs as u32 + 3).collect::<Vec<_>>(),
                "meta": {}
            })];
            nodes.push(json!({
                "id": 2,
                "kind": "TextButton",
                "attrs": [["windowSize", "18 18"], ["layoutRole", "chrome"]],
                "children": [],
                "meta": {}
            }));
            nodes.push(json!({
                "id": 3,
                "kind": "TextButton",
                "attrs": [["windowSize", "18 18"], ["layoutRole", "chrome"]],
                "children": [],
                "meta": {}
            }));
            for i in 0..tabs {
                nodes.push(json!({
                    "id": i + 4,
                    "kind": "TextButton",
                    "attrs": [["windowRect", "0 0 80 22"]],
                    "children": [],
                    "meta": {}
                }));
            }
            let mut tree = Tree::read(&json!({"root":1,"nodes":nodes,"defaults":{}})).unwrap();
            tree.relayout().unwrap();
            tree
        };
        let fit = make_tree(2);
        assert_eq!(fit.arrangements[&1].max_scroll, 0.);
        assert!(!fit.layouts.iter().any(|l| l.node == 2 || l.node == 3));
        assert_eq!(fit.layouts.iter().find(|l| l.node == 4).unwrap().rect.x, 0.);

        let overflow = make_tree(3);
        assert!(overflow.arrangements[&1].max_scroll > 0.);
        assert!(overflow.layouts.iter().any(|l| l.node == 2));
        assert!(overflow.layouts.iter().any(|l| l.node == 3));
        assert_eq!(
            overflow
                .layouts
                .iter()
                .find(|l| l.node == 4)
                .unwrap()
                .rect
                .x,
            18.
        );
    }

    #[test]
    fn depth_bias_reorders_same_plane_subtrees_without_breaking_anchors_or_overlay_plane() {
        let mut anchored = json!({
            "id": 4,
            "kind": "Panel",
            "attrs": [["windowRect", "0 0 20 10"], ["depthBias", "-1"]],
            "children": [],
            "meta": {"constraint": {"target": 2, "edge": "above"}}
        });
        let input = json!({
            "root": 1,
            "nodes": [
                {"id": 1, "kind": "Panel", "attrs": [["windowRect", "0 0 800 600"]], "children": [2, 3, 4, 5], "meta": {}},
                {"id": 2, "kind": "Panel", "attrs": [["windowRect", "10 40 60 80"], ["depthBias", "50"]], "children": [6], "meta": {}},
                {"id": 3, "kind": "Panel", "attrs": [["windowRect", "0 0 30 30"]], "children": [], "meta": {}},
                anchored.take(),
                {"id": 5, "kind": "Panel", "attrs": [["windowRect", "0 0 30 30"], ["paintLayer", "overlay"], ["depthBias", "-100"]], "children": [], "meta": {}},
                {"id": 6, "kind": "Panel", "attrs": [["windowRect", "0 0 10 10"]], "children": [], "meta": {}}
            ],
            "defaults": {}
        });
        let mut tree = Tree::read(&input).unwrap();
        tree.relayout().unwrap();
        let order: Vec<u32> = tree.layouts.iter().map(|l| l.node).collect();
        assert_eq!(order, vec![1, 4, 3, 2, 6, 5]);
        assert_eq!(
            tree.layouts
                .iter()
                .find(|l| l.node == 4)
                .unwrap()
                .rect
                .array(),
            [10., 30., 20., 10.]
        );
    }

    #[test]
    fn menu_button_positions_popup_from_button_right_edge_and_menu_left_top() {
        let input = json!({
            "root": 1,
            "nodes": [
                {"id": 1, "kind": "Container", "attrs": [["windowRect", "0 0 800 600"]], "children": [2, 3], "meta": {}},
                {"id": 2, "kind": "MenuButton", "attrs": [["name", "rev"], ["windowRect", "20 90 80 150"], ["menuName", "revMenu"], ["menuLeftTop", "20 -15"]], "children": [4], "meta": {}},
                {"id": 3, "kind": "MenuButton", "attrs": [["name", "classic"], ["windowRect", "10 20 71 107"], ["menuName", "classicMenu"], ["menuLeftTop", "-77 85"]], "children": [5], "meta": {}},
                {"id": 4, "kind": "Panel", "attrs": [["name", "revMenu"], ["windowRect", "0 0 200 100"]], "children": [], "meta": {}},
                {"id": 5, "kind": "Panel", "attrs": [["name", "classicMenu"], ["windowRect", "0 0 200 100"]], "children": [], "meta": {}}
            ],
            "defaults": {}
        });
        let mut tree = Tree::read(&input).unwrap();
        tree.relayout().unwrap();
        assert_eq!(
            tree.layouts
                .iter()
                .find(|l| l.node == 4)
                .unwrap()
                .rect
                .array(),
            [100., 75., 200., 100.]
        );
        assert_eq!(
            tree.layouts
                .iter()
                .find(|l| l.node == 5)
                .unwrap()
                .rect
                .array(),
            [-6., 105., 200., 100.]
        );
    }

    #[test]
    fn tab_control_view_margin_insets_viewport_and_cross_axis_child_origin() {
        let input = json!({
            "root": 1,
            "nodes": [
                {"id": 1, "kind": "Container", "attrs": [["windowRect", "0 0 800 600"]], "children": [2, 3], "meta": {}},
                {"id": 2, "kind": "TabControl", "attrs": [["name", "itemSubCatTab"], ["windowRect", "315 -4 728 38"], ["viewMargin", "0 -12 0 5"], ["scrollType", "horizon"], ["tabGap", "0"], ["scrollButtonSize", "18 18"], ["hideScrollAtNoScrollableArea", "true"], ["forceScrollVisible", "true"]], "children": [4], "meta": {}},
                {"id": 3, "kind": "TabControl", "attrs": [["name", "itemCatTab"], ["windowRect", "233 -1 298 578"], ["viewMargin", "-14 0 14 0"], ["scrollType", "vertical"], ["viewAlign", "vtop"], ["tabGap", "0"], ["scrollButtonSize", "21 70"], ["hideScrollAtNoScrollableArea", "true"], ["forceScrollVisible", "false"]], "children": [5], "meta": {}},
                {"id": 4, "kind": "TextButton", "attrs": [["windowRect", "0 0 64 21"]], "children": [], "meta": {}},
                {"id": 5, "kind": "Button", "attrs": [["windowRect", "0 0 61 58"]], "children": [], "meta": {}}
            ],
            "defaults": {}
        });
        let mut tree = Tree::read(&input).unwrap();
        tree.relayout().unwrap();
        let tab_child = tree.layouts.iter().find(|l| l.node == 4).unwrap();
        assert_eq!(tab_child.rect.array(), [315., 8., 64., 21.]);
        let tab_view = tree.arrangements.get(&2).unwrap().view.unwrap();
        assert_eq!(tab_view.array(), [315., 8., 413., 35.]);
        let cat_child = tree.layouts.iter().find(|l| l.node == 5).unwrap();
        assert_eq!(cat_child.rect.array(), [247., -1., 61., 58.]);
        let cat_view = tree.arrangements.get(&3).unwrap().view.unwrap();
        assert_eq!(cat_view.array(), [247., -1., 65., 579.]);

        for tab in [2, 3] {
            tree.nodes
                .get_mut(&tab)
                .unwrap()
                .attrs
                .insert("autoAlign".into(), "true".into());
        }
        tree.relayout().unwrap();
        // itemSubCatTab has no explicit viewAlign -> autoAlign centers horizontally.
        assert_eq!(
            tree.layouts
                .iter()
                .find(|l| l.node == 4)
                .unwrap()
                .rect
                .array(),
            [489., 8., 64., 21.]
        );
        // itemCatTab explicitly sets viewAlign="vtop" -> stays top-aligned even with autoAlign="true".
        assert_eq!(
            tree.layouts
                .iter()
                .find(|l| l.node == 5)
                .unwrap()
                .rect
                .array(),
            [247., -1., 61., 58.]
        );
        // Removing viewAlign="vtop" lets autoAlign center vertically.
        tree.nodes.get_mut(&3).unwrap().attrs.remove("viewAlign");
        tree.relayout().unwrap();
        assert_eq!(
            tree.layouts
                .iter()
                .find(|l| l.node == 5)
                .unwrap()
                .rect
                .array(),
            [247., 259., 61., 58.]
        );
    }

    #[test]
    fn hover_menu_keeps_300ms_grace_window_after_pointer_leaves() {
        let mut world = World::new();
        let source = json!({
            "root": 1,
            "defaults": {},
            "nodes": [
                {"id": 1, "kind": "Container", "attrs": [["windowRect", "0 0 800 600"]], "children": [2], "meta": {}},
                {"id": 2, "kind": "MenuButton", "attrs": [["name", "single"], ["windowRect", "10 560 90 590"], ["menuName", "singleMenu"], ["menuLeftTop", "0 -140"], ["foldType", "mouseOn"], ["nativeMenuTrigger", "true"]], "children": [3], "meta": {}},
                {"id": 3, "kind": "Window", "attrs": [["name", "singleMenu"], ["windowRect", "0 0 110 130"]], "children": [], "meta": {}}
            ]
        });
        let handle = create(&mut world, &source.to_string()).unwrap();
        let e = entity(&world, handle).unwrap();
        world.get_mut::<Tree>(e).unwrap().frame_time = 1000.0;
        // Hover over MenuButton opens the menu.
        assert_eq!(menu(&mut world, handle, 0, 0, 50.0, 575.0).unwrap()[0], 2);
        // Moving outside starts the 300ms grace timer; menu stays open at +0ms and +250ms.
        assert_eq!(menu(&mut world, handle, 0, 0, 300.0, 300.0).unwrap()[0], 2);
        world.get_mut::<Tree>(e).unwrap().frame_time = 1250.0;
        assert_eq!(menu(&mut world, handle, 4, 0, 0.0, 0.0).unwrap()[0], 2);
        // Re-entering the menu cancels the timer.
        assert_eq!(menu(&mut world, handle, 0, 0, 120.0, 460.0).unwrap()[0], 2);
        world.get_mut::<Tree>(e).unwrap().frame_time = 2000.0;
        assert_eq!(menu(&mut world, handle, 4, 0, 0.0, 0.0).unwrap()[0], 2);
        // Leaving again and reaching +300ms closes the menu.
        assert_eq!(menu(&mut world, handle, 0, 0, 300.0, 300.0).unwrap()[0], 2);
        world.get_mut::<Tree>(e).unwrap().frame_time = 2300.0;
        assert_eq!(menu(&mut world, handle, 4, 0, 0.0, 0.0).unwrap()[0], 0);
    }

    #[test]
    fn framed_list_uses_authored_rect_for_rows_and_clip() {
        let mut world = World::new();
        let source = json!({"root":1,"nodes":[
            {"id":1,"kind":"Panel","attrs":[["windowRect","0 0 800 600"]],"children":[2],"meta":{}},
            {"id":2,"kind":"List","attrs":[
                ["windowRect","0 175 24 235"],["frame","Panel"],["listGap","0"],["listMargin","0 0 0 0"]
            ],"children":[3,4,5,6],"meta":{
                "frame":{"texture":"frame04","caption":{"height":5},"bottom":{"height":5},
                         "left":{"width":5},"right":{"width":5}}
            }},
            {"id":3,"kind":"Label","attrs":[["windowSize","24 15"]],"children":[],"meta":{"displayText":"a"}},
            {"id":4,"kind":"Label","attrs":[["windowSize","24 15"]],"children":[],"meta":{"displayText":"b"}},
            {"id":5,"kind":"Label","attrs":[["windowSize","24 15"]],"children":[],"meta":{"displayText":"c"}},
            {"id":6,"kind":"Label","attrs":[["windowSize","24 15"]],"children":[],"meta":{"displayText":"d"}}
        ],"defaults":{}});
        let handle = create(&mut world, &source.to_string()).unwrap();
        let tree = get(&world, handle).unwrap();
        let list = tree.layouts.iter().find(|layout| layout.node == 2).unwrap();
        assert_eq!(list.rect.array(), [0., 175., 24., 60.]);
        // A framed List lays out its rows in the authored outer rectangle.
        assert_eq!(
            tree.nodes[&2].client(list.rect).array(),
            [0., 175., 24., 60.]
        );
        let rows: Vec<_> = (3..=6)
            .map(|id| {
                tree.layouts
                    .iter()
                    .find(|layout| layout.node == id)
                    .unwrap()
            })
            .collect();
        assert_eq!(
            rows.iter().map(|row| row.rect.array()).collect::<Vec<_>>(),
            [
                [0., 175., 24., 15.],
                [0., 190., 24., 15.],
                [0., 205., 24., 15.],
                [0., 220., 24., 15.],
            ]
        );
        let view = tree.arrangements[&2].view.unwrap();
        assert_eq!(view.array(), [0., 175., 24., 60.]);
        for row in &rows {
            let clip = row.clip.unwrap();
            assert!(clip.y <= row.rect.y && clip.y + clip.h >= row.rect.y + row.rect.h);
        }
    }

    #[test]
    fn zero_height_authored_anchor_centers_odd_multiline_text_by_floor_half() {
        let mut world = World::new();
        let source = json!({
            "root":1,"nodes":[
                {"id":1,"kind":"Container","attrs":[["windowRect","0 0 800 600"]],"children":[2],"meta":{}},
                {"id":2,"kind":"Label","attrs":[
                    ["windowRect","10 20 10 20"],["autoSizing","true"],["multiLine","true"],
                    ["lineGap","1"],["literalText","false"],["text","AA|BBB"]
                ],"children":[],"meta":{
                    "layoutText":"AA|BBB","displayText":"AA|BBB",
                    "font":{"height":12,"advances":{"A":6,"B":6}},
                    "constraint":{"centerOnAuthoredRectY":true}
                }}
            ],"defaults":{}
        });
        let handle = create(&mut world, &source.to_string()).unwrap();
        let tree = get(&world, handle).unwrap();
        let label = tree.layouts.iter().find(|layout| layout.node == 2).unwrap();
        assert_eq!(label.rect.array(), [10., 8., 18., 25.]);
    }
}
