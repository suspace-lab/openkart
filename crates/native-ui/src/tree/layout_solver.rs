use super::node::FlowPacking;
use super::{
    bits, clamp, f, grid_dimensions, layout_class, max, min, parse_numbers, require, Arrangement,
    LayoutClass, Node, Rect, Result, Tree,
};
use std::collections::BTreeMap;

fn rigid_scroll(
    items: &[(f64, f64)],
    extent: f64,
    requested: Option<f64>,
    max_scroll: f64,
    tab: bool,
    auto_align: bool,
) -> (f64, Vec<bool>) {
    let mut snapped = 0.;
    let mut tab_extent = 0.;
    let mut end_stop = false;
    // Rigid scroll compares stride midpoints for List and cumulative bare tab
    // extents for TabControl. Both truncate the f32 threshold and request
    // before comparing them.
    if let Some(target) = requested {
        let requested = target as u32;
        let mut first_threshold = None;
        for &(length, stride) in items {
            tab_extent = f(tab_extent + length);
            let threshold = (if tab {
                tab_extent
            } else {
                f(snapped + f(stride * 0.5))
            }) as i64 as u32;
            if first_threshold.is_none() {
                first_threshold = Some(threshold);
            }
            if threshold > requested {
                break;
            }
            snapped = f(snapped + stride);
        }
        // When the whole overhang is smaller than the first rigid step, no
        // item stop lies in [0, max_scroll]. Advancing past 0 still has to
        // reach the clamped end stop so the final whole item(s) stay
        // reachable instead of the scroll remaining stuck at zero.
        if snapped == 0.
            && target > 0.
            && max_scroll > 0.
            && first_threshold.is_some_and(|threshold| (f(max_scroll) as u32) < threshold)
        {
            snapped = f(max_scroll);
            end_stop = true;
        }
    }
    let mut start = 0.;
    let mut visible_span = 0.;
    let end = f(snapped + extent);
    let visible = items
        .iter()
        .map(|&(length, stride)| {
            let inside = start >= snapped && f(start + length) <= end;
            if inside {
                visible_span = f(visible_span + stride);
            }
            start = f(start + stride);
            inside
        })
        .collect();
    // The centering span includes the final gap of the visible run. The clamped
    // end stop can skip a partial leading item, so it is anchored at the view
    // edge instead of centering that asymmetric visible run.
    let center = if auto_align && !end_stop {
        f(f(extent - visible_span) * 0.5).floor()
    } else {
        0.
    };
    (f(snapped - center), visible)
}

impl Tree {
    pub fn intrinsic(&self, id: u32, parent: Rect, depth: usize) -> Result<Rect> {
        if depth > 128 {
            return Err("UI intrinsic recursion".into());
        }
        let n = self.nodes.get(&id).ok_or("Stale UI node")?;
        let frame = n.frame();
        let [left, right, top, bottom] = frame.map_or([0.; 4], |frame| frame.border());
        let image = n.presentation.layout.image;
        let mut natural = n
            .presentation
            .layout
            .button_image
            .map_or([None; 2], |size| size.map(Some));
        if let Some(bitmap) = n.presentation.layout.positioned_bitmap {
            let [w, h] = image.ok_or("Positioned bitmap missing image")?;
            return Ok(Rect {
                x: parent.x + f(bitmap.x * bitmap.unit) - (w / 2.).floor(),
                y: parent.y + f(bitmap.baseline - f(bitmap.y * bitmap.unit)) - h,
                w,
                h,
            });
        }
        if n.is("nativeSeparator") {
            natural = [Some(parent.w), Some(self.defaults.taskbar.separator_height)]
        }
        if n.is("nativePopupMenu") {
            let outer = self.window(n, parent, [None, None])?;
            let c = n.client(outer);
            let mut h = 0.;
            for child in &n.children {
                if self.nodes[child].a("visible") != Some("false") {
                    h += self
                        .intrinsic(*child, Rect { x: 0., y: 0., ..c }, depth + 1)?
                        .h
                        + self.defaults.taskbar.gap;
                }
            }
            natural = [Some(outer.w), Some(h + top + bottom)];
        }
        if layout_class(&n.kind) == LayoutClass::Label
            && ["true", "height"].contains(&n.s("autoSizing", ""))
        {
            let value = n.presentation.text.layout.as_str();
            let value = if n.is("literalText") {
                value.to_owned()
            } else {
                value.replace('|', "\n")
            };
            let lines: Vec<_> = value.split('\n').collect();
            // Label measures from the client size, then Window adds the frame's
            // combined edge sizes.
            let empty_client = n.client(Rect::default());
            let gap = if matches!(n.kind.as_str(), "Label" | "ColorLabel") && n.is("multiLine") {
                n.n("lineGap", 0.)
            } else {
                0.
            };
            natural[1] = Some(
                lines.len() as f64 * n.height() + (lines.len().saturating_sub(1)) as f64 * gap
                    - empty_client.h,
            );
            if n.is("autoSizing") {
                let mut width = lines
                    .iter()
                    .map(|s| n.measure(s))
                    .fold(f64::NEG_INFINITY, max)
                    - empty_client.w;
                if n.is("literalText") && n.is("clipText") {
                    let authored = self.window(n, parent, [None, None])?;
                    let available = if authored.w != 0. {
                        authored.w
                    } else {
                        max(0., parent.x + parent.w - authored.x)
                    };
                    width = min(width, available)
                }
                natural[0] = Some(width);
            }
        }
        let intrinsic_children = n
            .presentation
            .intrinsic_children
            .as_deref()
            .unwrap_or(&n.children);
        if layout_class(&n.kind) != LayoutClass::Label
            && n.is("autoSizing")
            && !intrinsic_children.is_empty()
        {
            let mut width = f64::NEG_INFINITY;
            let mut height = f64::NEG_INFINITY;
            for child in intrinsic_children {
                let r = self.intrinsic(*child, Rect::default(), depth + 1)?;
                width = max(width, r.x + r.w);
                height = max(height, r.y + r.h);
            }
            natural = [Some(width + left + right), Some(height + top + bottom)];
        }
        let mut r = self.window(n, parent, n.presentation.measured_size.unwrap_or(natural))?;
        let content = n.presentation.text.display.as_str();
        if n.uses_tooltip_text()
            && (n.is("vertAutoSizing")
                || n.is("autoSizing") && (!content.is_empty() || intrinsic_children.is_empty()))
        {
            let (_, _, _, [width, height]) =
                crate::tree_paint::tooltip_text(n, r, n.client(r), content)?;
            r = self.window(
                n,
                parent,
                [
                    Some(if n.is("vertAutoSizing") { r.w } else { width }),
                    Some(height),
                ],
            )?;
        }
        if n.is("nativeTextWidth") {
            let padding = n.n("nativeTextWidthPadding", self.defaults.tab_text_padding);
            if !padding.is_finite() || padding < 0. {
                return Err("Invalid text tab padding".into());
            }
            r.w = n.presentation.text.auto_width() + padding;
        }
        if let Some([w, h]) = image.filter(|_| n.is("fitImage")) {
            let scale = min(min(parent.w / w, parent.h / h), 1.);
            r.w = w * scale;
            r.h = h * scale;
            r.x = parent.x + ((parent.w - r.w) / 2.).floor();
            r.y = parent.y + ((parent.h - r.h) / 2.).floor();
        }
        if n.presentation.constraints.center_on_authored_rect_y {
            let authored = self.window(n, parent, [None, None])?;
            // A zero/negative-height authored rectangle is a point anchor.
            // Place these labels at anchor.y - floor(textHeight / 2);
            // floor((authored.h - r.h) / 2) would round odd heights up by one.
            r.y = if authored.h > 0. {
                authored.y + ((authored.h - r.h) / 2.).floor()
            } else {
                authored.y - (r.h / 2.).floor()
            };
        }
        if r.array().iter().any(|x| !x.is_finite()) {
            return Err("Invalid UI intrinsic extent".into());
        }
        Ok(r)
    }

    pub fn window(&self, n: &Node, parent: Rect, natural: [Option<f64>; 2]) -> Result<Rect> {
        let frame = n.frame();
        let [left, right, top, bottom] = frame.map_or([0.; 4], |frame| frame.border());
        if n.a("frame").is_some() && frame.is_none() {
            return Err("UI frame extent is unavailable".into());
        }
        // Only the derived window rectangle can override an authored attribute.
        // Borrow all other strings, including during repeated HUD layout passes.
        let derived = if let Some(v) = n.dialect.client_rect {
            if frame.is_none() {
                return Err("Native client lacks frame".into());
            }
            let grid = layout_class(&n.kind) == LayoutClass::Grid;
            let x = if grid { v[0] } else { v[0] - left };
            let y = if grid { v[1] } else { v[1] - top };
            Some(format!("{} {} {} {}", x, y, v[2] + right, v[3] + bottom))
        } else {
            None
        };
        let selected = derived.as_deref().map(|s| ("windowRect", s)).or_else(|| {
            [
                "windowRect",
                "clientRect",
                "leftTopTex",
                "leftTopWH",
                "windowSize",
                "clientSize",
            ]
            .into_iter()
            .find_map(|key| n.a(key).map(|s| (key, s)))
        });
        let mut v;
        if let Some((k, s)) = selected {
            let fullscreen = matches!(k, "windowRect" | "leftTopWH") && s == "fullscreen";
            v = if fullscreen {
                vec![0., 0., parent.w, parent.h]
            } else if k == "windowSize" && s.contains("full") {
                s.split_whitespace()
                    .map(|x| match x {
                        "fullwidth" => Ok(parent.w),
                        "fullheight" => Ok(parent.h),
                        _ => x.parse().map_err(|_| "Invalid full UI size".into()),
                    })
                    .collect::<Result<Vec<_>>>()?
            } else {
                parse_numbers(s).map_err(|error| format!("{error}: {k}={s:?} on {}", n.kind))?
            };
            if !fullscreen {
                for n in &mut v {
                    *n = f(*n);
                }
            }
            match k {
                "windowRect" => {
                    require(&v, 4)?;
                    v[2] = f(v[2] - v[0]);
                    v[3] = f(v[3] - v[1]);
                }
                "leftTopWH" => require(&v, 4)?,
                "leftTopTex" => {
                    require(&v, 2)?;
                    v.extend(n.presentation.layout.image.unwrap_or([100.; 2]));
                }
                "windowSize" | "clientSize" => {
                    require(&v, 2)?;
                    let (mut w, mut h) = (v[0], v[1]);
                    if k == "clientSize" && !frame.is_none() {
                        w = f(w + f(left + right));
                        h = f(h + f(top + bottom));
                    }
                    v = vec![0., 0., w, h];
                }
                _ => return Err("Unnormalized UI clientRect".into()),
            }
        } else {
            v = vec![0., 0., 10., 10.];
        }
        let size = matches!(selected, Some(("windowSize" | "clientSize", _)));
        let mut align = bits(n.s("align", ""));
        let pair = |name, default| -> Result<[f64; 2]> {
            let Some(raw) = n.a(name) else {
                return Ok(default);
            };
            let values = parse_numbers(raw)?;
            require(&values, 2)?;
            let rounded = [f(values[0]), f(values[1])];
            require(&rounded, 2)?;
            Ok(rounded)
        };
        if size {
            let a = pair("anchor", [1., 1.])?;
            if a == [1., 1.] {
                if align & 7 == 0 {
                    align |= 1
                }
                if align & 112 == 0 {
                    align |= 16
                }
            }
        }
        let adjust = pair("adjust", [0., 0.])?;
        let has_adjust = size || selected.is_some() && n.a("adjust").is_some();
        let w = f(natural[0].unwrap_or(v[2]));
        let h = f(natural[1].unwrap_or(v[3]));
        let coordinate = |position: f64, size: f64, extent: f64, bits: u32, adjust: f64| {
            if bits & 1 != 0 {
                adjust
            } else if bits & 2 != 0 {
                f(f(extent - size) - adjust)
            } else if bits & 4 != 0 {
                f((f(f(extent - size) * 0.5)).floor() + adjust)
            } else {
                position
            }
        };
        let x = coordinate(
            v[0],
            w,
            f(parent.w),
            align & 7,
            if has_adjust { adjust[0] } else { 0. },
        );
        let y = coordinate(
            v[1],
            h,
            f(parent.h),
            align >> 4 & 7,
            if has_adjust { adjust[1] } else { 0. },
        );
        Ok(Rect {
            x: parent.x + x,
            y: parent.y + y,
            w: f(x + w) - x,
            h: f(y + h) - y,
        })
    }

    pub fn arrange(
        &self,
        n: &Node,
        r: Rect,
        ids: &[u32],
        sizes: &[Rect],
    ) -> Result<Option<Arrangement>> {
        let mut a = Arrangement {
            rect: r,
            ..Default::default()
        };
        if ids.is_empty() {
            return Ok(Some(a));
        }
        if n.is("nativePopupMenu") {
            let mut cursor = 0.;
            for s in sizes {
                a.children.push(Rect {
                    x: 0.,
                    y: cursor,
                    w: r.w,
                    h: s.h,
                });
                cursor += s.h + self.defaults.taskbar.gap;
            }
            return Ok(Some(a));
        }
        if n.kind == "ViewportPanel" && matches!(n.a("scrollType"), Some("horizontal" | "vertical"))
        {
            a.children = sizes.to_vec();
            a.vertical = n.a("scrollType") == Some("vertical");
            a.max_scroll = sizes
                .iter()
                .map(|s| {
                    if a.vertical {
                        s.y + s.h - r.h
                    } else {
                        s.x + s.w - r.w
                    }
                })
                .fold(0., max);
            a.scrollable = true;
            a.view = Some(r);
            return Ok(Some(a));
        }
        if n.kind == "NativeTrackDifficulty" {
            let d = &self.defaults.track_card;
            let s = sizes[0];
            let h = s.h + d.extra_height - d.top;
            a.rect = Rect {
                x: r.x + d.left,
                y: r.y + d.top,
                w: s.w + d.extra_width - d.left,
                h,
            };
            a.children = vec![
                Rect {
                    x: d.label_x,
                    y: d.label_y,
                    ..s
                },
                Rect {
                    x: s.w + d.dot_x,
                    y: ((h - d.dot_height) * d.center).floor(),
                    w: d.dot_extent,
                    h: d.dot_height,
                },
            ];
            return Ok(Some(a));
        }
        if layout_class(&n.kind) == LayoutClass::Grid {
            let vertical = n.a("alignStyle") == Some("vertical");
            let (cols, mut rows) = grid_dimensions(n.n("alignSize", 3.), n.n("maxLine", 1.))?;
            if rows == 0. {
                rows = (ids.len() as f64 / cols).ceil();
            }
            let mut gap = n
                .nums("alignMargin", "2 2")?
                .into_iter()
                .map(f)
                .collect::<Vec<_>>();
            let mut m = n
                .nums("clientMargin", "3 3 3 3")?
                .into_iter()
                .map(f)
                .collect::<Vec<_>>();
            require(&gap, 2)?;
            require(&m, 4)?;
            let mut w = sizes.iter().map(|r| r.w).fold(f64::NEG_INFINITY, max);
            let mut h = sizes.iter().map(|r| r.h).fold(f64::NEG_INFINITY, max);
            if vertical {
                std::mem::swap(&mut w, &mut h);
                gap.swap(0, 1);
                m = vec![m[1], m[0], m[3], m[2]];
            }
            let count = ids.len() as f64;
            let width = min(count, cols) * w + (min(count, cols) - 1.) * gap[0] + m[0] + m[2];
            let height = max(1., min((count / cols).ceil(), rows)) * h
                + (max(1., min((count / cols).ceil(), rows)) - 1.) * gap[1]
                + m[1]
                + m[3];
            a.rect.w = if vertical { height } else { width };
            a.rect.h = if vertical { width } else { height };
            for i in 0..min(count, cols * rows) as usize {
                let x = m[0] + (i as f64 % cols) * (w + gap[0]);
                let y = m[1] + (i as f64 / cols).floor() * (h + gap[1]);
                a.children.push(if vertical {
                    Rect {
                        x: y,
                        y: x,
                        w: h,
                        h: w,
                    }
                } else {
                    Rect { x, y, w, h }
                });
            }
            return Ok(Some(a));
        }
        let tab = n.kind == "TabControl";
        let list = n.kind == "List";
        let flow = &n.presentation.layout.flow;
        if !tab && !list && !flow.configured {
            return Ok(None);
        }
        // List uses the embedded Viewport's vertical default; its read path
        // accepts an explicit scrollType.
        let vertical = flow.vertical
            || (tab || list) && n.a("scrollType").map_or(list, |axis| axis == "vertical");
        let m = n.nums(if tab { "tabMargin" } else { "listMargin" }, "0 0 0 0")?;
        let vm = if tab {
            n.nums("viewMargin", "0 0 0 0")?
        } else {
            vec![0.; 4]
        };
        require(&m, 4)?;
        require(&vm, 4)?;
        let gap = flow
            .gap
            .unwrap_or_else(|| n.n(if tab { "tabGap" } else { "listGap" }, 0.));
        let first_gap = flow.first_gap.unwrap_or(gap);
        let dim = if vertical { r.h } else { r.w };
        let item_extent = |s: &Rect| if vertical { s.h } else { s.w };
        let rigid_items = ((tab || list) && n.is("rigidScroll")).then(|| {
            sizes
                .iter()
                .enumerate()
                .map(|(index, size)| {
                    let length = f(item_extent(size));
                    let gap = if index == 0 && sizes.len() > 1 {
                        first_gap
                    } else {
                        gap
                    };
                    (length, f(length + f(gap)))
                })
                .collect::<Vec<_>>()
        });
        let used = if let Some(items) = &rigid_items {
            // Both rigid controls include the final gap in the scroll span.
            items.iter().fold(0., |sum, &(_, stride)| f(sum + stride))
        } else {
            sizes.iter().map(item_extent).sum::<f64>()
                + if sizes.len() > 1 {
                    first_gap + gap * (sizes.len() as f64 - 2.)
                } else {
                    0.
                }
        };
        let extent = dim - if vertical { m[1] + m[3] } else { m[0] + m[2] };
        let hide_when_fit = n.is("hideScrollAtNoScrollableArea") && used <= extent;
        let arrows =
            (tab || list) && !hide_when_fit && (used > extent || n.is("forceScrollVisible"));
        let size = if n.a("scrollButtonSize").is_some() {
            n.nums("scrollButtonSize", "")?
        } else {
            vec![n.n("scrollWidth", 0.), 0.]
        };
        require(&size, 2)?;
        let reserve = if arrows {
            size[usize::from(vertical)]
        } else {
            0.
        };
        let mut view = Rect {
            x: r.x + if vertical { 0. } else { reserve } - vm[0],
            y: r.y + if vertical { reserve } else { 0. } - vm[1],
            w: r.w - if vertical { 0. } else { reserve * 2. } + vm[0] + vm[2],
            h: r.h - if vertical { reserve * 2. } else { 0. } + vm[1] + vm[3],
        };
        if arrows {
            if vertical {
                let end = min(view.y + view.h, r.y + r.h - reserve);
                view.y = max(view.y, r.y + reserve);
                view.h = max(0., end - view.y)
            } else {
                let end = min(view.x + view.w, r.x + r.w - reserve);
                view.x = max(view.x, r.x + reserve);
                view.w = max(0., end - view.x)
            }
        }
        let start = max(
            reserve + if vertical { m[1] } else { m[0] },
            if vertical { view.y - r.y } else { view.x - r.x },
        );
        let end = min(
            dim - reserve - if vertical { m[3] } else { m[2] },
            if vertical {
                view.y + view.h - r.y
            } else {
                view.x + view.w - r.x
            },
        );
        let extent = max(0., end - start);
        a.max_scroll = max(0., used - extent);
        let rigid = rigid_items.as_ref().map(|items| {
            rigid_scroll(
                items,
                f(extent),
                (a.max_scroll > 0.)
                    .then(|| f(clamp(n.presentation.layout.scroll, 0., a.max_scroll))),
                a.max_scroll,
                tab,
                n.a("autoAlign") != Some("false"),
            )
        });
        let spread = flow.packing == FlowPacking::Spread;
        // TabControl centers the tabs selected for its visible run by half of
        // the unused extent when centered (or autoAlign without an explicit
        // leading/trailing viewAlign on the scroll axis). viewAlign applies to
        // the view margin.
        let view_align = bits(n.s("viewAlign", ""));
        let explicit_center = if vertical {
            view_align & 0x40 != 0
        } else {
            view_align & 4 != 0
        };
        let explicit_edge = if vertical {
            view_align & 0x30 != 0
        } else {
            view_align & 3 != 0
        };
        let center = flow.packing == FlowPacking::Center
            || tab && (explicit_center || n.is("autoAlign") && !explicit_edge);
        let origin = if flow.first_child_origin {
            Some(sizes[0])
        } else {
            None
        };
        let mut cursor = origin.map_or(
            start
                + if spread {
                    (extent - used) / (sizes.len() + 1) as f64
                } else if center {
                    max(0., extent - used) / 2.
                } else {
                    0.
                },
            |s| if vertical { s.y } else { s.x },
        );
        let mut rigid_start = 0.;
        for (index, s) in sizes.iter().enumerate() {
            let axis = if let (Some(items), Some((offset, _))) = (&rigid_items, &rigid) {
                let axis = start + f(rigid_start - offset);
                rigid_start = f(rigid_start + items[index].1);
                axis
            } else {
                let axis = cursor;
                cursor += item_extent(s);
                cursor += (if index == 0 { first_gap } else { gap })
                    + if spread {
                        (extent - used) / (sizes.len() + 1) as f64
                    } else {
                        0.
                    };
                axis
            };
            a.children.push(Rect {
                x: (if vertical && flow.configured {
                    origin.map_or((r.w - s.w) / 2., |o| o.x)
                } else if vertical {
                    (if tab { view.x - r.x } else { 0. }) + m[0]
                } else {
                    axis
                })
                .floor(),
                y: (if vertical {
                    axis
                } else {
                    origin.map_or((if tab { view.y - r.y } else { 0. }) + m[1], |o| o.y)
                })
                .floor(),
                w: s.w,
                h: s.h,
            });
        }
        a.rigid_visibility = rigid.map(|(_, visible)| visible);
        a.scrollable = tab || list;
        a.vertical = vertical;
        a.view = Some(view);
        Ok(Some(a))
    }

    pub fn scrollbar(&self, n: &Node, r: Rect) -> Result<BTreeMap<String, Rect>> {
        let vertical = n.a("scrollType") == Some("vertical");
        if !vertical && n.a("scrollType") != Some("horizon") {
            return Err("Invalid UI scrollbar direction".into());
        }
        let skins = &n.presentation.layout.scroll_frames;
        let axis = usize::from(vertical);
        let left = skins.previous[axis];
        let right = skins.next[axis];
        let dim = if vertical { r.h } else { r.w };
        let mut area = r;
        if vertical {
            area.y += left;
            area.h = max(0., dim - left - right)
        } else {
            area.x += left;
            area.w = max(0., dim - left - right)
        }
        let extent = n.n("scrollExtent", f64::NAN);
        let value = n.n("value", 0.);
        if !extent.is_finite() || extent < dim || !(0. ..=1.).contains(&value) {
            return Err("Invalid UI scrollbar extent/value".into());
        }
        let area_dim = if vertical { area.h } else { area.w };
        // ScrollBar clamps the proportional thumb span to the authored minimum
        // and track length.
        let thumb_min = n.n("minScrollButtonHeight", skins.thumb[axis]);
        let thumb = min(area_dim, max(thumb_min, (area_dim * dim / extent).floor()));
        let travel = max(0., area_dim - thumb);
        let mut previous = r;
        let mut next = r;
        let mut t = r;
        if vertical {
            previous.h = left;
            next.y += r.h - right;
            next.h = right;
            t.y = area.y + (value * travel).floor();
            t.h = thumb
        } else {
            previous.w = left;
            next.x += r.w - right;
            next.w = right;
            t.x = area.x + (value * travel).floor();
            t.w = thumb
        }
        Ok(BTreeMap::from([
            ("area".into(), area),
            ("previous".into(), previous),
            ("next".into(), next),
            ("thumb".into(), t),
        ]))
    }
}
