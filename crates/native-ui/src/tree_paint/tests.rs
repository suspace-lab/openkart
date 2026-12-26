use super::panels_and_captions::{bitmap_uv, default_bitmap_uv, notification_blink};
use super::primitives::image_board_tiles;
use super::text_wrap::{caption_band, origin};
use super::*;
use serde_json::json;

#[cfg(test)]
mod notice_blink_tests {
    use super::notification_blink;

    #[test]
    fn epoch_and_disabled_notification_reset_once_and_hover_keeps_priority() {
        let mut clock = [0; 4];
        assert_eq!(
            notification_blink(&mut clock, 0, 500, 1000, 1500., true, 1),
            0
        );
        assert_eq!(
            notification_blink(&mut clock, 0, 500, 1000, 1501., true, 1),
            1
        );
        assert_eq!(
            notification_blink(&mut clock, 0, 500, 1000, 1501., true, 1),
            1
        );
        assert_eq!(
            notification_blink(&mut clock, 2, 500, 1000, 1800., true, 1),
            2
        );
        assert_eq!(
            notification_blink(&mut clock, 0, 500, 2000, 2000., true, 1),
            0
        );
        assert_eq!(
            notification_blink(&mut clock, 0, 500, 2000, 2501., true, 1),
            1
        );
        assert_eq!(
            notification_blink(&mut clock, 0, 500, 2000, 2600., false, 1),
            0
        );
    }
}

#[cfg(test)]
mod retained_paint_tests {
    use super::*;
    const FRAME: [f64; 9] = [800., 600., 800., 600., 1., 0., 0., 0., 0.];

    #[test]
    fn dashboard_fill_paints_zero_half_full_with_authored_uv_and_barrier_clip() {
        let mut world = World::new();
        let sprite = |id, left, top, right, bottom| {
            json!({
                "id":id, "kind":"Panel", "attrs":[["windowRect", format!("{left} {top} {right} {bottom}")],
                    ["texture","gauge"],["uvRect","4 8 20 24"],["hudRetainedPaint","true"]],
                "meta":{"images":{"gauge":"gauge"},"imageSizes":{"gauge":[32,32]}}, "children":[]
            })
        };
        let mut mask = sprite(5, 0, 0, 12, 12);
        mask["kind"] = "Graduation".into();
        mask["attrs"]
            .as_array_mut()
            .unwrap()
            .push(json!(["hudDepthMask", "true"]));
        mask["meta"]["graduation"] = json!({"width":12,"height":12,"minDegree":0,
            "maxDegree":180,"minValue":0,"maxValue":1,"axisX":6,"axisY":6,
            "uv":{"left":0,"top":0,"right":1,"bottom":1}});
        let tree = json!({"root":1,"nodes":[
            {"id":1,"kind":"Container","attrs":[["windowRect","10 10 40 40"],["clipChildren","true"]],
             "meta":{},"children":[2,3,4,5]},
            sprite(2,0,0,16,16),
            {"id":3,"kind":"Play1SPanel","attrs":[["windowRect","12 6 32 26"]],"meta":{"owner":true},"children":[]},
            sprite(4,0,0,16,16),
            mask,
        ]});
        let id = crate::tree::create(&mut world, &tree.to_string()).unwrap();
        crate::tree::get_mut(&mut world, id)
            .unwrap()
            .paint
            .sources
            .insert(
                "gauge".into(),
                Source {
                    allocation: 1,
                    image: 7,
                    premultiplied: 0,
                    top_down: true,
                    w: 32.,
                    h: 32.,
                    x: 0.,
                    y: 0.,
                    iw: 32.,
                    ih: 32.,
                    color: [1.; 4],
                },
            );
        let mut scale = FRAME;
        scale[4] = 1.25;
        for fill in [0., 0.5, 1.] {
            let patch = json!({"nodes":[{"id":2,"attrsPatch":{
                "hudFillX":fill.to_string(), "hudFillY":fill.to_string(),
                "hudOffsetX":"2", "hudOpacity":"0.625"
            }}]});
            let layout = crate::tree::get_mut(&mut world, id).unwrap().layouts.as_ptr();
            crate::tree::patch(&mut world, id, &patch.to_string()).unwrap();
            assert_eq!(
                crate::tree::get_mut(&mut world, id).unwrap().layouts.as_ptr(),
                layout,
                "dashboard paint updates reuse the existing layout"
            );
            let frame = advance(&mut world, id, 0., &scale, &[0; 3], &[]).unwrap();
            assert_eq!(frame[2], 0., "authored sampling stays on resident images");
            let version = frame[1] as u32;
            let panel = &paint_barriers(&world, id, version).unwrap()[0];
            assert_eq!([panel.node, panel.kind], [3, 0]);
            assert_eq!(panel.viewport, [27.5, 20., 25., 25.]);
            assert_eq!(panel.clip, [12.5, 12.5, 37.5, 37.5]);
            assert_eq!(panel.source_size, [20., 20.]);
            let before = snapshot(&world, id, version, 0).unwrap();
            let after = snapshot(&world, id, version, 1).unwrap();
            assert_eq!(
                after
                    .batches()
                    .iter()
                    .map(|batch| (batch.image, batch.depth, batch.bytes.len()))
                    .collect::<Vec<_>>(),
                [
                    (7, QuadDepth::Dashboard, 128),
                    (7, QuadDepth::DashboardMask, 128)
                ]
            );
            if fill == 0. {
                assert!(before.batches().is_empty());
                continue;
            }
            let bytes = &before.batches()[0].bytes;
            let word = |offset| f64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap());
            let uv = |offset| f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
            assert_eq!(
                [word(0), word(8), word(16), word(24)],
                [12., 26. - 16. * fill, 16. * fill, 16. * fill]
            );
            assert_eq!(
                [uv(80), uv(84), uv(88), uv(92)],
                [
                    0.125,
                    0.75 - 0.5 * fill as f32,
                    0.125 + 0.5 * fill as f32,
                    0.75
                ]
            );
            assert_eq!(uv(108), 0.625);
        }
    }

    #[test]
    fn overflowing_external_frame_converges_and_desktop_deduplicates_the_same_text() {
        let mut world = World::new();
        let mut nodes = vec![
            json!({"id":1,"kind":"Container","attrs":[["windowRect","fullscreen"]],"children":(2..=1026).collect::<Vec<_>>(),"meta":{}}),
        ];
        for id in 2..=1026 {
            nodes.push(json!({"id":id,"kind":"Label","attrs":[["windowRect","0 0 40 20"],["literalText","true"],["text","A"]],"children":[],
                "meta":{"displayText":"A","font":{"height":12,"advances":{"A":7}}}}));
        }
        let source = json!({"root":1,"nodes":nodes}).to_string();
        let tree = crate::tree::create(&mut world, &source).unwrap();
        let frame = |world: &mut World, id| advance(world, id, 1., &FRAME, &[0; 3], &[]).unwrap();
        assert_eq!(frame(&mut world, tree)[2], 1025.);
        let requests: Vec<Value> = serde_json::from_str(&requests(&world, tree).unwrap()).unwrap();
        let replies: Vec<_> = requests
            .iter()
            .map(|r| json!({"key":r["key"],"allocations":[7]}))
            .collect();
        let rows: Vec<_> = (0..1025).flat_map(|index| [index, 7, 0, 0, 128]).collect();
        resolve(
            &mut world,
            tree,
            &json!(replies).to_string(),
            &rows,
            &[0; 128],
        )
        .unwrap();
        let status = frame(&mut world, tree);
        assert_eq!(status[2], 0.);
        assert_eq!(get(&world, tree).unwrap().paint.cache.len(), 1024);
        let published = snapshot(&world, tree, status[1] as u32, 0).unwrap();
        assert_eq!(
            published
                .batches()
                .iter()
                .map(|b| b.bytes.len())
                .sum::<usize>(),
            1025 * 128
        );
        allocations(&mut world, tree, &[7]).unwrap();
        assert_eq!(frame(&mut world, tree)[2], 1025.);
        assert_eq!(published.batches()[0].image, 7);
        let desktop = create_desktop(&mut world, &source).unwrap();
        assert_eq!(frame(&mut world, desktop)[2], 1.);
    }

    #[test]
    fn desktop_replies_are_atomic_and_old_submissions_keep_their_image() {
        let mut world = World::new();
        let source = json!({"root":1,"nodes":[
            {"id":1,"kind":"Container","attrs":[["windowRect","fullscreen"]],"children":[2],"meta":{}},
            {"id":2,"kind":"Label","attrs":[["windowRect","0 0 100 60"],["literalText","true"],["text","A"]],"children":[],
                "meta":{"displayText":"A","font":{"height":12,"advances":{"A":7}}}}
        ]});
        let tree = create_desktop(&mut world, &source.to_string()).unwrap();
        let frame = |world: &mut World, epoch: f64| {
            let mut frame = FRAME;
            frame[8] = epoch;
            advance(world, tree, 1., &frame, &[0; 3], &[]).unwrap()
        };
        assert_eq!(frame(&mut world, 0.)[2], 1.);
        let req: Value = serde_json::from_str(&requests(&world, tree).unwrap()).unwrap();
        assert_eq!(req[0]["kind"], "textSource");
        let key = req[0]["key"].as_str().unwrap();
        let tile = crate::quads::encode_source_response(key, 7, [7, 12], [1.; 4]);
        for bad in [json!([]), json!([{"key":key}]), json!([tile, tile])] {
            assert!(resolve(&mut world, tree, &bad.to_string(), &[], &[]).is_err());
            assert!(leased_images(&world, tree).unwrap().is_empty());
        }
        resolve(&mut world, tree, &json!([tile]).to_string(), &[], &[]).unwrap();
        let first = frame(&mut world, 0.)[1] as u32;
        for _ in 0..100 {
            let revision = frame(&mut world, 0.)[1] as u32;
            discard(&mut world, tree, revision).unwrap();
        }
        assert_eq!(frame(&mut world, 1.)[2], 1.);
        assert!(leased_images(&world, tree).unwrap().contains(&7));
        assert_eq!(
            snapshot(&world, tree, first, 0).unwrap().batches()[0].image,
            7
        );
        finish(&mut world);
        assert!(leased_images(&world, tree).unwrap().is_empty());
    }

    #[test]
    fn fractional_desktop_draws_match_external_image_and_fill_encoders() {
        let mut paint = PaintState::default();
        let source = Source {
            allocation: 1,
            image: 7,
            premultiplied: 0,
            top_down: true,
            w: 32.,
            h: 32.,
            x: 0.,
            y: 0.,
            iw: 32.,
            ih: 32.,
            color: [1.; 4],
        };
        paint.sources.insert("icon".into(), source.clone());
        let style = "rgba(255, 0, 0, 0.5)";
        paint.sources.insert(
            format!("@solid:{}", crate::tree_paint::text_wrap::color(style)),
            Source {
                color: [1., 0., 0., 0.5],
                w: 1.,
                h: 1.,
                iw: 1.,
                ih: 1.,
                ..source
            },
        );
        let ctx = Context {
            observe_bitmap: false,
            matrix: [1.2, 0.1, -0.3, 0.9, -1.2, 3.],
            clip: Rect {
                x: 1.1,
                y: 2.2,
                w: 30.5,
                h: 24.5,
            },
            alpha: 0.75,
            animated: false,
            ratio: 1.,
            depth: QuadDepth::None,
        };
        let src = Rect {
            x: 20.,
            y: -1.,
            w: -24.,
            h: 30.,
        };
        let dest = Rect {
            x: 0.25,
            y: 3.,
            w: 13.75,
            h: -14.,
        };
        let mut out = vec![];
        paint.image("icon", src, dest, ctx, false, &mut out);
        paint.fill(style, dest, ctx, &mut out);
        let mut expected = Vec::new();
        for kind in ["image", "fill"] {
            let req = paint.requests.values().find(|v| v["kind"] == kind).unwrap();
            expected.extend(if kind == "image" {
                crate::quads::encode_image_request(req, 32., 32.).unwrap()
            } else {
                crate::quads::encode_fill_request(req).unwrap().unwrap()
            });
        }
        paint.requests.clear();
        paint.desktop = true;
        paint.image("icon", src, dest, ctx, false, &mut out);
        paint.fill(style, dest, ctx, &mut out);
        assert!(paint.requests.is_empty());
        assert_eq!(out[0].bytes, expected);
    }

    #[test]
    fn full_raster_cache_keeps_both_hits_and_new_responses_for_the_current_frame() {
        let mut world = World::new();
        let source = json!({"root":1,"nodes":[
            {"id":1,"kind":"Container","attrs":[["windowRect","fullscreen"]],"children":[2],"meta":{}},
            {"id":2,"kind":"Label","attrs":[["windowRect","0 0 100 60"],["multiLine","true"],
                ["literalText","true"],["text","A\nB\nC"]],"children":[],
                "meta":{"displayText":"A\nB\nC","font":{"height":12,"advances":{"A":7,"B":7,"C":7}}}}
        ]});
        let handle = crate::tree::create(&mut world, &source.to_string()).unwrap();
        let frame =
            |world: &mut World| advance(world, handle, 1., &FRAME, &[0; 3], &[]).unwrap()[2];
        assert_eq!(frame(&mut world), 3.);
        let rows: Vec<Value> = serde_json::from_str(&requests(&world, handle).unwrap()).unwrap();
        {
            // All cold entries sort after the three live raster keys.
            let cache = &mut get_mut(&mut world, handle).unwrap().paint.cache;
            cache.insert(rows[0]["key"].as_str().unwrap().into(), Arc::default());
            for i in 1..1024 {
                cache.insert(format!("~cold{i}"), Arc::default());
            }
        }
        assert_eq!(frame(&mut world), 2.);
        let replies = json!([{"key":rows[1]["key"]},{"key":rows[2]["key"]}]);
        resolve(&mut world, handle, &replies.to_string(), &[], &[]).unwrap();
        assert_eq!(frame(&mut world), 0.);
        assert_eq!(get(&world, handle).unwrap().paint.cache.len(), 1024);
    }

    #[test]
    fn authored_inventory_label_measures_and_draws_multiline_tooltip_text() {
        let mut world = World::new();
        let source = json!({"root":1,"nodes":[
            {"id":1,"kind":"Container","attrs":[["windowRect","fullscreen"]],"children":[2],"meta":{}},
            {"id":2,"kind":"Label","attrs":[["windowRect","0 0 241 300"],["enable","false"],
                ["vertAutoSizing","true"],["marginRect","3 23 0 -10"],["multiLine","true"],
                ["autoWrap","true"],["literalText","true"],["text","A\nB"]],"children":[],
                "meta":{"displayText":"A\nB","font":{"height":12,"advances":{"A":7,"B":7}}}}
        ]});
        let handle = crate::tree::create(&mut world, &source.to_string()).unwrap();
        advance(&mut world, handle, 1., &FRAME, &[0; 3], &[]).unwrap();
        let tree = crate::tree::get(&world, handle).unwrap();
        let tip = tree.layouts.iter().find(|layout| layout.node == 2).unwrap();
        assert_eq!(tip.rect.array(), [0., 0., 241., 61.]);
        let requests: Value = serde_json::from_str(&requests(&world, handle).unwrap()).unwrap();
        let rows = requests.as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().any(|row| row["args"][1] == json!(23.)));
        assert!(rows.iter().any(|row| row["args"][1] == json!(36.)));
    }

    // Synthetic Unicode glyphs (CJK ideographs and full-width punctuation) exercise
    // glyph-run splitting and measured advances; they are not asset text.
    #[test]
    fn multiline_label_uses_its_authored_gap_and_keeps_the_last_line_inside() {
        let mut world = World::new();
        for (gap, positions) in [("2", [0., 14., 28.]), ("3", [0., 15., 30.])] {
            let value = "甲\n乙\n丙";
            let source = json!({"root":1,"nodes":[
                {"id":1,"kind":"Container","attrs":[["windowRect","fullscreen"]],"children":[2],"meta":{}},
                {"id":2,"kind":"Label","attrs":[["windowRect","0 0 470 50"],["multiLine","true"],
                    ["autoWrap","true"],["lineGap",gap],["literalText","true"],["text",value]],"children":[],
                    "meta":{"displayText":value,"font":{"height":12,"advances":{"甲":10,"乙":10,"丙":10}}}}
            ]});
            let handle = crate::tree::create(&mut world, &source.to_string()).unwrap();
            advance(&mut world, handle, 1., &FRAME, &[0; 3], &[]).unwrap();
            let paint: Value = serde_json::from_str(&requests(&world, handle).unwrap()).unwrap();
            let rows: Vec<_> = paint
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    (
                        row["extra"]["text"].as_str().unwrap(),
                        row["args"][1].as_f64().unwrap(),
                    )
                })
                .collect();
            assert_eq!(
                rows,
                ["甲", "乙", "丙"]
                    .into_iter()
                    .zip(positions)
                    .collect::<Vec<_>>()
            );
            assert!(rows[2].1 + 12. <= 50.);
        }
    }

    #[test]
    fn color_label_wraps_visible_glyphs_and_restores_the_base_color() {
        let mut world = World::new();
        let value = "甲[color:255 244 55 55]乙丙[/color]。\n丁";
        let source = json!({"root":1,"nodes":[
            {"id":1,"kind":"Container","attrs":[["windowRect","fullscreen"]],"children":[2],"meta":{}},
            {"id":2,"kind":"ColorLabel","attrs":[["windowRect","0 0 27 80"],["marginRect","4 8 3 5"],
                ["multiLine","true"],["autoWrap","true"],["lineGap","2"],["literalText","true"],
                ["textColor","white"],["text",value]],"children":[],
                "meta":{"displayText":value,"font":{"height":12,"advances":{"甲":10,"乙":10,"丙":10,"。":10,"丁":10}}}}
        ]});
        let handle = crate::tree::create(&mut world, &source.to_string()).unwrap();
        advance(&mut world, handle, 1., &FRAME, &[0; 3], &[]).unwrap();
        let requests: Value = serde_json::from_str(&requests(&world, handle).unwrap()).unwrap();
        let mut runs: Vec<_> = requests
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["args"][1].as_f64().unwrap() as i32,
                    r["args"][0].as_f64().unwrap() as i32,
                    r["extra"]["text"].as_str().unwrap(),
                    r["extra"]["fill"].as_str().unwrap(),
                )
            })
            .collect();
        runs.sort();
        assert_eq!(
            runs,
            [
                (8, 4, "甲", "white"),
                (8, 14, "乙", "rgba(244,55,55,1)"),
                (22, 4, "丙", "rgba(244,55,55,1)"),
                (22, 14, "。", "white"),
                (36, 4, "丁", "white"),
            ]
        );
    }

    #[test]
    fn relative_hover_label_uses_the_owner_position_and_pointer_state() {
        let mut world = World::new();
        let source = json!({"root":1,"nodes":[
            {"id":1,"kind":"Container","attrs":[["windowRect","fullscreen"]],"children":[2,3],"meta":{}},
            {"id":2,"kind":"ImageButton","attrs":[["windowRect","60 480 90 510"]],"children":[],"meta":{}},
            {"id":3,"kind":"Label","attrs":[
                ["windowRect","0 0 34 17"],["nativeRelativeHoverLabel","true"],
                ["altRelativePos","-30 -60"],["paintLayer","overlay"],["enable","false"],["text","Help"]
            ],"children":[],"meta":{"hoverStateSource":2,"displayText":"Help",
                "font":{"height":12,"advances":{"H":8,"e":6,"l":4,"p":6}}}}
        ]});
        let handle = crate::tree::create(&mut world, &source.to_string()).unwrap();
        for (input, requests) in [
            ([0, 0, 0], 0.),
            ([2, 0, 0], 1.),
            ([2, 2, 0], 0.),
            ([0, 0, 0], 0.),
        ] {
            assert_eq!(
                advance(&mut world, handle, 1., &FRAME, &input, &[]).unwrap()[2],
                requests
            );
        }
        let tree = crate::tree::get(&world, handle).unwrap();
        let tooltip = tree.layouts.iter().find(|layout| layout.node == 3).unwrap();
        assert_eq!(tooltip.rect.array(), [30., 420., 34., 17.]);
        assert_eq!(tooltip.plane, 2);
    }

    #[test]
    fn hover_label_without_offset_uses_the_owner_and_measured_label_sizes() {
        let mut world = World::new();
        let source = json!({"root":1,"nodes":[
            {"id":1,"kind":"Container","attrs":[["windowRect","fullscreen"]],"children":[2,3,5,6,7],"meta":{}},
            {"id":2,"kind":"ImageButton","attrs":[["windowRect","60 480 90 510"]],"children":[],"meta":{}},
            {"id":3,"kind":"Label","attrs":[
                ["windowRect","0 0 16 17"],["nativeRelativeHoverLabel","true"],["paintLayer","overlay"]
            ],"children":[4],"meta":{"hoverStateSource":2,"displayText":"A"}},
            {"id":4,"kind":"Window","attrs":[["name","leg"],["windowSize","8 8"]],"children":[],"meta":{}},
            {"id":5,"kind":"Label","attrs":[
                ["windowRect","0 0 40 17"],["nativeRelativeHoverLabel","true"],["altRelativePos","0 0"]
            ],"children":[],"meta":{"hoverStateSource":2,"displayText":"Help"}},
            {"id":6,"kind":"GarageCard","attrs":[["windowRect","657 89 730 162"]],"children":[],"meta":{}},
            {"id":7,"kind":"Label","attrs":[
                ["windowRect","0 0 81 28"],["nativeRelativeHoverLabel","true"],["paintLayer","overlay"]
            ],"children":[8],"meta":{"hoverStateSource":6,"displayText":"EffectA"}},
            {"id":8,"kind":"Window","attrs":[["name","leg"],["windowSize","15 8"]],"children":[],"meta":{}}
        ]});
        let handle = crate::tree::create(&mut world, &source.to_string()).unwrap();
        advance(&mut world, handle, 1., &FRAME, &[2, 0, 0], &[]).unwrap();
        let tree = crate::tree::get(&world, handle).unwrap();
        let rect = |node| {
            tree.layouts
                .iter()
                .find(|layout| layout.node == node)
                .unwrap()
                .rect
                .array()
        };
        assert_eq!(rect(3), [75., 455., 16., 17.]);
        assert_eq!(rect(5), [55., 463., 40., 17.]);
        assert_eq!(rect(7), [638., 53., 81., 28.]);
    }

    #[test]
    fn hover_bubble_places_its_bottom_right_at_the_button_top_center() {
        let mut world = World::new();
        let source = json!({"root":1,"nodes":[
            {"id":1,"kind":"Container","attrs":[["windowRect","fullscreen"]],"children":[2,3],"meta":{}},
            {"id":2,"kind":"Button","attrs":[["windowRect","70 80 126 136"]],"children":[],"meta":{}},
            {"id":3,"kind":"ToolTipWindow","attrs":[
                ["windowRect","0 0 36 20"],["regPos","right"],["nativeRelativeHoverLabel","true"],
                ["paintLayer","overlay"],["enable","false"]
            ],"children":[],"meta":{"hoverStateSource":2,"displayText":"Theme"}}
        ]});
        let handle = crate::tree::create(&mut world, &source.to_string()).unwrap();
        advance(&mut world, handle, 1., &FRAME, &[2, 0, 0], &[]).unwrap();
        let tree = crate::tree::get(&world, handle).unwrap();
        let tip = tree.layouts.iter().find(|layout| layout.node == 3).unwrap();
        assert_eq!(tip.rect.array(), [62., 60., 36., 20.]);
        assert_eq!(tree.tooltip_target, 2);
        advance(&mut world, handle, 2., &FRAME, &[2, 2, 0], &[]).unwrap();
        assert_eq!(crate::tree::get(&world, handle).unwrap().tooltip_target, 0);
    }

    #[test]
    fn hover_label_tracks_enablement_of_the_owner_and_ancestors() {
        let mut world = World::new();
        let source = json!({"root":1,"nodes":[
            {"id":1,"kind":"Container","attrs":[["windowRect","fullscreen"]],"children":[2,4],"meta":{}},
            {"id":2,"kind":"Container","attrs":[["windowRect","0 0 100 100"],["enable","false"]],"children":[3],"meta":{}},
            {"id":3,"kind":"TextButton","attrs":[["windowRect","10 10 50 35"],["forceTooltip","true"]],"children":[],"meta":{}},
            {"id":4,"kind":"Label","attrs":[["windowRect","0 0 34 17"],["nativeRelativeHoverLabel","true"]],
             "children":[],"meta":{"hoverStateSource":3,"displayText":"Help"}}
        ]});
        let handle = crate::tree::create(&mut world, &source.to_string()).unwrap();
        for (patch, visible) in [
            (json!({}), false),
            (
                json!({"nodes":[{"id":2,"attrsPatch":{"enable":"true"}}]}),
                true,
            ),
            (
                json!({"nodes":[{"id":3,"attrsPatch":{"enable":"false"}}]}),
                false,
            ),
            (
                json!({"nodes":[{"id":3,"attrsPatch":{"enable":"true"}}]}),
                true,
            ),
        ] {
            if patch.get("nodes").is_some() {
                crate::tree::patch(&mut world, handle, &patch.to_string()).unwrap();
            }
            advance(&mut world, handle, 1., &FRAME, &[3, 0, 0], &[]).unwrap();
            let tree = crate::tree::get(&world, handle).unwrap();
            assert_eq!(tree.layouts.iter().any(|layout| layout.node == 4), visible);
        }
    }

    #[test]
    fn passive_tooltip_uses_the_clipped_pointer_and_respects_active_controls() {
        let mut world = World::new();
        let source = json!({"root":1,"nodes":[
            {"id":1,"kind":"Container","attrs":[["windowRect","fullscreen"]],"children":[2,4,5],"meta":{}},
            {"id":2,"kind":"Container","attrs":[["windowRect","10 10 90 85"],["clipChildren","true"]],"children":[3],"meta":{}},
            {"id":3,"kind":"Panel","attrs":[["windowRect","0 0 100 100"]],"children":[],"meta":{}},
            {"id":4,"kind":"Label","attrs":[["windowRect","0 0 34 17"],["nativeRelativeHoverLabel","true"]],
             "children":[6],"meta":{"hoverStateSource":3,"displayText":"Help"}},
            {"id":5,"kind":"Button","attrs":[["windowRect","20 20 45 45"]],"children":[],"meta":{}},
            {"id":6,"kind":"Label","attrs":[["windowSize","16 16"]],"children":[],
             "meta":{"displayText":"Leg","font":{"height":12,"advances":{"L":6,"e":6,"g":6}}}}
        ]});
        let handle = crate::tree::create(&mut world, &source.to_string()).unwrap();
        for (point, input, expected) in [
            ([30., 30.], [0, 0, 0], 3),
            ([95., 30.], [0, 0, 0], 0),
            ([30., 30.], [5, 0, 0], 5),
            ([30., 30.], [0, 5, 0], 0),
        ] {
            let mut frame = FRAME.to_vec();
            frame.push(0.);
            frame.extend(point);
            let paint = advance(&mut world, handle, 1., &frame, &input, &[]).unwrap();
            assert_eq!(
                crate::tree::get(&world, handle).unwrap().tooltip_target,
                expected
            );
            assert_eq!(paint[2], f64::from(expected == 3));
        }
    }

    #[test]
    fn tooltip_waits_for_a_pointer_sample_in_the_active_window() {
        let mut world = World::new();
        let source = json!({"root":1,"nodes":[
            {"id":1,"kind":"Container","attrs":[["windowRect","fullscreen"],
             ["nativeTooltipNeedsPointer","true"]],"children":[2,3],"meta":{}},
            {"id":2,"kind":"Button","attrs":[["windowRect","10 20 50 45"]],"children":[],"meta":{}},
            {"id":3,"kind":"Label","attrs":[["windowRect","0 0 34 17"],
             ["nativeRelativeHoverLabel","true"]],"children":[],"meta":{"hoverStateSource":2}}
        ]});
        let handle = crate::tree::create(&mut world, &source.to_string()).unwrap();
        let mut pointer_frame = FRAME.to_vec();
        pointer_frame.extend([0., 25., 28.]);
        for (time, frame, expected) in [
            (1., FRAME.as_slice(), 0),
            (2., pointer_frame.as_slice(), 2),
            (3., FRAME.as_slice(), 0),
        ] {
            advance(&mut world, handle, time, frame, &[2, 0, 0], &[]).unwrap();
            assert_eq!(
                crate::tree::get(&world, handle).unwrap().tooltip_target,
                expected
            );
        }
    }

    #[test]
    fn atlas_button_keeps_hover_and_selection_independent() {
        let mut node = Node::parse(&json!({"id":1,"kind":"Button","attrs":[
            ["focusedUv","0 0 76 68"],["ordinaryUv","76 0 152 68"],
            ["selectedFocusedUv","152 0 228 68"],["selectedUv","228 0 304 68"],
            ["disabledUv","0 0 76 68"]
        ],"children":[],"meta":{}}))
        .unwrap();
        assert_eq!(bitmap_uv(&node, false), Some("76 0 152 68"));
        assert_eq!(bitmap_uv(&node, true), Some("0 0 76 68"));
        node.attrs.insert("selected".into(), "true".into());
        assert_eq!(bitmap_uv(&node, false), Some("228 0 304 68"));
        assert_eq!(bitmap_uv(&node, true), Some("152 0 228 68"));
        node.attrs.insert("enable".into(), "false".into());
        assert_eq!(bitmap_uv(&node, true), Some("0 0 76 68"));
        node.attrs.remove("disabledUv");
        assert_eq!(bitmap_uv(&node, false), Some("76 0 152 68"));
    }

    #[test]
    fn original_focus_card_uses_disable_uv_when_disabled() {
        let mut node = Node::parse(&json!({"id":1,"kind":"FocusCard","attrs":[
            ["focusedUv","34 0 72 34"],["ordinaryUv","34 0 72 34"],
            ["disableUv","106 0 144 34"],["enable","false"]
        ],"children":[],"meta":{}}))
        .unwrap();
        assert_eq!(bitmap_uv(&node, false), Some("106 0 144 34"));
        assert_eq!(bitmap_uv(&node, true), Some("106 0 144 34"));
        node.attrs.insert("enable".into(), "true".into());
        assert_eq!(bitmap_uv(&node, false), Some("34 0 72 34"));
    }

    #[test]
    fn two_cell_garage_card_keeps_equipped_bitmap_when_the_pointer_leaves() {
        let mut world = World::new();
        let source = json!({"root":1,"nodes":[{
            "id":1,"kind":"GarageCard","attrs":[
                ["windowRect","0 0 126 174"],["texture","normal"],["selectedTexture","equipped"]
            ],"children":[],"meta":{"button":true,"hit":1,
                "images":{"normal":"normal","equipped":"equipped"},
                "imageSizes":{"normal":[252,174],"equipped":[252,174]}}
        }]});
        let handle = crate::tree::create(&mut world, &source.to_string()).unwrap();
        for (selected, hover, texture, image, u) in [
            (None, 0, "normal", 1, [0.5, 1.]),
            (None, 1, "normal", 1, [0., 0.5]),
            (Some(true), 1, "equipped", 2, [0., 0.5]),
            (None, 0, "equipped", 2, [0., 0.5]),
            (Some(false), 0, "normal", 1, [0.5, 1.]),
        ] {
            if let Some(selected) = selected {
                let patch =
                    json!({"nodes":[{"id":1,"attrsPatch":{"selected":selected.to_string()}}]});
                crate::tree::patch(&mut world, handle, &patch.to_string()).unwrap();
            }
            let paint = draw_focus_card(&mut world, handle, hover, &[(texture, image, [252, 174])]);
            assert_eq!(paint.batches().len(), 1);
            let batch = &paint.batches()[0];
            assert_eq!(batch.image, image);
            let vertices = crate::quads::expand(&batch.bytes).unwrap();
            assert_eq!([vertices[2], vertices[14]], u);
        }
    }

    fn draw_focus_card(
        world: &mut World,
        handle: u32,
        hover: u32,
        textures: &[(&str, u32, [u32; 2])],
    ) -> PaintSegment {
        let input = [hover, 0, 0];
        let mut frame = advance(world, handle, 0., &FRAME, &input, &[]).unwrap();
        if frame[2] != 0. {
            let requests: Vec<Value> =
                serde_json::from_str(&requests(world, handle).unwrap()).unwrap();
            let response: Vec<_> = requests
                .iter()
                .map(|request| {
                    let key = request["source"].as_str().unwrap();
                    let &(_, image, [width, height]) = textures
                        .iter()
                        .find(|(texture, _, _)| *texture == key)
                        .unwrap();
                    json!({"key":key,"image":image,"width":width,"height":height,
                    "imageWidth":width,"imageHeight":height,"x":0,"y":0,"premultiplied":0})
                })
                .collect();
            resolve(world, handle, &json!(response).to_string(), &[], &[]).unwrap();
            frame = advance(world, handle, 0., &FRAME, &input, &[]).unwrap();
            assert_eq!(frame[2], 0.);
        }
        snapshot(world, handle, frame[1] as u32, 0).unwrap()
    }

    #[test]
    fn garage_card_focus_background_is_only_painted_behind_the_unselected_hover() {
        let mut world = World::new();
        let source = json!({"root":1,"nodes":[{
            "id":1,"kind":"GarageCard","attrs":[
                ["windowRect","40 50 363 167"],["texture","normal"],["selectedTexture","equipped"],
                ["focusedTexture","highlight"],["focuseWindowRect","-2 -2 325 119"],["useBackgroundFocusTex","true"]
            ],"children":[],"meta":{"button":true,"hit":1,
                "images":{"normal":"normal","equipped":"equipped","highlight":"highlight"},
                "imageSizes":{"normal":[323,117],"equipped":[323,117],"highlight":[327,121]}}
        }]});
        let handle = crate::tree::create(&mut world, &source.to_string()).unwrap();
        let textures = [
            ("normal", 1, [323, 117]),
            ("equipped", 2, [323, 117]),
            ("highlight", 3, [327, 121]),
        ];

        let normal = draw_focus_card(&mut world, handle, 0, &textures);
        assert_eq!(
            normal
                .batches()
                .iter()
                .map(|batch| batch.image)
                .collect::<Vec<_>>(),
            [1]
        );
        let hover = draw_focus_card(&mut world, handle, 1, &textures);
        assert_eq!(
            hover
                .batches()
                .iter()
                .map(|batch| batch.image)
                .collect::<Vec<_>>(),
            [3, 1]
        );
        let outline = crate::quads::expand(&hover.batches()[0].bytes).unwrap();
        assert_eq!(
            [outline[0], outline[1], outline[24], outline[25]],
            [38., 48., 365., 169.]
        );
        let selected = json!({"nodes":[{"id":1,"attrsPatch":{"selected":"true"}}]});
        crate::tree::patch(&mut world, handle, &selected.to_string()).unwrap();
        let equipped = draw_focus_card(&mut world, handle, 1, &textures);
        assert_eq!(
            equipped
                .batches()
                .iter()
                .map(|batch| batch.image)
                .collect::<Vec<_>>(),
            [2]
        );
    }

    #[test]
    fn modern_rider_card_uses_its_state_texture_then_the_ordinary_fallback() {
        let mut world = World::new();
        let source = json!({"root":1,"nodes":[{
            "id":1,"kind":"RiderCard","attrs":[["windowRect","0 0 251 313"],["autoMultiTexture","slot_"]],
            "children":[],"meta":{"button":true,"hit":1,
                "images":{"slot_1":"over","slot_2":"ordinary"},
                "imageSizes":{"slot_1":[251,313],"slot_2":[251,313]}}
        }]});
        let handle = crate::tree::create(&mut world, &source.to_string()).unwrap();
        let textures = [("over", 1, [251, 313]), ("ordinary", 2, [251, 313])];
        for (hover, expected) in [(0, 2), (1, 1), (0, 2)] {
            let paint = draw_focus_card(&mut world, handle, hover, &textures);
            assert_eq!(paint.batches().len(), 1);
            assert_eq!(paint.batches()[0].image, expected);
        }
        let disabled = json!({"nodes":[{"id":1,"attrsPatch":{"enable":"false"}}]});
        crate::tree::patch(&mut world, handle, &disabled.to_string()).unwrap();
        let paint = draw_focus_card(&mut world, handle, 1, &textures);
        assert_eq!(paint.batches().len(), 1);
        assert_eq!(paint.batches()[0].image, 2);
    }

    #[test]
    fn original_rider_card_selects_one_cell_from_the_room_atlas() {
        let mut card =
            Node::parse(&json!({"id":1,"kind":"RiderCard","attrs":[],"children":[],"meta":{}}))
                .unwrap();
        let card_rect = Rect {
            x: 0.,
            y: 0.,
            w: 125.,
            h: 214.,
        };
        assert_eq!(
            default_bitmap_uv(&card, false, false, card_rect, 250., 214.),
            [125., 0., 250., 214.]
        );
        assert_eq!(
            default_bitmap_uv(&card, true, false, card_rect, 250., 214.),
            [0., 0., 125., 214.]
        );
        card.attrs.insert("enable".into(), "false".into());
        assert_eq!(
            default_bitmap_uv(&card, true, false, card_rect, 250., 214.),
            [0., 0., 125., 214.]
        );
    }

    #[test]
    fn garage_card_press_uses_selected_focus_without_committing_selection() {
        let mut card =
            Node::parse(&json!({"id":1,"kind":"GarageCard","attrs":[],"children":[],"meta":{}}))
                .unwrap();
        let rect = Rect {
            x: 0.,
            y: 0.,
            w: 73.,
            h: 73.,
        };
        let state =
            |card: &Node, hover, press| default_bitmap_uv(card, hover, press, rect, 292., 73.)[0];
        assert_eq!(state(&card, false, false), 73.);
        assert_eq!(state(&card, true, false), 0.);
        assert_eq!(state(&card, true, true), 146.);
        assert_eq!(state(&card, true, false), 0.);
        card.attrs.insert("selected".into(), "true".into());
        assert_eq!(state(&card, true, false), 146.);
        assert_eq!(state(&card, false, false), 219.);
        card.attrs.insert("enable".into(), "false".into());
        assert_eq!(state(&card, true, true), 0.);
    }

    #[test]
    fn caption_centers_in_the_native_frame_band_or_authored_rect() {
        let mut node =
            Node::parse(&json!({"id":1,"kind":"CaptionWindow","attrs":[],"children":[],"meta":{}}))
                .unwrap();
        let frame = json!({"left":{"width":8},"right":{"width":6},"caption":{"height":51}});
        let outer = Rect {
            x: 100.,
            y: 30.,
            w: 180.,
            h: 100.,
        };
        let band = caption_band(
            &node,
            crate::tree_source::FrameSource::from_wire(&frame).as_ref(),
            outer,
            2.,
            21.,
            4.,
        )
        .unwrap();
        assert_eq!(band.array(), [108., 52., 166., 26.]);
        assert_eq!(origin(band, 24., 14., "center"), (179., 58.));
        node.attrs.insert("captionRect".into(), "4 8 150 34".into());
        let band = caption_band(
            &node,
            crate::tree_source::FrameSource::from_wire(&frame).as_ref(),
            outer,
            2.,
            21.,
            4.,
        )
        .unwrap();
        assert_eq!(band.array(), [104., 39., 146., 26.]);
        assert_eq!(origin(band, 24., 14., "right;vcenter"), (226., 45.));
    }

    #[test]
    fn image_board_button_selects_state_before_drawing_both_tiles() {
        let mut world = World::new();
        let tree = json!({"root":1,"nodes":[{
            "id":1,"kind":"ImageBoardButton","attrs":[
                ["leftTopWH","5 0 748 42"],["autoLoadImageBoard","roomSlot_"]
            ],"children":[],"meta":{"button":true,"hit":1,
                "images":{"roomSlot_1":"normal","roomSlot_2":"hover"}}
        }]});
        let handle = crate::tree::create(&mut world, &tree.to_string()).unwrap();
        for (input, name, image) in [([0, 0, 0], "normal", 1), ([1, 0, 0], "hover", 2)] {
            crate::tree::get_mut(&mut world, handle)
                .unwrap()
                .paint
                .sources
                .insert(
                    name.into(),
                    Source {
                        allocation: image,
                        image,
                        premultiplied: 0,
                        top_down: true,
                        w: 748.,
                        h: 42.,
                        x: 0.,
                        y: 0.,
                        iw: 748.,
                        ih: 42.,
                        color: [1.; 4],
                    },
                );
            let version = advance(&mut world, handle, 0., &FRAME, &input, &[]).unwrap()[1] as u32;
            let segment = snapshot(&world, handle, version, 0).unwrap();
            assert_eq!(segment.batches().len(), 1);
            assert_eq!(segment.batches()[0].image, image);
            assert_eq!(segment.batches()[0].bytes.len(), 2 * crate::quads::STRIDE);
        }
    }

    #[test]
    fn board_uses_natural_tile_extent_and_shrinks_each_tile_when_authored() {
        let bounds = Rect {
            x: 25.,
            y: 35.,
            w: 256.,
            h: 128.,
        };
        let natural = image_board_tiles(768, 640, bounds, false).collect::<Vec<_>>();
        assert_eq!(natural.len(), 4);
        assert_eq!(natural[0].1.array(), [25., 35., 512., 512.]);
        assert_eq!(natural[3].0.array(), [512., 512., 256., 128.]);
        assert_eq!(natural[3].1.array(), [537., 547., 256., 128.]);
        let adapted = image_board_tiles(768, 640, bounds, true).collect::<Vec<_>>();
        assert_eq!(adapted[0].1.array(), [25., 35., 256., 128.]);
        assert_eq!(adapted[1].1.array(), [537., 35., 256., 128.]);
        assert_eq!(adapted[3].1, natural[3].1);
    }

    #[test]
    fn image_button_places_state_bitmap_independently_of_hit_box() {
        let mut world = World::new();
        for (use_original, enabled, expected, image) in [
            ("true", "true", [74., 42., 248., 62.], 1),
            ("false", "false", [100., 40., 196., 66.], 4),
        ] {
            let input = json!({"root":1,"nodes":[{
                "id":1,"kind":"Panel","attrs":[["windowRect","0 0 800 600"]],"children":[2],"meta":{}
            },{
                "id":2,"kind":"ImageButton","attrs":[
                    ["windowRect","100 40 296 106"],["autoLoadImage","option_"],
                    ["useOrgImageRect",use_original],["enable",enabled]
                ],"children":[],"meta":{"button":true,"hit":u8::from(enabled == "true"),
                    "images":{"option_1":"normal","option_4":"disabled"},
                    "imageSizes":{"option_1":[248,62],"option_4":[248,62]}}
            }]});
            let handle = crate::tree::create(&mut world, &input.to_string()).unwrap();
            let token = if image == 1 { "normal" } else { "disabled" };
            crate::tree::get_mut(&mut world, handle)
                .unwrap()
                .paint
                .sources
                .insert(
                    token.into(),
                    Source {
                        allocation: image,
                        image,
                        premultiplied: 0,
                        top_down: true,
                        w: 248.,
                        h: 62.,
                        x: 0.,
                        y: 0.,
                        iw: 248.,
                        ih: 62.,
                        color: [1.; 4],
                    },
                );
            let version = advance(&mut world, handle, 0., &FRAME, &[0; 3], &[]).unwrap()[1] as u32;
            if use_original == "true" {
                let snap = snapshot(&world, handle, version, 0).unwrap();
                let batch = &snap.batches()[0];
                assert_eq!(batch.image, image);
                let rect: [f64; 4] = std::array::from_fn(|index| {
                    f64::from_le_bytes(batch.bytes[index * 8..(index + 1) * 8].try_into().unwrap())
                });
                assert_eq!(rect, expected);
            } else {
                let rows: Value = serde_json::from_str(&requests(&world, handle).unwrap()).unwrap();
                assert_eq!(rows[0]["source"], "disabled");
                assert_eq!(
                    &rows[0]["args"].as_array().unwrap()[4..],
                    &json!(expected).as_array().unwrap()[..]
                );
            }
            assert_eq!(crate::tree::hit(&world, handle, 90., 60., 1).unwrap(), 0);
            assert_eq!(
                crate::tree::hit(&world, handle, 101., 60., 1).unwrap(),
                if image == 1 { 2 } else { 0 }
            );
        }
    }

    #[test]
    fn themed_button_raster_request_uses_state_font_width_and_both_colors() {
        let mut world = World::new();
        let mut button = json!({"id":1,"kind":"TextButton","attrs":[
            ["windowRect","0 0 200 50"],
            ["textRender","default"],["textColor","white"],["textColor2","black"],
            ["overTextColor","255 0 80 150"],["overTextColor2","255 3 139 237"],
            ["clickedTextColor","255 53 97 128"],["disabledTextColor","255 90 90 90"]
        ],"children":[],"dialect":{"themedTextButton":true},"meta":{
            "button":true,"displayText":"A","fontName":"bold12","font":{"height":10,"advances":{"A":8}},
            "stateFonts":[null,{"name":"outline20","metrics":{"height":26,"advances":{"A":20}}}]
        }});
        let request = |world: &mut World, button: &Value, interaction: &[u32]| {
            let tree = crate::tree::create(world, &json!({"root":1,"nodes":[button]}).to_string())
                .unwrap();
            advance(world, tree, 0., &FRAME, interaction, &[]).unwrap();
            let rows: Value = serde_json::from_str(&requests(world, tree).unwrap()).unwrap();
            rows[0].clone()
        };
        let normal = request(&mut world, &button, &[0, 0, 0]);
        assert_eq!(normal["extra"]["font"], "bold12");
        assert_eq!(normal["args"], json!([96., 20., 8.]));
        let over = request(&mut world, &button, &[1, 0, 0]);
        assert_eq!(over["extra"]["font"], "outline20");
        assert_eq!(over["args"], json!([90., 12., 20.]));
        assert_eq!(over["extra"]["fill"], "rgba(0,80,150,1)");
        assert_eq!(over["extra"]["outline"], "rgba(3,139,237,1)");
        let pressed = request(&mut world, &button, &[1, 1, 0]);
        assert_eq!(pressed["extra"]["fill"], "rgba(53,97,128,1)");
        button["attrs"]
            .as_array_mut()
            .unwrap()
            .push(json!(["enable", "false"]));
        let disabled = request(&mut world, &button, &[0, 0, 0]);
        assert_eq!(disabled["extra"]["fill"], "rgba(90,90,90,1)");
        button["kind"] = "ImageButton".into();
        button["attrs"]
            .as_array_mut()
            .unwrap()
            .retain(|attr| attr[0] != "disabledTextColor");
        let disabled = request(&mut world, &button, &[0, 0, 0]);
        assert_eq!(disabled["extra"]["fill"], "black");
    }

    fn tree(world: &mut World, clocked: bool) -> u32 {
        let mut child = json!({"id":2,"kind":"Panel","attrs":[["windowRect","5 5 45 45"]],"children":[],"meta":{"owner":true}});
        if clocked {
            child["attrs"] = json!([
                ["windowRect", "5 5 45 45"],
                ["nativeNoticeBlink", "500"],
                ["nativeNoticeBlinkEnabled", "true"]
            ]);
            child["meta"] = json!({});
        }
        let source = json!({"root":1,"defaults":{},"nodes":[
            {"id":1,"kind":"Panel","attrs":[["windowRect","0 0 800 600"]],"children":[2],"meta":{}},
            child
        ]});
        crate::tree::create(world, &source.to_string()).unwrap()
    }

    #[test]
    fn unchanged_frames_share_work_but_keep_distinct_submission_lifetimes() {
        let mut world = World::new();
        let id = tree(&mut world, false);
        let first = advance(&mut world, id, 0., &FRAME, &[0; 3], &[]).unwrap()[1] as u32;
        let second = advance(&mut world, id, 17., &FRAME, &[0; 3], &[]).unwrap()[1] as u32;
        assert_ne!(first, second);
        let before = snapshot(&world, id, first, 0).unwrap();
        let stable = snapshot(&world, id, second, 0).unwrap();
        assert!(Arc::ptr_eq(&before.snapshot, &stable.snapshot));
        assert_eq!(
            stable
                .snapshot
                .barriers
                .iter()
                .map(|b| (b.node, b.kind))
                .collect::<Vec<_>>(),
            [(2, 0)]
        );
        let changed = advance(&mut world, id, 32., &FRAME, &[2, 0, 0], &[]).unwrap()[1] as u32;
        assert!(!Arc::ptr_eq(
            &snapshot(&world, id, changed, 0).unwrap().snapshot,
            &before.snapshot
        ));
        assert!(Arc::ptr_eq(
            &snapshot(&world, id, first, 0).unwrap().snapshot,
            &before.snapshot
        ));
        finish(&mut world);
        assert!(crate::tree::get(&world, id)
            .unwrap()
            .paint
            .snapshots
            .is_empty());
    }

    #[test]
    fn enabled_clocked_controls_are_rebuilt_even_without_input_or_layout_changes() {
        let mut world = World::new();
        let id = tree(&mut world, true);
        let first = advance(&mut world, id, 0., &FRAME, &[0; 3], &[]).unwrap()[1] as u32;
        let second = advance(&mut world, id, 650., &FRAME, &[0; 3], &[]).unwrap()[1] as u32;
        assert!(!Arc::ptr_eq(
            &snapshot(&world, id, first, 0).unwrap().snapshot,
            &snapshot(&world, id, second, 0).unwrap().snapshot
        ));
        assert_eq!(
            crate::tree::get(&world, id).unwrap().paint.notice_blink[&2][1],
            1
        );
    }

    #[test]
    fn scroll_arrows_share_a_phase_and_highlight_only_available_directions() {
        let mut world = World::new();
        let arrow = |id, can_scroll| {
            json!({
                "id":id,"kind":"TextButton","attrs":[
                    ["windowRect","0 0 15 80"],["scrollArrowBlink","250"],["scrollArrowCanAdvance",can_scroll],
                    ["text","A"],["textColor","white"],["altTextColor","yellow"]
                ],"children":[],"meta":{"scrollOwner":1,"button":true,"displayText":"A",
                    "font":{"height":12,"advances":{"A":8}}}
            })
        };
        let source = json!({"root":1,"defaults":{"buttonText":{}},"nodes":[
            {"id":1,"kind":"Container","attrs":[["windowRect","fullscreen"]],"children":[2,3],"meta":{}},
            arrow(2,"false"),arrow(3,"true")
        ]});
        let handle = crate::tree::create(&mut world, &source.to_string()).unwrap();
        for (time, expected) in [
            (249., (0, false)),
            (250., (250, true)),
            (1000., (1000, false)),
            (1250., (1250, true)),
        ] {
            advance(&mut world, handle, time, &FRAME, &[0; 3], &[]).unwrap();
            let tree = crate::tree::get(&world, handle).unwrap();
            assert_eq!(tree.paint.scroll_arrow_blink.len(), 1);
            assert_eq!(tree.paint.scroll_arrow_blink[&1], expected);
            let requests: serde_json::Value =
                serde_json::from_str(&requests(&world, handle).unwrap()).unwrap();
            let fills: Vec<_> = requests
                .as_array()
                .unwrap()
                .iter()
                .map(|request| request["extra"]["fill"].as_str().unwrap())
                .collect();
            assert_eq!(
                fills.iter().filter(|fill| **fill == "yellow").count(),
                usize::from(expected.1)
            );
        }
    }

    #[test]
    fn timed_panel_paints_one_native_atlas_glyph_and_can_return_to_an_earlier_tick() {
        let mut world = World::new();
        let scale = json!([{"time":0,"value":0},{"time":100,"value":1}]);
        let source = json!({"root":1,"nodes":[
            {"id":1,"kind":"ControlWindow","attrs":[["windowRect","fullscreen"],
                ["nativeControlStartMs","0"],["fadeInLength","100"],["showLength","3900"],
                ["fadeOutLength","300"]],"children":[2],"meta":{}},
            {"id":2,"kind":"TonCharPanel","attrs":[["windowRect","100 100 350 198"],
                ["texture","digits"],["color","255 255 255 255"],["text","0"],
                ["fontStr","3210"],["autoScroll","true"],["autoScrollTick","1000"]],
                "children":[],"meta":{
                    "image":[250,392],"images":{"digits":"atlas"},"imageSizes":{"digits":[250,392]},
                    "panelPhase":{"duration":100,"keys":[scale,scale]},
                    "character":{"right":250,"fontWidth":250,"fontHeight":98,
                        "rowWidth":250,"fontCharacters":"3210"}
                }
            },
        ]});
        let tree = crate::tree::create(&mut world, &source.to_string()).unwrap();
        let mut frame = |tick| {
            crate::tree::get_mut(&mut world, tree)
                .unwrap()
                .paint
                .sources
                .insert(
                    "atlas".into(),
                    Source {
                        allocation: 1,
                        image: 1,
                        premultiplied: 0,
                        top_down: true,
                        w: 250.,
                        h: 392.,
                        x: 0.,
                        y: 0.,
                        iw: 250.,
                        ih: 392.,
                        color: [1.; 4],
                    },
                );
            let version = advance(&mut world, tree, tick, &FRAME, &[0; 3], &[]).unwrap()[1] as u32;
            snapshot(&world, tree, version, 0)
                .unwrap()
                .batches()
                .iter()
                .flat_map(|batch| batch.bytes.iter().copied())
                .collect::<Vec<_>>()
        };
        let origin = frame(50.);
        let f64_at = |bytes: &[u8], offset| {
            f64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
        };
        let f32_at = |bytes: &[u8], offset| {
            f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
        };
        assert_eq!(origin.len(), crate::quads::STRIDE);
        assert_eq!(f64_at(&origin, 32), 0.5);
        assert_eq!(f64_at(&origin, 64), 112.5);
        assert_eq!(f32_at(&origin, 108), 0.5);
        assert_eq!(f32_at(&origin, 84), 0.);
        assert_eq!(f32_at(&frame(3250.), 84), 0.75);
        assert_eq!(f32_at(&frame(1250.), 84), 0.25);
        assert_eq!(frame(50.), origin);
        assert!(frame(4300.).is_empty());
    }

    #[test]
    fn animated_motion_reuses_steady_text_and_skips_fractional_image_raster() {
        let mut world = World::new();
        let make_tree = |scale_y: f64| {
            json!({"root":1,"nodes":[
                {"id":1,"kind":"Panel","attrs":[["windowRect","0 0 800 600"]],"children":[2],"meta":{}},
                {"id":2,"kind":"Panel","attrs":[["windowRect","10 20 110 70"],["texture","bg"]],
                    "children":[3],
                    "meta":{
                        "motion":{"offset":[0,0],"scale":{"x":1.0,"y":scale_y}},
                        "images":{"bg":"bg_tex"},
                        "imageSizes":{"bg":[100,50]}
                    }},
                {"id":3,"kind":"Label","attrs":[["windowRect","5 5 95 25"],["text","Menu"],["textRender","default"],["textColor","white"]],
                    "children":[],
                    "meta":{"displayText":"Menu","font":{"height":14,"advances":{"M":10,"e":8,"n":8,"u":8}}}}
            ]})
        };
        let id = crate::tree::create(&mut world, &make_tree(0.25).to_string()).unwrap();
        crate::tree::get_mut(&mut world, id)
            .unwrap()
            .paint
            .sources
            .insert(
                "bg_tex".into(),
                Source {
                    allocation: 1,
                    image: 1,
                    premultiplied: 0,
                    top_down: true,
                    w: 100.,
                    h: 50.,
                    x: 0.,
                    y: 0.,
                    iw: 100.,
                    ih: 50.,
                    color: [1.; 4],
                },
            );
        // Frame 1 (scale_y = 0.25): image uses direct GPU quad (no raster request),
        // text requests steady-state raster at [1,0,0,1,0,0] and (0,0).
        let state1 = advance(&mut world, id, 0., &FRAME, &[0; 3], &[]).unwrap();
        assert_eq!(
            state1[2], 1.,
            "first animated frame should request only the text line once"
        );
        let reqs: Value = serde_json::from_str(&requests(&mut world, id).unwrap()).unwrap();
        let req_list = reqs.as_array().unwrap();
        assert_eq!(req_list.len(), 1);
        assert_eq!(req_list[0]["kind"], "text");
        assert_eq!(req_list[0]["matrix"], json!([1., 0., 0., 1., 0., 0.]));
        assert_eq!(req_list[0]["args"][0], json!(0.));
        assert_eq!(req_list[0]["args"][1], json!(0.));
        let key = req_list[0]["key"].as_str().unwrap().to_owned();

        // Fulfill the text cache with a 1-quad batch at identity matrix.
        let mut quad = vec![0u8; crate::quads::STRIDE];
        for (slot, v) in quad[..80]
            .chunks_exact_mut(8)
            .zip([0.0f64, 0., 34., 14., 1., 0., 0., 1., 0., 0.])
        {
            slot.copy_from_slice(&v.to_le_bytes());
        }
        quad[108..112].copy_from_slice(&1.0f32.to_le_bytes());
        crate::tree::get_mut(&mut world, id)
            .unwrap()
            .paint
            .cache
            .insert(
                key,
                Arc::new(vec![Batch {
                    depth: QuadDepth::None,
                    image: 2,
                    premultiplied: 1,
                    bytes: quad,
                }]),
            );

        // Now frame 1 completes with zero pending requests.
        let state1_done = advance(&mut world, id, 0., &FRAME, &[0; 3], &[]).unwrap();
        assert_eq!(state1_done[2], 0.);

        // Frame 2 (scale_y = 0.63): zero new raster requests!
        crate::tree::get_mut(&mut world, id)
            .unwrap()
            .nodes
            .get_mut(&2)
            .unwrap()
            .motion
            .as_mut()
            .unwrap()
            .scale
            .as_mut()
            .unwrap()[1] = 0.63;
        crate::tree::get_mut(&mut world, id).unwrap().geometry_dirty = true;
        let state2 = advance(&mut world, id, 16., &FRAME, &[0; 3], &[]).unwrap();
        assert_eq!(
            state2[2], 0.,
            "subsequent animated frames must not trigger raster requests"
        );
        let snap = snapshot(&world, id, state2[1] as u32, 0).unwrap();
        let text_batch = snap.batches().iter().find(|b| b.image == 2).unwrap();
        let out_sy = f64::from_le_bytes(text_batch.bytes[56..64].try_into().unwrap());
        assert!(
            (out_sy - 0.63).abs() < 1e-9,
            "cached text quad should be re-projected by scale_y"
        );
    }

    #[test]
    fn use_alpha_fade_ramps_opacity_over_150ms_and_settles_to_reusable_cache() {
        let mut world = World::new();
        let make_menu = |visible: &str| {
            json!({
                "id": 2,
                "kind": "Panel",
                "attrs": [
                    ["windowRect", "0 0 100 50"],
                    ["texture", "card"],
                    ["useAlphaFade", "true"],
                    ["visible", visible]
                ],
                "children": [],
                "meta": {
                    "images": {"card": "card_img"},
                    "imageSizes": {"card": [100, 50]}
                }
            })
        };
        let initial = json!({
            "root": 1,
            "nodes": [
                {"id": 1, "kind": "Panel", "attrs": [["windowRect", "0 0 800 600"]], "children": [2], "meta": {}},
                make_menu("false")
            ],
            "defaults": {}
        });
        let id = crate::tree::create(&mut world, &initial.to_string()).unwrap();
        let show = json!({
            "root": 1,
            "nodes": [make_menu("true")]
        });
        crate::tree::patch(&mut world, id, &show.to_string()).unwrap();
        crate::tree::get_mut(&mut world, id)
            .unwrap()
            .paint
            .sources
            .insert(
                "card_img".into(),
                Source {
                    allocation: 1,
                    image: 1,
                    premultiplied: 0,
                    top_down: true,
                    w: 100.,
                    h: 50.,
                    x: 0.,
                    y: 0.,
                    iw: 100.,
                    ih: 50.,
                    color: [1.; 4],
                },
            );
        let alpha_at = |world: &mut World, tick: f64| -> (Option<f32>, Arc<Snapshot>) {
            let version = advance(world, id, tick, &FRAME, &[0; 3], &[]).unwrap()[1] as u32;
            let snap = snapshot(world, id, version, 0).unwrap();
            let alpha = snap
                .batches()
                .first()
                .map(|b| f32::from_le_bytes(b.bytes[108..112].try_into().unwrap()));
            (alpha, snap.snapshot.clone())
        };
        let (a0, _) = alpha_at(&mut world, 0.);
        assert_eq!(a0, None);
        let (a75, _) = alpha_at(&mut world, 75.);
        assert_eq!(a75, Some(0.5));
        let (a150, snap_settled) = alpha_at(&mut world, 150.);
        assert_eq!(a150, Some(1.0));
        let (a166, snap_cached) = alpha_at(&mut world, 166.);
        assert_eq!(a166, Some(1.0));
        assert!(Arc::ptr_eq(&snap_settled, &snap_cached));
    }

    #[test]
    fn empty_tooltip_window_skips_frame_and_leg_draw() {
        let mut world = World::new();
        let orange = json!({
            "texture": "orange",
            "caption": {"x": 0, "y": 0, "width": 8, "height": 8},
            "left": {"x": 0, "y": 8, "width": 8, "height": 2},
            "right": {"x": 8, "y": 8, "width": 8, "height": 2},
            "client": {"x": 8, "y": 8, "width": 2, "height": 2},
            "bottom": {"x": 0, "y": 10, "width": 8, "height": 8},
            "clientType": "fill"
        });
        let make_tip = |text_val: &str| {
            json!({
                "id": 2,
                "kind": "ToolTipWindow",
                "attrs": [["windowRect", "10 10 90 40"], ["regStyle", "left"], ["text", text_val]],
                "children": [],
                "meta": {
                    "frame": orange,
                    "frames": [orange],
                    "leg": orange,
                    "images": {"orange": "orange_tex"},
                    "imageSizes": {"orange": [16, 18]},
                    "displayText": text_val,
                    "font": {"height": 12, "advances": {"H": 8, "I": 6}}
                }
            })
        };
        let seed_source = |world: &mut World, id: u32| {
            crate::tree::get_mut(world, id)
                .unwrap()
                .paint
                .sources
                .insert(
                    "orange_tex".into(),
                    Source {
                        allocation: 1,
                        image: 1,
                        premultiplied: 0,
                        top_down: true,
                        w: 16.,
                        h: 18.,
                        x: 0.,
                        y: 0.,
                        iw: 16.,
                        ih: 18.,
                        color: [1.; 4],
                    },
                );
        };
        let initial = json!({
            "root": 1,
            "nodes": [
                {"id": 1, "kind": "Panel", "attrs": [["windowRect", "0 0 800 600"]], "children": [2], "meta": {}},
                make_tip("")
            ],
            "defaults": {"preview": {"tooltip": {"upperSeam": 0, "lowerOffset": 0}}}
        });
        let id = crate::tree::create(&mut world, &initial.to_string()).unwrap();
        seed_source(&mut world, id);
        let v_empty = advance(&mut world, id, 0., &FRAME, &[0; 3], &[]).unwrap()[1] as u32;
        assert!(snapshot(&world, id, v_empty, 0)
            .unwrap()
            .batches()
            .is_empty());
        assert_eq!(requests(&mut world, id).unwrap(), "[]");

        let filled = json!({"root": 1, "nodes": [make_tip("HI")]});
        crate::tree::patch(&mut world, id, &filled.to_string()).unwrap();
        seed_source(&mut world, id);
        let pending = advance(&mut world, id, 16., &FRAME, &[0; 3], &[]).unwrap();
        assert!(pending[2] >= 1.);
        let reqs: Value = serde_json::from_str(&requests(&mut world, id).unwrap()).unwrap();
        let keys: Vec<String> = reqs
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["key"].as_str().unwrap().to_owned())
            .collect();
        let cache = &mut crate::tree::get_mut(&mut world, id).unwrap().paint.cache;
        for key in keys {
            cache.insert(key, Arc::new(vec![]));
        }
        let v_filled = advance(&mut world, id, 16., &FRAME, &[0; 3], &[]).unwrap()[1] as u32;
        assert!(!snapshot(&world, id, v_filled, 0)
            .unwrap()
            .batches()
            .is_empty());
    }

    #[test]
    fn image_button_centers_without_text_pos_and_preserves_explicit_text_pos() {
        let mut world = World::new();
        let input = json!({
            "root": 1,
            "nodes": [
                {"id": 1, "kind": "Panel", "attrs": [["windowRect", "0 0 800 600"]], "children": [2, 3], "meta": {}},
                {"id": 2, "kind": "ImageButton", "attrs": [["windowRect", "0 0 100 30"], ["text", "Go"]], "children": [], "meta": {
                    "button": true, "displayText": "Go", "font": {"height": 14, "advances": {"G": 10, "o": 10}}
                }},
                {"id": 3, "kind": "ImageButton", "attrs": [["windowRect", "0 40 100 70"], ["text", "Go"], ["textPos", "5 7"]], "children": [], "meta": {
                    "button": true, "displayText": "Go", "font": {"height": 14, "advances": {"G": 10, "o": 10}}
                }}
            ],
            "defaults": {}
        });
        let id = crate::tree::create(&mut world, &input.to_string()).unwrap();
        advance(&mut world, id, 0., &FRAME, &[0; 3], &[]).unwrap();
        let reqs: Value = serde_json::from_str(&requests(&mut world, id).unwrap()).unwrap();
        let list = reqs.as_array().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["args"][0], json!(40.));
        assert_eq!(list[0]["args"][1], json!(8.));
        assert_eq!(list[1]["args"][0], json!(5.));
        assert_eq!(list[1]["args"][1], json!(47.));
    }

    #[test]
    fn icon_pos_uses_normal_state_frame_when_selected_frame_has_insets() {
        let mut world = World::new();
        let clicked = json!({
            "texture": "frame02",
            "caption": {"x": 0, "y": 0, "width": 17, "height": 7},
            "left": {"x": 0, "y": 7, "width": 7, "height": 10},
            "right": {"x": 10, "y": 7, "width": 7, "height": 10},
            "client": {"x": 7, "y": 7, "width": 3, "height": 10},
            "bottom": {"x": 0, "y": 17, "width": 17, "height": 7},
            "clientType": "transFill"
        });
        let make_button = |selected: bool| {
            json!({
                "id": 2,
                "kind": "Button",
                "attrs": [
                    ["windowRect", "0 10 61 68"],
                    ["icon", "cat_icon"],
                    ["iconAlign", "hcenter"],
                    ["iconPos", "0 2"],
                    ["selected", if selected { "true" } else { "false" }]
                ],
                "children": [],
                "meta": {
                    "button": true,
                    "frame": null,
                    "frames": [null, clicked, clicked, null],
                    "images": {"frame02": "frame_tex", "cat_icon": "icon_tex"},
                    "imageSizes": {"frame02": [32, 32], "cat_icon": [40, 36]}
                }
            })
        };
        let tree = |selected: bool| {
            json!({
                "root": 1,
                "nodes": [
                    {"id": 1, "kind": "Panel", "attrs": [["windowRect", "0 0 800 600"]], "children": [2], "meta": {}},
                    make_button(selected)
                ],
                "defaults": {}
            })
        };
        let id = crate::tree::create(&mut world, &tree(false).to_string()).unwrap();
        let seed_sources = |world: &mut World| {
            let sources = &mut crate::tree::get_mut(world, id).unwrap().paint.sources;
            sources.insert(
                "frame_tex".into(),
                Source {
                    allocation: 1,
                    image: 1,
                    premultiplied: 0,
                    top_down: true,
                    w: 32.,
                    h: 32.,
                    x: 0.,
                    y: 0.,
                    iw: 32.,
                    ih: 32.,
                    color: [1.; 4],
                },
            );
            sources.insert(
                "icon_tex".into(),
                Source {
                    allocation: 2,
                    image: 2,
                    premultiplied: 0,
                    top_down: true,
                    w: 40.,
                    h: 36.,
                    x: 0.,
                    y: 0.,
                    iw: 40.,
                    ih: 36.,
                    color: [1.; 4],
                },
            );
        };
        seed_sources(&mut world);
        let icon_y = |world: &mut World| -> f64 {
            let version = advance(world, id, 0., &FRAME, &[0; 3], &[]).unwrap()[1] as u32;
            let snap = snapshot(world, id, version, 0).unwrap();
            let icon_batch = snap.batches().last().unwrap();
            assert_eq!(icon_batch.bytes.len(), crate::quads::STRIDE);
            f64::from_le_bytes(icon_batch.bytes[8..16].try_into().unwrap())
        };
        assert_eq!(icon_y(&mut world), 12.);
        crate::tree::patch(&mut world, id, &tree(true).to_string()).unwrap();
        seed_sources(&mut world);
        assert_eq!(icon_y(&mut world), 12.);
    }

    #[test]
    fn selected_tab_selector_vert_uses_disabled_frame_and_tab_button_uses_normal_frame() {
        let mut world = World::new();
        let make_frame = |u: f64| {
            json!({
                "texture": "frame04",
                "clientType": "transFill",
                "caption": {"x": 0., "y": 0., "width": 0., "height": 0.},
                "left": {"x": 0., "y": 0., "width": 0., "height": 0.},
                "right": {"x": 0., "y": 0., "width": 0., "height": 0.},
                "bottom": {"x": 0., "y": 0., "width": 0., "height": 0.},
                "client": {"x": u, "y": 0., "width": 8., "height": 8.},
                "captionLeftMargin": 0.,
                "captionRightMargin": 0.,
                "bottomLeftMargin": 0.,
                "bottomRightMargin": 0.
            })
        };
        let frames = json!([
            make_frame(0.),
            make_frame(8.),
            make_frame(16.),
            make_frame(24.)
        ]);
        let source = json!({
            "root": 1,
            "defaults": {},
            "nodes": [
                {"id": 1, "kind": "Panel", "attrs": [["windowRect", "0 0 800 600"]], "children": [2, 3], "meta": {}},
                {"id": 2, "kind": "TextButton", "attrs": [["windowRect", "0 0 80 20"], ["frame", "TabSelectorVertNoShadow"], ["selected", "true"], ["useDisableState", "true"]], "children": [], "meta": {"button": true, "frame": frames[0], "frames": frames, "images": {"frame04": "frame04"}, "imageSizes": {"frame04": [32, 32]}}},
                {"id": 3, "kind": "TabButton", "attrs": [["windowRect", "0 30 60 60"], ["frame", "TabSelectorNoShadow"], ["selected", "true"]], "children": [], "meta": {"button": true, "frame": frames[0], "frames": frames, "images": {"frame04": "frame04"}, "imageSizes": {"frame04": [32, 32]}}}
            ]
        });
        let id = crate::tree::create(&mut world, &source.to_string()).unwrap();
        crate::tree::get_mut(&mut world, id)
            .unwrap()
            .paint
            .sources
            .insert(
                "frame04".into(),
                Source {
                    allocation: 1,
                    image: 1,
                    premultiplied: 0,
                    top_down: true,
                    w: 32.,
                    h: 32.,
                    x: 0.,
                    y: 0.,
                    iw: 32.,
                    ih: 32.,
                    color: [1.; 4],
                },
            );
        let out = advance(&mut world, id, 0., &FRAME, &[0; 3], &[]).unwrap();
        assert_eq!(out[2], 2.);
        let reqs: Value = serde_json::from_str(&requests(&mut world, id).unwrap()).unwrap();
        let list = reqs.as_array().unwrap();
        assert_eq!(list.len(), 2);
        // TabSelectorVertNoShadow (y=0..20) selected -> state 3 (u = 24.0).
        let text_tab = list.iter().find(|r| r["args"][5] == json!(0.)).unwrap();
        assert_eq!(text_tab["args"][0], json!(24.));
        // TabButton TabSelectorNoShadow (y=30..60) selected -> frame state 0 (u = 0.0).
        let cat_tab = list.iter().find(|r| r["args"][5] == json!(30.)).unwrap();
        assert_eq!(cat_tab["args"][0], json!(0.));
    }

    #[test]
    fn image_check_button_keeps_bitmap_aspect_and_checked_unchecked_text_styles() {
        let mut world = World::new();
        let make_tree = |selected: bool| {
            json!({
                "root": 1,
                "defaults": {},
                "nodes": [
                    {"id": 1, "kind": "Panel", "attrs": [["windowRect", "0 0 800 600"]], "children": [2], "meta": {}},
                    {
                        "id": 2,
                        "kind": "PlaneCheckButton",
                        "attrs": [
                            ["windowRect", "10 20 106 46"],
                            ["texture", "btn_radio_1"],
                            ["selectedTexture", "btn_radio_2"],
                            ["text", "OK"],
                            ["textPos", "25 -3"],
                            ["checkedTextColor", "255 42 55 80"],
                            ["uncheckedTextColor", "255 168 183 195"],
                            ["selected", if selected { "true" } else { "false" }]
                        ],
                        "children": [],
                        "dialect": {"imageCheck": "btn_radio_"},
                        "meta": {
                            "button": true,
                            "displayText": "OK",
                            "font": {"height": 14, "advances": {"O": 14, "K": 14}},
                            "images": {"btn_radio_1": "btn_radio_1", "btn_radio_2": "btn_radio_2"},
                            "imageSizes": {"btn_radio_1": [16, 16], "btn_radio_2": [16, 16]}
                        }
                    }
                ]
            })
        };
        let id = crate::tree::create(&mut world, &make_tree(false).to_string()).unwrap();
        let seed_sources = |world: &mut World| {
            let sources = &mut crate::tree::get_mut(world, id).unwrap().paint.sources;
            for (token, image) in [("btn_radio_1", 1), ("btn_radio_2", 2)] {
                sources.insert(
                    token.into(),
                    Source {
                        allocation: image,
                        image,
                        premultiplied: 0,
                        top_down: true,
                        w: 16.,
                        h: 16.,
                        x: 0.,
                        y: 0.,
                        iw: 16.,
                        ih: 16.,
                        color: [1.; 4],
                    },
                );
            }
        };
        let inspect_step = |world: &mut World| -> ([f64; 4], u32, Value) {
            seed_sources(world);
            let mut out = advance(world, id, 0., &FRAME, &[0; 3], &[]).unwrap();
            let reqs: Value = serde_json::from_str(&requests(world, id).unwrap()).unwrap();
            let text_req = reqs.as_array().unwrap().last().unwrap().clone();
            if out[2] != 0. {
                let response: Vec<_> = reqs
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|req| {
                        let key = req["key"].as_str().unwrap();
                        json!({"key": key, "allocations": []})
                    })
                    .collect();
                resolve(world, id, &json!(response).to_string(), &[], &[]).unwrap();
                out = advance(world, id, 0., &FRAME, &[0; 3], &[]).unwrap();
                assert_eq!(out[2], 0.);
            }
            let snap = snapshot(world, id, out[1] as u32, 0).unwrap();
            let batch = &snap.batches()[0];
            let dest: [f64; 4] = std::array::from_fn(|index| {
                f64::from_le_bytes(batch.bytes[index * 8..(index + 1) * 8].try_into().unwrap())
            });
            (dest, batch.image, text_req)
        };

        let (dest, image, text_req) = inspect_step(&mut world);
        assert_eq!(image, 1);
        assert_eq!(dest, [10., 20., 16., 16.]);
        assert_eq!(text_req["args"][0], json!(35.));
        assert_eq!(text_req["args"][1], json!(17.));
        assert_eq!(text_req["extra"]["fill"], "rgba(168,183,195,1)");

        crate::tree::patch(&mut world, id, &make_tree(true).to_string()).unwrap();
        let (dest2, image2, text_req2) = inspect_step(&mut world);
        assert_eq!(image2, 2);
        assert_eq!(dest2, [10., 20., 16., 16.]);
        assert_eq!(text_req2["extra"]["fill"], "rgba(42,55,80,1)");
    }

    #[test]
    fn edit_honors_text_bg_color_and_no_frame() {
        let mut world = World::new();
        let box_frame = json!({
            "texture": "edit_tex",
            "caption": {"x": 0, "y": 0, "width": 2, "height": 2},
            "left": {"x": 0, "y": 2, "width": 2, "height": 4},
            "right": {"x": 6, "y": 2, "width": 2, "height": 4},
            "client": {"x": 2, "y": 2, "width": 4, "height": 4},
            "bottom": {"x": 0, "y": 6, "width": 2, "height": 2},
            "clientType": "fill"
        });
        let no_frame = json!({
            "texture": "",
            "caption": {"x": 0, "y": 0, "width": 0, "height": 0},
            "left": {"x": 0, "y": 0, "width": 0, "height": 0},
            "right": {"x": 0, "y": 0, "width": 0, "height": 0},
            "client": {"x": 0, "y": 0, "width": 0, "height": 0},
            "bottom": {"x": 0, "y": 0, "width": 0, "height": 0},
            "clientType": "transparent"
        });
        let no_frame_meta = json!({ "frame": no_frame, "frames": [no_frame, no_frame] });
        let edit_meta = json!({
            "frame": box_frame,
            "frames": [box_frame, box_frame],
            "images": {"edit_tex": "edit_tex"},
            "imageSizes": {"edit_tex": [8, 8]}
        });
        let tree = json!({
            "root": 1,
            "nodes": [
                {
                    "id": 1, "kind": "Panel",
                    "attrs": [["windowRect", "0 0 800 600"]],
                    "children": [2, 3, 4, 5, 6], "meta": {}
                },
                {
                    "id": 2, "kind": "Edit",
                    "attrs": [["windowRect", "0 0 100 22"], ["frame", "NoFrame"], ["textBgColor", "0 0 0 0"]],
                    "children": [], "meta": no_frame_meta
                },
                {
                    "id": 3, "kind": "Edit",
                    "attrs": [["windowRect", "0 30 100 52"], ["frame", "NoFrame"], ["textBgColor", "none"]],
                    "children": [], "meta": no_frame_meta
                },
                {
                    "id": 4, "kind": "Edit",
                    "attrs": [["windowRect", "0 60 100 82"], ["frame", "NoFrame"]],
                    "children": [], "meta": no_frame_meta
                },
                {
                    "id": 5, "kind": "Edit",
                    "attrs": [["windowRect", "0 90 100 112"], ["textBgColor", "255 26 32 43"]],
                    "children": [], "meta": edit_meta
                },
                {
                    "id": 6, "kind": "Edit",
                    "attrs": [["windowRect", "0 120 100 142"]],
                    "children": [], "meta": edit_meta
                }
            ],
            "defaults": {}
        });
        let id = crate::tree::create(&mut world, &tree.to_string()).unwrap();
        let out = advance(&mut world, id, 0., &FRAME, &[0; 3], &[]).unwrap();
        let reqs: Value = serde_json::from_str(&requests(&mut world, id).unwrap()).unwrap();
        let keys: Vec<&str> = reqs
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|req| req["key"].as_str())
            .collect();
        assert_eq!(out[2] as usize, keys.len());
        assert!(
            keys.contains(&"@solid:rgba(26,32,43,1)"),
            "explicit textBgColor should fill with the authored ARGB color: {keys:?}"
        );
        assert!(
            !keys.contains(&"@solid:white"),
            "default framed Edit without textBgColor must not paint an opaque white fill over authored art: {keys:?}"
        );
        assert!(
            !keys
                .iter()
                .any(|k| k.contains("rgba(0,0,0,0)") || k.contains("none")),
            "transparent textBgColor and NoFrame Edit must not request a fill: {keys:?}"
        );
    }

    #[test]
    fn image_button_arrow_dir_centers_and_tints_by_state() {
        let make_tree = |enable: &str| {
            json!({
                "root": 1,
                "nodes": [
                    {"id": 1, "kind": "Panel", "attrs": [["windowRect", "0 0 800 600"]], "children": [2], "meta": {}},
                    {"id": 2, "kind": "ImageButton", "attrs": [
                        ["windowRect", "10 20 280 44"],
                        ["enable", enable],
                        ["arrowDir", "left"],
                        ["arrowColor", "255 85 100 122"],
                        ["overArrowColor", "255 179 195 228"],
                        ["clickedArrowColor", "255 84 100 129"],
                        ["disabledArrowColor", "255 125 125 125"]
                    ], "children": [], "meta": {
                        "button": true,
                        "images": {"common_icon_left": "img:common_icon_left"},
                        "imageSizes": {"common_icon_left": [10, 12]}
                    }}
                ],
                "defaults": {}
            })
        };
        let draw_state = |enable: &str, input: [u32; 3]| {
            let mut world = World::new();
            let id = crate::tree::create(&mut world, &make_tree(enable).to_string()).unwrap();
            let mut frame = advance(&mut world, id, 0., &FRAME, &input, &[]).unwrap();
            if frame[2] != 0. {
                let reqs: Vec<Value> =
                    serde_json::from_str(&requests(&world, id).unwrap()).unwrap();
                assert_eq!(reqs.len(), 1);
                assert_eq!(reqs[0]["key"], "img:common_icon_left");
                let response = json!([{
                    "key": "img:common_icon_left",
                    "image": 9,
                    "width": 10,
                    "height": 12,
                    "imageWidth": 10,
                    "imageHeight": 12,
                    "x": 0,
                    "y": 0,
                    "premultiplied": 0
                }]);
                resolve(&mut world, id, &response.to_string(), &[], &[]).unwrap();
                frame = advance(&mut world, id, 0., &FRAME, &input, &[]).unwrap();
                assert_eq!(frame[2], 0.);
            }
            let seg = snapshot(&world, id, frame[1] as u32, 0).unwrap();
            assert_eq!(seg.batches().len(), 1);
            let batch = &seg.batches()[0];
            assert_eq!(batch.image, 9);
            let q = crate::quads::expand(&batch.bytes).unwrap();
            // 4 vertices * 12 floats (x, y, u, v, r, g, b, a, clip[4])
            let rect = (q[0], q[1], q[24], q[25]);
            let color = [q[4], q[5], q[6], q[7]];
            (rect, color)
        };
        let (rect, normal) = draw_state("true", [0, 0, 0]);
        // Centered 10x12 in (10,20)-(280,44) -> (140,26)-(150,38)
        assert_eq!(rect, (140., 26., 150., 38.));
        assert!((normal[0] - 85. / 255.).abs() < 1e-4);
        assert!((normal[1] - 100. / 255.).abs() < 1e-4);
        assert!((normal[2] - 122. / 255.).abs() < 1e-4);
        assert!((normal[3] - 1.0).abs() < 1e-4);
        let (_, over) = draw_state("true", [2, 0, 0]);
        assert!((over[0] - 179. / 255.).abs() < 1e-4);
        assert!((over[1] - 195. / 255.).abs() < 1e-4);
        assert!((over[2] - 228. / 255.).abs() < 1e-4);
        let (_, clicked) = draw_state("true", [2, 2, 0]);
        assert!((clicked[0] - 84. / 255.).abs() < 1e-4);
        assert!((clicked[2] - 129. / 255.).abs() < 1e-4);
        let (_, disabled) = draw_state("false", [0, 0, 0]);
        assert!((disabled[0] - 125. / 255.).abs() < 1e-4);
    }

    #[test]
    fn char_panel_npot_sheet_draws_gpu_quads_without_raster_fallback() {
        let mut world = World::new();
        // The time-info digit sheet is 165x17 (11 glyphs of 15x17). UV values
        // must round-trip through f32 unchanged; otherwise 15px becomes
        // 15.000005px and triggers a spurious host image raster fallback.
        let tree = json!({
            "root": 1,
            "nodes": [
                {"id": 1, "kind": "Window", "attrs": [["windowSize", "1024 768"]], "children": [2], "meta": {}},
                {"id": 2, "kind": "CharPanel", "attrs": [
                    ["windowRect", "966 113 996 130"],
                    ["texture", "time_digits"],
                    ["text", "79"]
                ], "children": [], "meta": {
                    "images": {"time_digits": "img:time_digits"},
                    "imageSizes": {"time_digits": [165, 17]},
                    "character": {
                        "left": 0, "top": 0, "right": 30,
                        "fontWidth": 15, "fontHeight": 17,
                        "fontX": 0, "fontY": 0, "spaceOffset": 0,
                        "centerAlign": false, "rightAlign": false,
                        "rowWidth": 165,
                        "fontCharacters": "0123456789:"
                    }
                }}
            ],
            "defaults": {}
        });
        let frame_1024 = [1024., 768., 1024., 768., 1., 0., 0., 0., 1.];
        let id = crate::tree::create(&mut world, &tree.to_string()).unwrap();
        let frame = advance(&mut world, id, 0., &frame_1024, &[0, 0, 0], &[]).unwrap();
        assert_eq!(
            frame[2], 1.,
            "Only the bitmap source request should be emitted"
        );
        let reqs: Vec<Value> = serde_json::from_str(&requests(&world, id).unwrap()).unwrap();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0]["kind"], "source");
        assert_eq!(reqs[0]["key"], "img:time_digits");
        let response = json!([{
            "key": "img:time_digits",
            "image": 12,
            "width": 165,
            "height": 17,
            "imageWidth": 165,
            "imageHeight": 17,
            "x": 0,
            "y": 0,
            "premultiplied": 0
        }]);
        resolve(&mut world, id, &response.to_string(), &[], &[]).unwrap();
        let frame = advance(&mut world, id, 0., &frame_1024, &[0, 0, 0], &[]).unwrap();
        assert_eq!(
            frame[2], 0.,
            "CharPanel must converge without emitting host image raster requests"
        );
        let seg = snapshot(&world, id, frame[1] as u32, 0).unwrap();
        assert_eq!(seg.batches().len(), 1);
        assert_eq!(seg.batches()[0].image, 12);
        // 2 digits => 2 quads * 128 bytes
        assert_eq!(seg.batches()[0].bytes.len(), 256);
    }

    #[test]
    fn tp_board_roll_draws_two_slices_from_the_authored_glyphs() {
        let mut world = World::new();
        let tree = json!({"root":1,"nodes":[{
            "id":1,"kind":"TpBoard",
            "attrs":[["windowSize","90 40"],["texture","digits"]],
            "children":[],"meta":{
                "images":{"digits":"digits"},
                "imageSizes":{"digits":[330,40]},
                "character":{
                    "left":0,"top":0,"right":90,"fontWidth":30,"fontHeight":40,
                    "fontX":0,"fontY":0,"spaceOffset":0,"rowWidth":330,
                    "fontCharacters":"0123456789-"
                }
            }
        }]});
        let handle = crate::tree::create(&mut world, &tree.to_string()).unwrap();
        let patch = json!({"nodes":[{"id":1,"metaPatch":{"digitRoll":[
            {"previous":9,"current":10,"offset":15}
        ]}}]});
        crate::tree::patch(&mut world, handle, &patch.to_string()).unwrap();
        let paint = draw_focus_card(&mut world, handle, 0, &[("digits", 8, [330, 40])]);
        assert_eq!(paint.batches().len(), 1);
        let batch = &paint.batches()[0];
        assert_eq!(batch.image, 8);
        assert_eq!(batch.bytes.len(), 2 * 128);
        let vertices = crate::quads::expand(&batch.bytes).unwrap();
        let near = |value: f32, expected: f32| assert!((value - expected).abs() < 1e-6);
        near(vertices[2], 9. / 11.);
        near(vertices[3], 25. / 40.);
        near(vertices[4 * 12 + 2], 10. / 11.);
        near(vertices[4 * 12 + 3], 0.);

        let stopped = json!({"nodes":[{"id":1,"metaPatch":{"digitRoll":[
            {"previous":10,"current":0,"offset":0}
        ]}}]});
        crate::tree::patch(&mut world, handle, &stopped.to_string()).unwrap();
        let paint = draw_focus_card(&mut world, handle, 0, &[("digits", 8, [330, 40])]);
        assert_eq!(paint.batches().len(), 1);
        let batch = &paint.batches()[0];
        assert_eq!(batch.bytes.len(), 128);
        let vertices = crate::quads::expand(&batch.bytes).unwrap();
        near(vertices[2], 0.);
        near(vertices[3], 0.);
        near(vertices[2 * 12 + 2], 1. / 11.);
        near(vertices[2 * 12 + 3], 1.);
    }

    #[test]
    fn skip_paint_descendants_keep_layout_without_emitting_host_barriers() {
        let mut world = World::new();
        let tree = json!({
            "root": 1,
            "nodes": [
                {"id": 1, "kind": "Window", "attrs": [["windowSize", "100 100"]], "children": [2], "meta": {}},
                {"id": 2, "kind": "Container", "attrs": [["windowRect", "10 20 60 80"]], "children": [3, 4], "meta": {"owner": true}},
                {"id": 3, "kind": "Panel", "attrs": [["windowRect", "5 5 25 25"]], "children": [], "meta": {"skipPaint": true}},
                {"id": 4, "kind": "Panel", "attrs": [["windowRect", "10 10 30 30"]], "children": [], "meta": {"skipPaint": true}}
            ],
            "defaults": {}
        });
        let id = crate::tree::create(&mut world, &tree.to_string()).unwrap();
        let frame = advance(&mut world, id, 0., &FRAME, &[0, 0, 0], &[]).unwrap();
        assert_eq!(frame[2], 0.);
        assert_eq!(
            frame[3], 1.,
            "Only the paintOwner root should emit a barrier"
        );
        let list = barriers(&world, id, frame[1] as u32).unwrap();
        assert_eq!(list, vec![2, 0]);
    }
    #[test]
    fn framed_label_and_negative_rect_label_use_native_text_alignment() {
        let mut world = World::new();
        let source = json!({"root":1,"nodes":[
            {"id":1,"kind":"Panel","attrs":[["windowRect","0 0 800 600"]],"children":[2,3],"meta":{}},
            {"id":2,"kind":"Label","attrs":[
                ["windowRect","52 47 80 74"],["frame","AlertLabelBlue"],["marginRect","0 -5 0 0"],
                ["textAlign","center"],["literalText","true"],["text","107"]
            ],"children":[],"meta":{
                "displayText":"107","layoutText":"107",
                "font":{"height":12,"advances":{"1":7,"0":7,"7":7}},
                "frame":{"texture":"frame04","caption":{"height":12},"bottom":{"height":12},
                         "left":{"width":12},"right":{"width":12}}
            }},
            {"id":3,"kind":"Label","attrs":[
                ["windowRect","126 37 120 20"],["textAlign","center"],["literalText","true"],["text","ABCD"]
            ],"children":[],"meta":{
                "displayText":"ABCD","layoutText":"ABCD",
                "font":{"height":12,"advances":{"A":12,"B":12,"C":12,"D":12}}
            }}
        ],"defaults":{}});
        let handle = crate::tree::create(&mut world, &source.to_string()).unwrap();
        advance(&mut world, handle, 1., &FRAME, &[0; 3], &[]).unwrap();
        let tree = crate::tree::get(&world, handle).unwrap();
        let alert_rect = tree
            .layouts
            .iter()
            .find(|layout| layout.node == 2)
            .unwrap()
            .rect;
        assert_eq!(alert_rect.array(), [52., 47., 28., 27.]);
        // A fixed framed Label aligns in its authored rect, not a 4px frame client.
        assert_eq!(
            tree.nodes[&2].client(alert_rect).array(),
            [52., 47., 28., 27.]
        );
        // The authored marginRect still insets the text box (0 -5 0 0).
        let requests: Value = serde_json::from_str(&requests(&world, handle).unwrap()).unwrap();
        let text = |id: u32| {
            requests
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["kind"] == "text" && row["extra"]["node"] == json!(id))
                .unwrap_or_else(|| panic!("missing text request for {id}: {requests}"))
        };
        let alert = text(2);
        assert_eq!(alert["args"][0], json!(55.));
        // Authored rect [47, 27] with marginRect 0 -5 0 0 => [42, 32];
        // vcenter shifts the 12px run by floor((32 - 12) / 2) = 10 to y = 52.
        assert_eq!(alert["args"][1], json!(52.));
        assert_eq!(alert["args"][2], json!(21.));
        // A negative-height authored rect skips vertical centring so top=y1.
        let fee = text(3);
        assert_eq!(fee["args"][0], json!(99.));
        assert_eq!(fee["args"][1], json!(37.));
        assert_eq!(fee["args"][2], json!(48.));
    }
}

#[cfg(test)]
mod hud_paint_tests {
    use super::*;
    const FRAME: [f64; 9] = [800., 600., 800., 600., 1., 0., 0., 0., 0.];

    #[test]
    fn resetting_blink_button_selects_authored_fifth_image() {
        let mut world = World::new();
        let images = (1..=5)
            .map(|state| (format!("reset_{state}"), json!(format!("image_{state}"))))
            .collect::<serde_json::Map<_, _>>();
        let image_sizes = (1..=5)
            .map(|state| (format!("reset_{state}"), json!([10, 10])))
            .collect::<serde_json::Map<_, _>>();
        let handle = crate::tree::create(
            &mut world,
            &json!({"root":1,"nodes":[
                {"id":1,"kind":"Panel","attrs":[["windowRect","0 0 100 100"]],"children":[2],"meta":{}},
                {"id":2,"kind":"BlinkButton","attrs":[["windowRect","10 10 20 20"],
                    ["autoLoadImage","reset_"],["hudBlink","true"]],"children":[],
                    "meta":{"button":true,"hit":0,"images":images,"imageSizes":image_sizes}}
            ]}).to_string(),
        ).unwrap();
        let mut tree = crate::tree::get_mut(&mut world, handle).unwrap();
        for state in 1..=5 {
            tree.paint.sources.insert(
                format!("image_{state}"),
                Source {
                    allocation: state,
                    image: state,
                    premultiplied: 0,
                    top_down: true,
                    w: 10.,
                    h: 10.,
                    x: 0.,
                    y: 0.,
                    iw: 10.,
                    ih: 10.,
                    color: [1.; 4],
                },
            );
        }
        let frame = advance(&mut world, handle, 0., &FRAME, &[0; 3], &[]).unwrap();
        assert_eq!(frame[2], 0., "BlinkButton requested a missing image: {frame:?}");
        let painted = snapshot(&world, handle, frame[1] as u32, 0).unwrap();
        assert_eq!(painted.batches().len(), 1);
        assert_eq!(painted.batches()[0].image, 5);
    }

    #[test]
    fn hud_skip_paint_suppresses_a_node_until_cleared() {
        let mut world = World::new();
        let handle = crate::tree::create(
            &mut world,
            &json!({"root":1,"nodes":[{"id":1,"kind":"Panel",
                "attrs":[["windowRect","0 0 100 100"],["texture","gauge"]],"children":[],
                "meta":{"images":{"gauge":"gauge"},"imageSizes":{"gauge":[10,10]}}}]}).to_string(),
        ).unwrap();
        crate::tree::get_mut(&mut world, handle).unwrap().paint.sources.insert(
            "gauge".into(),
            Source {
                allocation: 1,
                image: 9,
                premultiplied: 0,
                top_down: true,
                w: 10.,
                h: 10.,
                x: 0.,
                y: 0.,
                iw: 10.,
                ih: 10.,
                color: [1.; 4],
            },
        );
        let frame = advance(&mut world, handle, 0., &FRAME, &[0; 3], &[]).unwrap();
        assert_eq!(snapshot(&world, handle, frame[1] as u32, 0).unwrap().batches().len(), 1);
        crate::tree::patch(&mut world, handle, &json!({"nodes":[{"id":1,"attrsPatch":{"hudSkipPaint":"true"}}]}).to_string()).unwrap();
        let frame = advance(&mut world, handle, 1., &FRAME, &[0; 3], &[]).unwrap();
        assert!(snapshot(&world, handle, frame[1] as u32, 0).unwrap().batches().is_empty());
    }
}
