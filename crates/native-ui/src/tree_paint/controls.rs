use super::panels_and_captions::{
    bitmap_uv, combo_rect, default_bitmap_uv, focus_card_state, notification_blink,
};
use super::primitives::{compose, f, transformed};
use super::{Batch, Context, PaintBarrier, PaintState, QuadDepth};
use crate::tree::{
    bits, clamp, frame_client, parse_numbers, require, Layout, Node, Rect, Result, Tree,
};
use crate::tree_animation::{character_panel, control_sample, panel_text};

impl PaintState {
    fn icon_token(n: &Node, state: u32) -> Option<String> {
        if let Some(icon) = n.a("icon") {
            if !icon.contains('(') {
                return Some(icon.to_owned());
            }
            let keys = ["Normal", "Focus", "Select", "Disable"];
            let wanted = keys.get(state as usize).unwrap_or(&"Normal");
            let mut normal = None;
            let mut found = None;
            for token in icon.split(';') {
                let Some((key, value)) = token.split_once('(') else {
                    continue;
                };
                let Some(value) = value.strip_suffix(')') else {
                    continue;
                };
                if key == "Normal" {
                    normal = Some(value.to_owned())
                }
                if key == *wanted {
                    found = Some(value.to_owned())
                }
            }
            return found.or(normal);
        }
        let set = n.a("iconSetRecur").or(n.a("iconSet"))?;
        let at = set.rfind('@').unwrap_or(set.len());
        Some(format!(
            "{}{}{}{}",
            &set[..at],
            n.s("iconInfix", "_"),
            state + 1,
            &set[at..]
        ))
    }

    fn image_state(s: &str, state: u32) -> String {
        let at = s.rfind('@').unwrap_or(s.len());
        format!("{}{}{}", &s[..at], state, &s[at..])
    }

    fn state(&self, n: &Node, input: [u32; 3]) -> u32 {
        let [hover, pressed, focus] = input;
        let edit = n.kind == "Edit";
        let choice = n.presentation.choice;
        if edit || choice {
            return (if edit {
                n.a("enable") == Some("false")
            } else {
                !n.presentation.action || n.a("enable") == Some("false")
            }) as u32;
        }
        let owner = n.presentation.scroll_owner;
        if n.a("scrollPart") == Some("thumb") && owner != 0 {
            return if pressed == owner {
                2
            } else if hover == owner {
                1
            } else {
                0
            };
        }
        if n.kind == "PlaneCheckButton" {
            return n.is("selected") as u32;
        }
        if n.presentation.button
            && n.a("enable") == Some("false")
            && n.a("canDisable") != Some("false")
            && n.a("autoLoadNoDisable").is_none()
        {
            return 3;
        }
        // TabSelectorVertNoShadow and TabSelectorVert text tabs use the disabled
        // (3) frame as their selected state, not the clicked (2) frame, keeping
        // the light seamless bottom edge.
        if n.is("selected")
            && matches!(
                n.a("frame"),
                Some("TabSelectorVertNoShadow" | "TabSelectorVert")
            )
        {
            return 3;
        }
        let source = n.presentation.hover_state_source;
        if source != 0 {
            return u32::from(hover == source);
        }
        if n.is("selected") || pressed == n.id {
            2
        } else if hover == n.id
            || n.presentation.button && focus == n.id
            || n.is("nativeChoiceFocus")
            || n.is("nativeMenuItem") && focus == n.id
        {
            1
        } else {
            0
        }
    }

    pub(super) fn node(
        &mut self,
        t: &Tree,
        l: &Layout,
        time: f64,
        out: &mut Vec<Batch>,
        barriers: &mut Vec<PaintBarrier>,
        segments: &mut Vec<Vec<Batch>>,
    ) -> Result<()> {
        let n = &t.nodes[&l.node];
        if l.tooltip_source
            .is_some_and(|owner| owner != t.tooltip_target)
        {
            return Ok(());
        }
        let (elapsed, control_opacity) = if let Some(id) = l.control_window {
            let Some((elapsed, opacity)) = control_sample(&t.nodes[&id], time)? else {
                return Ok(());
            };
            (Some(elapsed), opacity)
        } else {
            (None, 1.)
        };
        let fade = l
            .fade_window
            .and_then(|id| t.fade_starts.get(&id).copied().flatten())
            .map(|start| ((time - start) / 150.).clamp(0., 1.));
        let opacity = control_opacity * fade.unwrap_or(1.) * n.n("hudOpacity", 1.);
        if n.presentation.skip_paint || n.a("hudSkipPaint") == Some("true") {
            return Ok(());
        }
        let base = n.frame();
        let ratio = t.frame[4];
        let root = compose(
            [ratio, 0., 0., ratio, t.frame[5] * ratio, t.frame[6] * ratio],
            [1., 0., 0., 1., l.horizontal, 0.],
        );
        let mut matrix = l
            .projection
            .map_or(root, |p| compose(root, [p.sx, 0., 0., p.sy, p.ox, p.oy]));
        let mut clip = Rect {
            x: 0.,
            y: 0.,
            w: t.frame[2],
            h: t.frame[3],
        };
        if let Some(c) = l.clip {
            clip = clip.intersect(transformed(root, l.projection.map_or(c, |p| p.display(c))));
        }
        let r = l.rect;
        let barrier = |kind, matrix| PaintBarrier {
            node: n.id,
            kind,
            viewport: transformed(matrix, r).array(),
            clip: clip.array(),
            source_size: [r.w, r.h],
        };
        if n.presentation.owner {
            segments.push(std::mem::take(out));
            barriers.push(barrier(0, matrix));
            return Ok(());
        }
        if let (Some(elapsed), Some(panel)) = (elapsed, &n.animation_inputs.panel) {
            let [x, y] = panel.sample(elapsed)?;
            if x == 0. || y == 0. {
                return Ok(());
            }
            matrix = compose(
                matrix,
                [
                    x,
                    0.,
                    0.,
                    y,
                    (r.x + r.w / 2.) * (1. - x),
                    (r.y + r.h / 2.) * (1. - y),
                ],
            );
        }
        if let Some(observation) = &mut self.bitmap_observation {
            observation.node = n.id;
        }
        let ctx = Context {
            observe_bitmap: self.bitmap_observation.is_some(),
            matrix,
            clip,
            alpha: opacity,
            animated: l.animated_motion || fade.is_some(),
            ratio,
            depth: if n.is("hudDepthMask") {
                QuadDepth::DashboardMask
            } else if n.is("hudRetainedPaint") {
                QuadDepth::Dashboard
            } else {
                QuadDepth::None
            },
        };
        if let Some(values) = t.slots.0.get(&n.id) {
            let origin = crate::slots::origin(n);
            for slot in values.chunks_exact(15) {
                let dest = crate::slots::panel_rect(
                    t,
                    r,
                    &[
                        slot[3] - origin[0],
                        slot[4] - origin[1],
                        slot[5] - origin[0],
                        slot[6] - origin[1],
                    ],
                )?;
                let key = n.presentation.image("slot").unwrap_or_default();
                self.image(
                    key,
                    Rect {
                        x: slot[11],
                        y: slot[12],
                        w: slot[13] - slot[11],
                        h: slot[14] - slot[12],
                    },
                    dest,
                    ctx,
                    false,
                    out,
                );
                if slot[1] != 0.
                    && (t.slots.1.get(&n.id).copied().unwrap_or(false) || slot[2] != 0.)
                {
                    let token = format!(
                        "item{}{}",
                        if slot[2] < 0. { "d" } else { "" },
                        slot[2].abs()
                    );
                    let key = n.presentation.image(&token).unwrap_or_default();
                    let [w, h] = n.presentation.image_size(&token);
                    let dest = crate::slots::panel_rect(
                        t,
                        r,
                        &[
                            slot[7] - origin[0],
                            slot[8] - origin[1],
                            slot[9] - origin[0],
                            slot[10] - origin[1],
                        ],
                    )?;
                    self.image(key, Rect { x: 0., y: 0., w, h }, dest, ctx, false, out);
                }
            }
        }

        let mut state = self.state(n, t.interaction);
        if let Some(period) = n
            .a("scrollArrowBlink")
            .filter(|_| n.presentation.scroll_owner != 0)
        {
            let period = period
                .parse::<u32>()
                .map_err(|_| "Invalid scroll arrow blink period")?;
            if period == 0 {
                return Err("Invalid scroll arrow blink period".into());
            }
            // TabControl advances one shared blink phase per update and
            // highlights only directions with content still to scroll.
            let clock = self
                .scroll_arrow_blink
                .entry(n.presentation.scroll_owner)
                .or_default();
            let now = time.trunc().rem_euclid(4294967296.) as u32;
            if now.wrapping_sub(clock.0) >= period {
                *clock = (now, !clock.1);
            }
            if state == 0 && clock.1 && n.is("scrollArrowCanAdvance") {
                state = 1;
            }
        }
        if let Some(period) = n.a("nativeNoticeBlink") {
            let period = period
                .parse::<u32>()
                .map_err(|_| "Invalid notice blink period")?;
            let enabled = n.a("nativeNoticeBlinkEnabled") == Some("true");
            let epoch = n
                .n("nativeNoticeBlinkEpoch", 0.)
                .trunc()
                .rem_euclid(4294967296.) as u32;
            if period == 0 {
                return Err("Invalid notice blink period".into());
            }
            let highlight = n.n("nativeNoticeHighlight", 1.);
            if !highlight.is_finite() || highlight < 0. || highlight > 4. || highlight.fract() != 0.
            {
                return Err("Invalid notice blink highlight".into());
            }
            state = if n.a("nativeNoticeAbsolute") == Some("true") {
                if enabled
                    && state == 0
                    && ((time.trunc().rem_euclid(4294967296.) as u32) / period) % 2 == 1
                {
                    highlight as u32
                } else {
                    state
                }
            } else {
                notification_blink(
                    self.notice_blink.entry(n.id).or_default(),
                    state,
                    period,
                    epoch,
                    time,
                    enabled,
                    highlight as u32,
                )
            };
        }
        // TabButton swaps TabSelectorNoShadow to TabSelector on selection and
        // paints TabSelector's Normal (0) frame while icons still use Select (2).
        let frame_state =
            if crate::tree_source::selected_tab(n) && n.a("frame") == Some("TabSelectorNoShadow") {
                0
            } else {
                state as usize
            };
        let frame = n
            .presentation
            .frames
            .get(frame_state)
            .and_then(Option::as_ref)
            .or(base);
        let client_rect = frame_client(frame, r);
        let empty_tooltip = n.kind == "ToolTipWindow"
            && n.presentation.text.display.trim().is_empty()
            && n.children.is_empty();
        if let Some(frame) = frame.filter(|_| n.a("paintFrame") != Some("false") && !empty_tooltip)
        {
            let alpha = if n.kind == "ToolTipWindow" {
                n.nums("color", "255")?.first().copied().unwrap_or(255.) / 255.
            } else {
                1.
            };
            let alpha = alpha * opacity;
            self.frame(n, frame, r, Context { alpha, ..ctx }, out);
            if n.kind == "ToolTipWindow" && n.a("regStyle").is_some() {
                let leg = n.presentation.leg.as_ref();
                let pos = n.s("regPos", "right").to_lowercase();
                let offsets = n.nums("regPosv", "0 0")?;
                require(&offsets, 2)?;
                let c = n.client(r);
                let [w, h] = leg.map_or([0.; 2], |frame| frame.client_extent);
                let dest = Rect {
                    x: c.x + offsets[0] + if pos.contains("right") { c.w - w } else { 0. },
                    y: offsets[1]
                        + if pos.starts_with("up") {
                            r.y - h + t.defaults.tooltip.upper_seam
                        } else {
                            c.y + c.h + t.defaults.tooltip.lower_offset
                        },
                    w,
                    h,
                };
                if let Some(leg) = leg {
                    self.frame(n, leg, dest, Context { alpha, ..ctx }, out);
                }
            }
        }
        if let Some(backing) = &n.presentation.backing {
            self.frame(n, backing, frame_client(base, r), ctx, out);
        }
        if n.kind == "Edit" && n.a("enable") != Some("false") {
            // Authored Edits default textBgColor to transparent black; the
            // skin frame or page art owns the interior. Only an explicit
            // non-transparent textBgColor fills the client.
            if let Some(bg) = n.a("textBgColor") {
                if bg != "none" && bg.split_whitespace().next() != Some("0") {
                    self.fill(bg, client_rect, ctx, out);
                }
            }
        }
        let ton = matches!(n.kind.as_str(), "TonPanel" | "TonCharPanel");
        if let Some(color) = n.a("color") {
            if !ton && !matches!(n.kind.as_str(), "ToolTipWindow" | "ImageBoard") {
                let rect = if n.presentation.viewport_backdrop && t.frame[7] != 0. {
                    Rect {
                        x: -t.frame[5],
                        y: -t.frame[6],
                        w: t.frame[2] / ratio,
                        h: t.frame[3] / ratio,
                    }
                } else {
                    r
                };
                self.fill(color, rect, ctx, out);
            }
        }
        if n.kind == "ImageBoard" {
            if let Some(token) = n.a("image") {
                self.image_board(n, token, r, ctx, out)?;
            }
        }
        if n.kind == "ImageBoardButton" {
            // ImageBoardButton owns four state boards, each drawn through the
            // ImageBoard tile path.
            if let Some(stem) = n.a("autoLoadImageBoard") {
                self.image_board(n, &Self::image_state(stem, state + 1), r, ctx, out)?;
            }
        }
        let hovered = t.interaction[0] == n.id;
        let selected = n.is("selected");
        if n.is("useBackgroundFocusTex") && focus_card_state(n, hovered) == 0 {
            // FocusCard creates a lower z-order panel and shows it in hovered
            // state 0.
            if let Some((token, key)) = n
                .a("focusedTexture")
                .and_then(|token| n.presentation.image(token).map(|key| (token, key)))
            {
                let [w, h] = n.presentation.image_size(token);
                let dest = if let Some(edges) = n.a("focuseWindowRect") {
                    let edges = parse_numbers(edges)?;
                    require(&edges, 4)?;
                    Rect {
                        x: r.x + edges[0],
                        y: r.y + edges[1],
                        w: edges[2] - edges[0],
                        h: edges[3] - edges[1],
                    }
                } else {
                    r
                };
                self.image(key, Rect { x: 0., y: 0., w, h }, dest, ctx, false, out);
            }
        }
        let rider_texture = (n.kind == "RiderCard")
            .then(|| n.a("autoMultiTexture"))
            .flatten()
            .map(|stem| {
                // RiderCard switches texture by focus-card state and falls back
                // to the ordinary texture when a state is missing.
                let token = Self::image_state(stem, u32::from(focus_card_state(n, hovered)) + 1);
                if n.presentation.image(&token).is_some() {
                    token
                } else {
                    Self::image_state(stem, 2)
                }
            });
        let transient_check_image = n.dialect.image_check.as_deref().and_then(|stem| {
            let suffix = if n.a("enable") == Some("false") {
                5
            } else if t.interaction[1] == n.id {
                3 + u32::from(selected)
            } else {
                return None;
            };
            let image = Self::image_state(stem, suffix);
            n.presentation.image(&image).is_some().then_some(image)
        });
        let token = if let Some(image) = transient_check_image.as_deref() {
            Some(image)
        } else if let Some(image) = rider_texture.as_deref() {
            Some(image)
        } else if selected {
            n.a("selectedTexture").or(n.a("texture"))
        } else {
            n.a("texture")
        };
        let key = token.and_then(|k| n.presentation.image(k));
        let character = character_panel(&n.kind);
        if let Some(key) = key {
            let [w, h] = n.presentation.image_size(token.unwrap());
            if character {
                let glyphs = panel_text(n, elapsed)?;
                self.characters(n, key, w, h, r, ctx, glyphs, out)?;
            } else if n.kind == "Graduation" {
                self.graduation(n, key, w, h, r, ctx, out)?;
            } else if r.w != 0. && r.h != 0. {
                let authored_uv = bitmap_uv(n, hovered);
                let unstretched_check = authored_uv.is_none()
                    && n.dialect.image_check.is_some()
                    && w > 0.
                    && h > 0.
                    && (w < r.w || h < r.h);
                let mut v = authored_uv
                    .map(parse_numbers)
                    .transpose()?
                    .unwrap_or_else(|| {
                        default_bitmap_uv(n, hovered, t.interaction[1] == n.id, r, w, h)
                    });
                require(&v, 4)?;
                let mut c = ctx;
                let mut dest = if unstretched_check {
                    Rect {
                        x: r.x,
                        y: r.y,
                        w: w.min(r.w),
                        h: h.min(r.h),
                    }
                } else {
                    r
                };
                dest.x += n.n("hudOffsetX", 0.);
                if n.a("hudFillX").is_some() {
                    let ratio = n.n("hudFillX", 1.);
                    dest.w *= ratio;
                    v[2] = v[0] + (v[2] - v[0]) * ratio;
                }
                if n.a("hudFillY").is_some() {
                    let ratio = n.n("hudFillY", 1.);
                    dest.y += dest.h * (1. - ratio);
                    dest.h *= ratio;
                    v[1] = v[3] - (v[3] - v[1]) * ratio;
                }
                if n.is("flip") {
                    c.matrix[4] += c.matrix[0] * (r.x + r.w);
                    c.matrix[5] += c.matrix[1] * (r.x + r.w);
                    c.matrix[0] *= -1.;
                    c.matrix[1] *= -1.;
                    dest.x = 0.;
                }
                let src = Rect {
                    x: v[0],
                    y: v[1],
                    w: v[2] - v[0],
                    h: v[3] - v[1],
                };
                if let Some(tint) = n.a("hudTint") {
                    self.tinted_image(key, src, dest, Some(tint), c, out);
                } else {
                    self.image(key, src, dest, c, ton || n.is("hudRetainedPaint"), out);
                }
            }
        }
        let mut icon_state = if n.animation_inputs.icon.is_none() {
            state
        } else {
            n.animation.icon_state
        };
        if let Some(period) = n.a("idleBlink") {
            if n.kind == "StateButton" && n.a("iconSetRecur").or(n.a("iconSet")).is_some() {
                let period = period
                    .parse::<u32>()
                    .map_err(|_| "Invalid UI idle period")?;
                let clock = self.blink.entry(n.id).or_default();
                let enabled = n.a("idleBlinkEnabled") != Some("false");
                let epoch = n.n("idleBlinkEpoch", 0.).trunc().rem_euclid(4294967296.) as u32;
                icon_state = notification_blink(clock, state, period, epoch, time, enabled, 4);
            }
        }
        if let Some(icon) = Self::icon_token(n, icon_state) {
            if let Some(key) = n.presentation.image(&icon) {
                let size = n.presentation.image_size(&icon);
                let dims = n.presentation.icon_size.unwrap_or(size);
                let v = n.nums("iconPos", "0 0")?;
                require(&v, 2)?;
                let frame = n
                    .presentation
                    .frames
                    .first()
                    .and_then(Option::as_ref)
                    .or(base);
                let c = frame_client(frame, r);
                let mut dest = Rect {
                    x: c.x + v[0],
                    y: c.y + v[1],
                    w: dims[0],
                    h: dims[1],
                };
                let b = bits(n.s("iconAlign", ""));
                let align = |pos: f64, size: f64, extent: f64, b: u32| {
                    if b & 1 != 0 {
                        0.
                    } else if b & 2 != 0 {
                        f(f(extent - size) - 0.)
                    } else if b & 4 != 0 {
                        f(f(f(extent - size) * 0.5).floor() + 0.)
                    } else {
                        pos
                    }
                };
                dest.x = c.x + align(v[0], f(dest.w), f(c.w), b & 7);
                dest.y = c.y + align(v[1], f(dest.h), f(c.h), b >> 4 & 7);
                dest.w = f((dest.x - c.x) + f(dest.w)) - (dest.x - c.x);
                dest.h = f((dest.y - c.y) + f(dest.h)) - (dest.y - c.y);
                if let Some([x, y, scale_x, scale_y]) = n.animation.icon_motion {
                    dest.x += x;
                    dest.y += y;
                    dest.w *= scale_x;
                    dest.h *= scale_y;
                }
                self.image(
                    key,
                    Rect {
                        x: 0.,
                        y: 0.,
                        w: size[0],
                        h: size[1],
                    },
                    dest,
                    ctx,
                    false,
                    out,
                );
            }
        }
        if let Some(images) = n.a("autoLoadImage").or(n.a("autoLoadNoDisable")) {
            let ordinary = if n.kind == "BlinkButton" && n.a("hudBlink") == Some("true") {
                Self::image_state(images, 5)
            } else {
                Self::image_state(images, state + 1)
            };
            let token = if crate::tree_source::selected_tab(n) {
                n.a("activeButtonImage").unwrap_or(&ordinary)
            } else {
                &ordinary
            };
            if let Some(key) = n.presentation.image(token) {
                let [w, h] = n.presentation.image_size(token);
                let s = Rect { x: 0., y: 0., w, h };
                let dest = match (n.kind.as_str(), n.a("useOrgImageRect")) {
                    // ImageButton centers the authored image in the window
                    // when useOrgImageRect is true, or uses the client rect
                    // when it is explicitly false.
                    ("ImageButton", Some("true")) => Rect {
                        x: r.x + (r.w - s.w) / 2.,
                        y: r.y + (r.h - s.h) / 2.,
                        ..s
                    },
                    ("ImageButton", Some("false")) => client_rect,
                    _ => Rect {
                        x: r.x,
                        y: r.y,
                        ..s
                    },
                };
                self.image(key, s, dest, ctx, false, out);
            }
        }
        if n.kind == "ImageButton" {
            if let Some(dir) = n.a("arrowDir").filter(|dir| !dir.is_empty()) {
                // ImageButton centers common_icon_{dir} at its authored
                // dimensions and applies the per-state tint.
                let token = format!("common_icon_{dir}");
                if let Some(key) = n.presentation.image(&token) {
                    let [w, h] = n.presentation.image_size(&token);
                    let s = Rect { x: 0., y: 0., w, h };
                    let dest = Rect {
                        x: r.x + ((r.w - s.w) / 2.).floor(),
                        y: r.y + ((r.h - s.h) / 2.).floor(),
                        ..s
                    };
                    let color = match state {
                        1 => n.a("overArrowColor").or(n.a("arrowColor")),
                        2 => n.a("clickedArrowColor").or(n.a("arrowColor")),
                        3 => n.a("disabledArrowColor").or(n.a("arrowColor")),
                        _ => n.a("arrowColor"),
                    };
                    self.tinted_image(key, s, dest, color, ctx, out);
                }
            }
        }
        if n.presentation.choice {
            let disabled = !n.presentation.action || n.a("enable") == Some("false");
            let state = if disabled {
                3
            } else if t.interaction[1] == n.id {
                2
            } else if t.interaction[0] == n.id {
                1
            } else {
                0
            };
            if let Some(frame) = n
                .presentation
                .combo_frames
                .get(state)
                .and_then(Option::as_ref)
            {
                let bounds = combo_rect(n, r, base, frame, &t.defaults.combo_box)?;
                self.frame(n, frame, bounds, ctx, out);
            }
        }
        let text = n.presentation.text.display.as_str();
        if !text.is_empty() && !character {
            self.node_text(
                t,
                n,
                r,
                frame,
                state,
                Context {
                    alpha: opacity * clamp(n.n("textOpacity", 1.), 0., 1.),
                    ..ctx
                },
                out,
            )?;
        }
        if n.kind == "Edit" {
            segments.push(std::mem::take(out));
            barriers.push(barrier(1, matrix));
        }
        if n.presentation.paint_node {
            segments.push(std::mem::take(out));
            barriers.push(barrier(2, matrix));
        }
        Ok(())
    }
}

#[cfg(test)]
mod pause_button_state_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn state_button_uses_original_normal_focus_press_and_disabled_frames() {
        let button = Node::parse(&json!({
            "id": 17,
            "kind": "StateButton",
            "attrs": [["iconSet", "btn_singleAgain@zz"]],
            "children": [],
            "meta": {"button": true, "action": true}
        }))
        .unwrap();
        let paint = PaintState::default();

        assert_eq!(paint.state(&button, [0, 0, 0]), 0);
        assert_eq!(PaintState::icon_token(&button, 0).as_deref(), Some("btn_singleAgain_1@zz"));
        assert_eq!(paint.state(&button, [0, 0, 17]), 1);
        assert_eq!(PaintState::icon_token(&button, 1).as_deref(), Some("btn_singleAgain_2@zz"));
        assert_eq!(paint.state(&button, [17, 17, 0]), 2);
        assert_eq!(PaintState::icon_token(&button, 2).as_deref(), Some("btn_singleAgain_3@zz"));

        let disabled = Node::parse(&json!({
            "id": 17,
            "kind": "StateButton",
            "attrs": [["iconSet", "btn_singleAgain@zz"], ["enable", "false"]],
            "children": [],
            "meta": {"button": true, "action": true}
        }))
        .unwrap();
        assert_eq!(paint.state(&disabled, [0, 0, 17]), 3);
        assert_eq!(PaintState::icon_token(&disabled, 3).as_deref(), Some("btn_singleAgain_4@zz"));
    }
}
