use super::primitives::{add_batch, compose};
use super::{Batch, Context, PaintState};
use crate::tree::{bits, parse_numbers, require, Node, Rect, Result};
use crate::tree_source::FrameSource;
use serde_json::json;

pub fn lines(n: &Node, text: &str, width: f64) -> Vec<String> {
    wrapped_lines(n, &text.replace('|', "\n"), width, false)
}

fn wrapped_lines(n: &Node, content: &str, width: f64, skip_wrapped_spaces: bool) -> Vec<String> {
    wrapped_text(content, width, skip_wrapped_spaces, |text| n.measure(text))
}

pub fn wrapped_text(
    content: &str,
    width: f64,
    skip_wrapped_spaces: bool,
    measure: impl Fn(&str) -> f64,
) -> Vec<String> {
    let mut lines = vec![String::new()];
    wrap_rows(
        content.chars(),
        '\n',
        ' ',
        width,
        skip_wrapped_spaces,
        |c| Ok::<_, std::convert::Infallible>(measure(&c.to_string())),
        |symbol| match symbol {
            Some(c) => lines.last_mut().unwrap().push(c),
            None => lines.push(String::new()),
        },
    )
    .unwrap();
    lines
}

pub fn wrap_rows<T: Copy + PartialEq, E>(
    content: impl IntoIterator<Item = T>,
    newline: T,
    space: T,
    width: f64,
    skip_wrapped_spaces: bool,
    mut advance: impl FnMut(T) -> std::result::Result<f64, E>,
    mut emit: impl FnMut(Option<T>),
) -> std::result::Result<(), E> {
    let mut used = 0.;
    let mut wrapped = false;
    let mut empty = true;
    for symbol in content {
        if symbol == newline {
            emit(None);
            used = 0.;
            wrapped = true;
            empty = true;
            continue;
        }
        let step = advance(symbol)?;
        if !empty && used + step > width {
            emit(None);
            used = 0.;
            wrapped = true;
            empty = true;
        }
        if skip_wrapped_spaces && wrapped && empty && symbol == space {
            continue;
        }
        emit(Some(symbol));
        used += step;
        empty = false;
    }
    Ok(())
}

pub fn tooltip_text(
    n: &Node,
    r: Rect,
    client: Rect,
    text: &str,
) -> Result<(Rect, Vec<String>, f64, [f64; 2])> {
    let m = n.nums("marginRect", "0 0 0 0")?;
    require(&m, 4)?;
    Ok(tooltip_geometry(
        r,
        client,
        &m,
        n.is("multiLine"),
        n.is("autoWrap"),
        n.is("literalText"),
        n.n("lineGap", 1.),
        n.height(),
        n.is("showEmoticon"),
        text,
        |text| n.measure(text),
    ))
}

pub fn tooltip_geometry(
    r: Rect,
    client: Rect,
    m: &[f64],
    multiline: bool,
    wrap: bool,
    literal: bool,
    line_gap: f64,
    font_height: f64,
    emoticon: bool,
    text: &str,
    measure: impl Fn(&str) -> f64,
) -> (Rect, Vec<String>, f64, [f64; 2]) {
    let bounds = Rect {
        x: client.x + m[0],
        y: client.y + m[1],
        w: client.w - m[0] - m[2],
        h: client.h - m[1] - m[3],
    };
    let gap = if multiline { line_gap } else { 0. };
    let content = text.replace('\r', "");
    let content = if literal {
        content
    } else {
        content.replace('|', "\n")
    };
    let rows = if multiline && wrap {
        wrapped_text(&content, bounds.w, true, &measure)
    } else {
        content.split('\n').map(str::to_owned).collect()
    };
    // Text measurement uses the outer origin before margins and frame insets.
    let text_height = font_height + (rows.len() - 1) as f64 * (font_height + gap);
    let height =
        text_height + if multiline { bounds.y - r.y } else { 0. } + m[1] + m[3] + r.h - client.h;
    let width = rows.iter().map(|row| measure(row)).fold(0., f64::max)
        + if emoticon { 14. } else { 0. }
        + m[0]
        + m[2]
        + r.w
        - client.w;
    (bounds, rows, gap, [width, height])
}

pub(super) fn elide(n: &Node, text: &str, width: f64) -> String {
    if n.measure(text) <= width {
        return text.to_owned();
    }
    let mut s = text.to_owned();
    while !s.is_empty() && n.measure(&format!("{}…", s)) > width {
        s.pop();
    }
    s.push('…');
    s
}

/// Native Label vertical alignment: top skips centring; bottom and vcenter
/// only move the run when the authored rect is strictly taller than the text.
/// Smaller/negative rects keep their top edge instead of centring in a
/// negative height. Horizontal alignment still centres inside x1..x2 even
/// when the authored width is negative.
pub(super) fn label_origin_y(rect: Rect, h: f64, align: &str) -> f64 {
    let bits = bits(align);
    let diff = rect.h - h;
    let offset = if bits & 0x10 != 0 || diff <= 0. {
        0.
    } else if bits & 0x20 != 0 {
        diff
    } else if bits & 0x40 != 0 {
        (diff / 2.).floor()
    } else {
        0.
    };
    (rect.y + offset).floor()
}

pub(super) fn origin(r: Rect, w: f64, h: f64, align: &str) -> (f64, f64) {
    let bits = bits(align);
    (
        (r.x + if bits & 4 != 0 {
            ((r.w - w) / 2.).floor()
        } else if bits & 2 != 0 {
            r.w - w
        } else {
            0.
        })
        .floor(),
        (r.y + if bits & 64 != 0 {
            ((r.h - h) / 2.).floor()
        } else if bits & 32 != 0 {
            r.h - h
        } else {
            0.
        })
        .floor(),
    )
}

pub(super) fn color(source: &str) -> String {
    let v = source
        .split_whitespace()
        .map(str::parse::<f64>)
        .collect::<std::result::Result<Vec<_>, _>>();
    if let Ok(v) = v {
        if v.len() == 4 {
            return format!("rgba({},{},{},{})", v[1], v[2], v[3], v[0] / 255.);
        }
    }
    source.to_owned()
}

pub(super) fn caption_rect(frame: Option<&FrameSource>, r: Rect, x: f64, y: f64) -> Rect {
    let [left, right, top, _] = frame.map_or([0.; 4], FrameSource::border);
    Rect {
        x: r.x + left + x,
        y: r.y + y - 1.,
        w: r.w - left - right,
        h: top,
    }
}

pub(super) fn caption_band(
    n: &Node,
    frame: Option<&FrameSource>,
    r: Rect,
    y: f64,
    top: f64,
    bottom: f64,
) -> Result<Rect> {
    // The frame caption band is trimmed to the frame. An authored captionRect
    // replaces it, and captionPos.y offsets it.
    if let Some(authored) = n.a("captionRect") {
        let edges = parse_numbers(authored)?;
        require(&edges, 4)?;
        return Ok(Rect {
            x: r.x + edges[0],
            y: r.y + edges[1] + y - 1.,
            w: edges[2] - edges[0],
            h: edges[3] - edges[1],
        });
    }
    let mut band = caption_rect(frame, r, 0., y + top);
    band.h -= top + bottom;
    Ok(band)
}

impl PaintState {
    pub(super) fn label(
        &mut self,
        n: &Node,
        s: &str,
        r: Rect,
        align: &str,
        fill: &str,
        outline: &str,
        ctx: Context,
        literal: bool,
        line_gap: f64,
        prefix: &str,
        prefix_color: &str,
        out: &mut Vec<Batch>,
    ) {
        if s.is_empty() {
            return;
        }
        let s = if literal {
            s.to_owned()
        } else {
            s.replace('|', "\n")
        };
        let lines = s.split('\n').collect::<Vec<_>>();
        let mut y = label_origin_y(
            Rect {
                x: 0.,
                y: r.y,
                w: 0.,
                h: r.h,
            },
            lines.len() as f64 * n.height() + (lines.len() - 1) as f64 * line_gap,
            align,
        );
        for line in lines {
            let used = n.measure(line);
            let (x, _) = origin(
                Rect {
                    x: r.x,
                    y,
                    w: r.w,
                    h: n.height(),
                },
                used,
                n.height(),
                align,
            );
            if literal && !prefix.is_empty() && line.starts_with(prefix) {
                let width = n.measure(prefix);
                self.text(n, prefix, x, y, width, prefix_color, outline, ctx, out);
                self.text(
                    n,
                    &line[prefix.len()..],
                    x + width,
                    y,
                    used - width,
                    fill,
                    outline,
                    ctx,
                    out,
                );
            } else {
                self.text(n, line, x, y, used, fill, outline, ctx, out);
            }
            y += n.height() + line_gap;
        }
    }

    pub(super) fn text(
        &mut self,
        n: &Node,
        s: &str,
        x: f64,
        y: f64,
        width: f64,
        fill: &str,
        outline: &str,
        ctx: Context,
        out: &mut Vec<Batch>,
    ) {
        if s.is_empty() || width == 0. || n.height() == 0. {
            return;
        }
        let render = n
            .presentation
            .text
            .font_name
            .as_deref()
            .unwrap_or_else(|| n.s("textRender", "default"));
        if self.desktop {
            let visible = s.split('\0').next().unwrap_or_default();
            if visible.is_empty() {
                return;
            }
            let extra =
                json!({"font":render,"text":visible,"fill":color(fill),"outline":color(outline)});
            let key = format!("@text:{extra}");
            let Some(source) = self.sources.get(&key) else {
                self.requests
                    .entry(key.clone())
                    .or_insert_with(|| json!({"kind":"textSource","key":key,"extra":extra}));
                return;
            };
            if source.color[3] == 0. {
                return;
            }
            let w = if width > 0. {
                width.min(source.w)
            } else {
                source.w
            };
            if let Some(bytes) = crate::quads::encode(
                [x, y, w, source.h],
                ctx.matrix,
                [0., 0., 1., 1.],
                [1., 1., 1., ctx.alpha],
                ctx.clip.array(),
            ) {
                add_batch(out, source.image, 0, super::QuadDepth::None, &bytes);
            }
            return;
        }
        let extra =
            json!({"node":n.id,"font":render,"text":s,"fill":color(fill),"outline":color(outline)});
        if ctx.animated {
            if ctx.clip.w == 0. || ctx.clip.h == 0. || ctx.alpha == 0. {
                return;
            }
            // Keep the raster key independent of the motion, screen position,
            // clip and opacity. Apply those values when emitting the quads.
            let scale = ctx.ratio;
            let base = json!({
                "kind": "text",
                "source": "",
                "args": [0., 0., width],
                "matrix": [scale, 0., 0., scale, 0., 0.],
                "clip": [0., 0., 16384., 16384.],
                "alpha": 1.0,
                "extra": extra
            });
            let key = serde_json::to_string(&base).unwrap();
            if let Some(blocks) = self.raster_blocks(&key) {
                let inverse_scale = 1. / scale;
                let projection = compose(ctx.matrix, [inverse_scale, 0., 0., inverse_scale, x, y]);
                let clip = [
                    ctx.clip.x.floor() as f32,
                    ctx.clip.y.floor() as f32,
                    (ctx.clip.x + ctx.clip.w).ceil() as f32,
                    (ctx.clip.y + ctx.clip.h).ceil() as f32,
                ];
                let alpha = ctx.alpha as f32;
                for block in blocks.iter() {
                    let mut bytes = block.bytes.clone();
                    for row in bytes.chunks_exact_mut(crate::quads::STRIDE) {
                        let matrix = std::array::from_fn(|i| {
                            f64::from_le_bytes(row[32 + i * 8..40 + i * 8].try_into().unwrap())
                        });
                        for (slot, v) in row[32..80]
                            .chunks_exact_mut(8)
                            .zip(compose(projection, matrix))
                        {
                            slot.copy_from_slice(&v.to_le_bytes());
                        }
                        let a = f32::from_le_bytes(row[108..112].try_into().unwrap()) * alpha;
                        row[108..112].copy_from_slice(&a.to_le_bytes());
                        for (slot, v) in row[112..128].chunks_exact_mut(4).zip(clip) {
                            slot.copy_from_slice(&v.to_le_bytes());
                        }
                    }
                    add_batch(out, block.image, block.premultiplied, block.depth, &bytes);
                }
            } else {
                self.request(key, base, out);
            }
            return;
        }
        self.raster("text", "", vec![x, y, width], ctx, extra, out);
    }
}
