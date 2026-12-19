use super::text_wrap::{label_origin_y, origin, wrapped_text};
use super::{Batch, Context, PaintState};
use crate::tree::{Node, Rect};
use std::ops::Range;

/// Byte ranges in the visible UTF-8 text. Color directives take no layout space.
fn color_spans<'a>(source: &'a str, fill: &'a str) -> (String, Vec<(Range<usize>, &'a str)>) {
    let mut plain = String::new();
    let mut spans = Vec::new();
    let mut append = |s: &str, color| {
        if !s.is_empty() {
            let start = plain.len();
            plain.push_str(s);
            spans.push((start..plain.len(), color));
        }
    };
    let mut rest = source;
    while let Some((before, tag)) = rest.split_once("[color:") {
        let Some((color, after)) = tag.split_once(']') else {
            break;
        };
        let Some((value, tail)) = after.split_once("[/color]") else {
            break;
        };
        append(before, fill);
        append(value, color.trim());
        rest = tail;
    }
    append(rest, fill);
    (plain, spans)
}

impl PaintState {
    pub(super) fn color_label(
        &mut self,
        n: &Node,
        source: &str,
        rect: Rect,
        align: &str,
        fill: &str,
        outline: &str,
        ctx: Context,
        out: &mut Vec<Batch>,
    ) {
        let source = if n.is("literalText") {
            source.to_owned()
        } else {
            source.replace('|', "\n")
        };
        let (plain, spans) = color_spans(&source, fill);
        let width = if n.is("autoWrap") {
            rect.w
        } else {
            f64::INFINITY
        };
        let rows = wrapped_text(&plain, width, false, |s| n.measure(s));
        let gap = if n.is("multiLine") {
            n.n("lineGap", 0.)
        } else {
            0.
        };
        let height = rows.len() as f64 * (n.height() + gap) - gap;
        let mut y = label_origin_y(rect, height, align);
        let mut offset = 0;
        for row in rows {
            let end = offset + row.len();
            let (mut x, _) = origin(rect, n.measure(&row), n.height(), align);
            let first = spans.partition_point(|(range, _)| range.end <= offset);
            for (range, color) in &spans[first..] {
                if range.start >= end {
                    break;
                }
                let run = &plain[offset.max(range.start)..end.min(range.end)];
                let advance = n.measure(run);
                self.text(n, run, x, y, advance, color, outline, ctx, out);
                x += advance;
            }
            offset = end + usize::from(plain.as_bytes().get(end) == Some(&b'\n'));
            y += n.height() + gap;
        }
    }
}
