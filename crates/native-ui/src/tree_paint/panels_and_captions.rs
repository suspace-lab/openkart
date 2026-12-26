use super::primitives::f;
use super::text_wrap::{caption_band, caption_rect, elide, lines, origin, tooltip_text};
use super::{Batch, Context, PaintState};
use crate::tree::{bits, frame_client, min, parse_numbers, require, Node, Rect, Result, Tree};
use crate::tree_source::FrameSource;

pub(super) fn bitmap_uv(node: &Node, hovered: bool) -> Option<&str> {
    let state_rect = if node.a("enable") == Some("false") {
        node.a("disabledUv").or_else(|| node.a("disableUv"))
    } else if node.is("selected") {
        if hovered {
            node.a("selectedFocusedUv").or(node.a("selectedUv"))
        } else {
            node.a("selectedUv")
        }
    } else {
        None
    };
    state_rect
        .or_else(|| node.a(if hovered { "focusedUv" } else { "ordinaryUv" }))
        .or_else(|| node.a("uvRect"))
}

pub(super) fn focus_card_state(node: &Node, hovered: bool) -> u8 {
    // FocusCard enters at states 0/2 and leaves at 1/3; disable uses state 4.
    if node.a("enable") == Some("false") {
        4
    } else {
        2 * u8::from(node.is("selected")) + u8::from(!hovered)
    }
}

pub(super) fn default_bitmap_uv(
    node: &Node,
    hovered: bool,
    pressed: bool,
    rect: Rect,
    width: f64,
    height: f64,
) -> Vec<f64> {
    if !matches!(node.kind.as_str(), "FocusCard" | "GarageCard" | "RiderCard") || height != rect.h {
        return vec![0., 0., width, height];
    }
    let cells = width / rect.w;
    if !(2. ..=5.).contains(&cells) || cells.fract() != 0. {
        return vec![0., 0., width, height];
    }
    // Missing cells reuse cell 0.
    let index = if node.kind == "GarageCard" && pressed && node.a("enable") != Some("false") {
        2.
    } else {
        f64::from(focus_card_state(node, hovered))
    };
    let x = if index < cells { index * rect.w } else { 0. };
    vec![x, 0., x + rect.w, height]
}

pub(super) fn notification_blink(
    clock: &mut [u32; 4],
    state: u32,
    period: u32,
    epoch: u32,
    time: f64,
    enabled: bool,
    highlight: u32,
) -> u32 {
    if !enabled {
        *clock = [state, state, epoch, epoch];
        return state;
    }
    if clock[3] != epoch {
        *clock = [state, state, epoch, epoch];
    }
    if state != clock[0] {
        clock[1] = state;
    }
    let now = time.trunc().rem_euclid(4294967296.) as u32;
    if (state == 0 || state == 3) && now.wrapping_sub(clock[2]) > period {
        clock[1] = if clock[1] == 0 { highlight } else { 0 };
        clock[2] = now;
    }
    if state == 3 {
        clock[1] = 3;
    }
    clock[0] = state;
    clock[1]
}

fn native_button_text_color<'a>(
    node: &'a Node,
    state: u32,
    policy: Option<&'a crate::tree::ButtonTextDefaults>,
) -> Option<&'a str> {
    let policy = policy?;
    let tab = crate::tree_source::is_tab_button(&node.kind);
    if !(tab
        || matches!(
            node.kind.as_str(),
            "ImageButton" | "TextButton" | "BlinkButton"
        ))
    {
        return None;
    }
    // TextButton writes the four text colors; TabButton replaces the hover
    // color and installs its own active brush.
    if crate::tree_source::selected_tab(node) {
        return node.a("actAltTextColor").or(policy.tab_active.as_deref());
    }
    let key = [
        "textColor",
        "altTextColor",
        "clickedTextColor",
        "disabledTextColor",
    ][state as usize];
    node.a(key).or_else(|| {
        if tab && state == 1 {
            policy.tab_hover.as_deref()
        } else {
            policy.colors[state as usize].as_deref()
        }
    })
}

pub(super) fn combo_rect(
    n: &Node,
    r: Rect,
    frame: Option<&FrameSource>,
    button_frame: &FrameSource,
    defaults: &crate::tree::ComboDefaults,
) -> Result<Rect> {
    let c = frame_client(frame, r);
    if let Some(s) = n.a("dropDownButtonRect") {
        let v = parse_numbers(s)?;
        require(&v, 4)?;
        return Ok(Rect {
            x: c.x + v[0],
            y: c.y + v[1],
            w: v[2] - v[0],
            h: v[3] - v[1],
        });
    }
    if n.kind == "ComboBox" {
        // ComboBox sizes the drop-down arrow from the natural client extent
        // plus the corresponding side or caption strips.
        let w = button_frame.client.w + button_frame.left.w + button_frame.right.w;
        let h = button_frame.client.h + button_frame.caption.h + button_frame.bottom.h;
        return Ok(Rect {
            x: c.x + c.w - w,
            y: c.y + (c.h - h) / 2.,
            w,
            h,
        });
    }
    if n.kind != "MacComboBox" {
        return Ok(Rect {
            x: c.x + c.w - c.h,
            y: c.y,
            w: c.h,
            h: c.h,
        });
    }
    let width = defaults.width;
    let edge = defaults.edge_inset;
    let height = defaults.default_height;
    match n.s("dropDownButtonAlign", "right") {
        "left" => Ok(Rect {
            x: r.x + edge,
            y: c.y - edge,
            w: width,
            h: r.h - edge,
        }),
        "right" => Ok(Rect {
            x: r.x + r.w - edge - width,
            y: c.y - edge,
            w: width,
            h: r.h - edge,
        }),
        _ => Ok(Rect {
            x: c.x,
            y: c.y,
            w: width,
            h: height,
        }),
    }
}

impl PaintState {
    pub(super) fn characters(
        &mut self,
        n: &Node,
        key: &str,
        w: f64,
        h: f64,
        r: Rect,
        ctx: Context,
        text: &str,
        out: &mut Vec<Batch>,
    ) -> Result<()> {
        let g = &n.presentation.character;
        let text = if n.presentation.digit_roll.is_none() {
            text
        } else {
            ""
        };
        let glyphs = text.chars().map(|c| c as u32 as f64).collect::<Vec<_>>();
        let mut v = vec![
            g.left,
            g.top,
            g.right,
            g.glyph_width,
            g.glyph_height,
            g.glyph_x,
            g.glyph_y,
            g.space_offset,
            g.center_align as u8 as f64,
            g.right_align as u8 as f64,
            g.row_width,
            0.,
            w,
            h,
            text.encode_utf16().count() as f64,
            glyphs.len() as f64,
            g.glyphs.len() as f64,
        ];
        v.extend(glyphs);
        v.extend(g.glyphs.iter().copied().map(f64::from));
        let dashboard = n.is("hudRetainedPaint");
        let quads = if dashboard && matches!(n.a("name"), Some("kmh" | "kmh2" | "kmh3")) {
            crate::presentation::speed_character_rects(&v)
        } else {
            crate::presentation::character_rects(&v)
        }
        .map_err(|_| "Invalid UI character geometry")?;
        let Some(roll) = &n.presentation.digit_roll else {
            for q in quads.chunks_exact(9) {
                self.image(
                    key,
                    Rect {
                        x: q[5],
                        y: q[6],
                        w: q[7],
                        h: q[8],
                    },
                    Rect {
                        x: r.x + q[1],
                        y: r.y + q[2],
                        w: q[3] - q[1],
                        h: q[4] - q[2],
                    },
                    ctx,
                    dashboard || n.kind == "TonCharPanel",
                    out,
                );
            }
            return Ok(());
        };
        let roll = roll.as_ref().map_err(|error| *error)?;
        let build = |previous: bool| -> Result<Vec<f64>> {
            let glyphs = roll
                .iter()
                .map(|v| -> Result<f64> {
                    let index = if previous { v.previous } else { v.current };
                    if n.kind == "TpBoard" {
                        // TpBoard advances through the authored glyph table,
                        // including any glyph after the ten decimal digits.
                        let count = g.glyphs.len() as f64;
                        let index = if previous {
                            index.rem_euclid(count)
                        } else {
                            index
                        };
                        if index.fract() == 0. && (0. ..count).contains(&index) {
                            return Ok(f64::from(g.glyphs[index as usize]));
                        }
                    } else {
                        let number = if previous { (index + 10.) % 10. } else { index };
                        if number.fract() == 0. && (0. ..=9.).contains(&number) {
                            return Ok(f64::from(b'0' + number as u8));
                        }
                    }
                    Err("Invalid digit roll character".into())
                })
                .collect::<Result<Vec<_>>>()?;
            let mut input = v[..17].to_vec();
            input[14] = glyphs.len() as f64;
            input[15] = glyphs.len() as f64;
            input.extend(glyphs);
            input.extend(g.glyphs.iter().copied().map(f64::from));
            crate::presentation::character_rects(&input)
                .map_err(|_| "Invalid digit roll layout".into())
        };
        let previous = build(true)?;
        let current = build(false)?;
        if previous.len() != roll.len() * 9 || current.len() != roll.len() * 9 {
            return Err("Invalid digit roll layout".into());
        }
        let fw = g.glyph_width;
        let fh = g.glyph_height;
        for (i, q) in current.chunks_exact(9).enumerate() {
            let old = &previous[i * 9..i * 9 + 9];
            let offset = roll[i].offset;
            let top = offset.trunc();
            let bottom = f(fh - offset).trunc();
            if top > 0. && top <= fh {
                self.image(
                    key,
                    Rect {
                        x: old[5],
                        y: old[6] + fh - top,
                        w: fw,
                        h: top,
                    },
                    Rect {
                        x: r.x + q[1],
                        y: r.y + q[2],
                        w: fw,
                        h: top,
                    },
                    ctx,
                    false,
                    out,
                );
            }
            if bottom > 0. && bottom <= fh {
                self.image(
                    key,
                    Rect {
                        x: q[5],
                        y: q[6],
                        w: fw,
                        h: bottom,
                    },
                    Rect {
                        x: r.x + q[1],
                        y: r.y + q[2] + fh - bottom,
                        w: fw,
                        h: bottom,
                    },
                    ctx,
                    false,
                    out,
                );
            }
        }
        Ok(())
    }

    pub(super) fn graduation(
        &mut self,
        n: &Node,
        key: &str,
        w: f64,
        h: f64,
        r: Rect,
        ctx: Context,
        out: &mut Vec<Batch>,
    ) -> Result<()> {
        let g = &n.presentation.graduation;
        let value = n.n("defaultVal", 0.);
        let p = crate::presentation::graduation(&[
            g.width,
            g.height,
            g.min_degree,
            g.max_degree,
            g.min_value,
            g.max_value,
            g.axis_x,
            g.axis_y,
            value,
        ])
        .map_err(|_| "Invalid UI graduation")?;
        let gw = g.width;
        let gh = g.height;
        let local = [
            (p[4] - p[0]) / gw,
            (p[5] - p[1]) / gw,
            (p[2] - p[0]) / gh,
            (p[3] - p[1]) / gh,
            r.x + p[0],
            r.y + p[1],
        ];
        let m = ctx.matrix;
        let matrix = [
            m[0] * local[0] + m[2] * local[1],
            m[1] * local[0] + m[3] * local[1],
            m[0] * local[2] + m[2] * local[3],
            m[1] * local[2] + m[3] * local[3],
            m[0] * local[4] + m[2] * local[5] + m[4],
            m[1] * local[4] + m[3] * local[5] + m[5],
        ];
        let [left, top, right, bottom] = g.uv;
        self.image(
            key,
            Rect {
                x: left * w,
                y: top * h,
                w: (right - left) * w,
                h: (bottom - top) * h,
            },
            Rect {
                x: 0.,
                y: 0.,
                w: gw,
                h: gh,
            },
            Context { matrix, ..ctx },
            true,
            out,
        );
        Ok(())
    }

    pub(super) fn node_text(
        &mut self,
        t: &Tree,
        n: &Node,
        r: Rect,
        frame: Option<&FrameSource>,
        state: u32,
        mut ctx: Context,
        out: &mut Vec<Batch>,
    ) -> Result<()> {
        let caption = n.kind == "CaptionWindow";
        let policy = &t.defaults.caption;
        let band_insets = policy.band_insets.filter(|_| caption);
        let button_style = n
            .dialect
            .themed_text_button
            .then(|| crate::tree_source::BUTTON_TEXT_STATES.get(state as usize))
            .flatten();
        let staged_node = n.for_text_state(state as usize);
        let n = staged_node.as_ref().unwrap_or(n);
        let fill = button_style
            .and_then(|(_, fill, _)| n.a(fill))
            .or_else(|| (button_style.is_some() && n.kind == "ImageButton").then_some("black"))
            .or_else(|| native_button_text_color(n, state, t.defaults.button_text.as_ref()))
            .or_else(|| {
                crate::tree_source::is_tab_button(&n.kind)
                    .then(|| {
                        let color = if crate::tree_source::selected_tab(n) {
                            "actAltTextColor"
                        } else {
                            "altTextColor"
                        };
                        n.a(color)
                    })
                    .flatten()
            })
            .or_else(|| caption.then(|| n.a("captionColor")).flatten())
            .or_else(|| {
                n.dialect
                    .image_check
                    .is_some()
                    .then(|| {
                        if n.is("selected") {
                            n.a("checkedTextColor")
                        } else {
                            n.a("uncheckedTextColor")
                        }
                    })
                    .flatten()
            })
            .or(n.a("textColor"))
            .or(n.a("stateTextColor"))
            .or(n.a("staticTextColor"))
            .unwrap_or(if caption { "white" } else { "black" });
        let outline = button_style
            .and_then(|(_, _, outline)| n.a(outline))
            .or_else(|| (button_style.is_some() && n.kind == "ImageButton").then_some("black"))
            .or_else(|| caption.then(|| n.a("captionColor2")).flatten())
            .or(n.a("textColor2"))
            .unwrap_or("black");
        // Fixed framed Labels share Node::content_client with layout and
        // surface reporting: text paint uses the authored rectangle instead of
        // an extra frame-border inset. Auto-sized labels and explicit dialect
        // clientRect overrides still resolve through the same node client.
        let mut c = if matches!(n.kind.as_str(), "Label" | "ColorLabel") {
            n.client(r)
        } else {
            frame_client(frame, r)
        };
        let mut align = if caption {
            let a = bits(
                n.a("textAlign")
                    .or_else(|| band_insets.and_then(|_| n.a("captionAlign")))
                    .or(n.a(&policy.align_attribute))
                    .unwrap_or("center"),
            );
            format!(
                "{};vcenter",
                if a & 1 != 0 {
                    "left"
                } else if a & 2 != 0 {
                    "right"
                } else {
                    "hcenter"
                }
            )
        } else {
            n.a("textAlign")
                .or(n.a("stateTextAlign"))
                .unwrap_or(
                    if n.presentation.button
                        && ((n.kind != "ImageButton" && n.dialect.image_check.is_none())
                            || n.a("textPos")
                                .or(n.a("stateTextPos"))
                                .or(n.a("stringPos"))
                                .is_none())
                    {
                        "center"
                    } else {
                        ""
                    },
                )
                .to_owned()
        };
        let mut s = n.presentation.text.display.clone();
        let offset = if caption && n.a("dialogCaptionPosOffset").is_some() {
            let pos = n.nums("dialogCaptionPosOffset", "0 0")?;
            require(&pos, 2)?;
            [pos[0], pos[1]]
        } else if policy
            .frames
            .iter()
            .any(|frame| frame.as_deref() == n.a("frame"))
        {
            policy.offset
        } else {
            [0., 0.]
        };
        let pos = n.nums("captionPos", "0 0")?;
        require(&pos, 2)?;
        let caption_x = offset[0]
            + if n.a("dialogCaptionPosOffset").is_some() {
                pos[0]
            } else {
                0.
            };
        if caption && band_insets.is_none() && n.is("useCaptionLabel") && frame.is_some() {
            let used = n.measure(&s);
            let margin = n.n("captionLabelMargin", 0.);
            let span = caption_rect(frame, r, 0., 0.);
            let b = bits(
                n.a("textAlign")
                    .or(n.a(&policy.align_attribute))
                    .unwrap_or("center"),
            );
            let a = if b & 1 != 0 {
                "left;vcenter"
            } else if b & 2 != 0 {
                "right;vcenter"
            } else {
                "hcenter;vcenter"
            };
            let (x, _) = origin(span, used, n.height(), a);
            let label = Rect {
                x: x + frame.map_or(0., |frame| frame.border()[0]) / 2. - margin + caption_x,
                y: r.y
                    + frame.map_or(0., |frame| frame.border()[2])
                    + pos[1]
                    + offset[1]
                    + policy.label_offset_y,
                w: used + margin * 2.,
                h: policy.label_height,
            };
            let bg = n.presentation.caption_bg.as_ref();
            if let Some(bg) = bg {
                self.frame(n, bg, label, ctx, out);
            }
            c = frame_client(bg, label);
            align = "center".into();
            if n.is("ellipsis") {
                s = elide(n, &s, label.w)
            } else if n.is("autoWrap") {
                s = lines(n, &s, label.w).join(if n.is("literalText") { "\n" } else { "|" });
            }
        } else {
            let button = n.presentation.button;
            let tooltip = if n.uses_tooltip_text() {
                Some(tooltip_text(n, r, frame_client(n.frame(), r), &s)?)
            } else {
                None
            };
            if let Some((bounds, _, _, _)) = &tooltip {
                c = *bounds;
            } else if caption && frame.is_some() {
                c = if let Some(insets) = band_insets {
                    caption_band(n, frame, r, pos[1], insets[0], insets[1])?
                } else {
                    caption_rect(frame, r, caption_x, pos[1] + offset[1])
                };
            } else {
                let v = n
                    .a("textPos")
                    .or(n.a("stateTextPos"))
                    .or(n.a("stringPos"))
                    .or(n.a("captionPos"))
                    .unwrap_or("0 0");
                let pos = parse_numbers(v)?;
                require(&pos, 2)?;
                let b = bits(&align);
                let xa = button && (b & 7) != 0;
                let ya = button && (b & 112) != 0;
                c = Rect {
                    x: if caption || button && !xa { r.x } else { c.x }
                        + if xa { 0. } else { pos[0] },
                    y: if caption || button && !ya { r.y } else { c.y }
                        + if ya { 0. } else { pos[1] },
                    w: if caption { r.w } else { c.w },
                    h: if caption { 0. } else { c.h },
                };
            }
            if matches!(n.kind.as_str(), "Label" | "ColorLabel") && !n.uses_tooltip_text() {
                let margin = n.nums("marginRect", "0 0 0 0")?;
                require(&margin, 4)?;
                c.x += margin[0];
                c.y += margin[1];
                c.w -= margin[0] + margin[2];
                c.h -= margin[1] + margin[3];
            }
            if n.is("clipText") {
                let [a, b, cc, d, e, f] = ctx.matrix;
                let xs = [
                    a * c.x + cc * c.y + e,
                    a * (c.x + c.w) + cc * (c.y + c.h) + e,
                ];
                let ys = [b * c.x + d * c.y + f, b * (c.x + c.w) + d * (c.y + c.h) + f];
                ctx.clip = ctx.clip.intersect(Rect {
                    x: min(xs[0], xs[1]),
                    y: min(ys[0], ys[1]),
                    w: (xs[1] - xs[0]).abs(),
                    h: (ys[1] - ys[0]).abs(),
                });
            }
            if n.kind == "ColorLabel" {
                self.color_label(n, &s, c, &align, fill, outline, ctx, out);
                return Ok(());
            }
            if let Some((_, rows, gap, _)) = tooltip {
                self.label(
                    n,
                    &rows.join("\n"),
                    c,
                    &align,
                    fill,
                    outline,
                    ctx,
                    true,
                    gap,
                    n.s("textPrefix", ""),
                    n.s("prefixColor", fill),
                    out,
                );
                return Ok(());
            } else if n.is("ellipsis") {
                s = elide(n, &s, c.w)
            } else if n.is("autoWrap") {
                s = lines(n, &s, c.w).join(if n.is("literalText") { "\n" } else { "|" });
            }
            if caption && band_insets.is_none() {
                c.h = frame.map_or(0., |frame| frame.border()[2]);
            }
        }
        // Label advances by the font height plus the authored line gap.
        let line_gap = if n.kind == "Label" && n.is("multiLine") {
            n.n("lineGap", 0.)
        } else {
            0.
        };
        self.label(
            n,
            &s,
            c,
            &align,
            fill,
            outline,
            ctx,
            n.is("literalText"),
            line_gap,
            n.s("textPrefix", ""),
            n.s("prefixColor", fill),
            out,
        );
        Ok(())
    }
}
