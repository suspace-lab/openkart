use super::{Batch, Context, PaintState, Source};
use crate::tree::{clamp, frame_client, max, min, parse_numbers, require, Node, Rect, Result};
use crate::tree_source::FrameSource;
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub(super) fn f(n: f64) -> f64 {
    n as f32 as f64
}

pub(super) fn round(n: f64) -> f64 {
    let r = n.trunc();
    let fraction = n - r;
    if fraction >= 0.5 {
        r + 1.
    } else if fraction < -0.5 {
        r - 1.
    } else {
        r
    }
}

pub(super) fn compose(a: [f64; 6], b: [f64; 6]) -> [f64; 6] {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

pub(super) fn transformed(m: [f64; 6], r: Rect) -> Rect {
    let points = [
        (r.x, r.y),
        (r.x + r.w, r.y),
        (r.x + r.w, r.y + r.h),
        (r.x, r.y + r.h),
    ];
    let mut x0 = f64::INFINITY;
    let mut x1 = f64::NEG_INFINITY;
    let mut y0 = f64::INFINITY;
    let mut y1 = f64::NEG_INFINITY;
    for (x, y) in points {
        let a = m[0] * x + m[2] * y + m[4];
        let b = m[1] * x + m[3] * y + m[5];
        x0 = min(x0, a);
        x1 = max(x1, a);
        y0 = min(y0, b);
        y1 = max(y1, b);
    }
    Rect {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    }
}

// ImageBoard::setImage splits the decoded image into 512px tiles.
// adaptWindowSize shrinks each axis against the tile extent and applies the
// factor to both endpoints of that tile in image space.
pub(super) fn image_board_tiles(
    width: u32,
    height: u32,
    window: Rect,
    adapt: bool,
) -> impl Iterator<Item = (Rect, Rect)> {
    const TILE: u32 = 512;
    (0..height).step_by(TILE as usize).flat_map(move |top| {
        (0..width).step_by(TILE as usize).map(move |left| {
            let src = Rect {
                x: left as f64,
                y: top as f64,
                w: (width - left).min(TILE) as f64,
                h: (height - top).min(TILE) as f64,
            };
            let sx = if adapt {
                (window.w as f32 / src.w as f32).clamp(0., 1.)
            } else {
                1.
            };
            let sy = if adapt {
                (window.h as f32 / src.h as f32).clamp(0., 1.)
            } else {
                1.
            };
            let x = (src.x as f32 * sx) as f64;
            let y = (src.y as f32 * sy) as f64;
            let target = Rect {
                x: window.x + x,
                y: window.y + y,
                w: ((src.x + src.w) as f32 * sx) as f64 - x,
                h: ((src.y + src.h) as f32 * sy) as f64 - y,
            };
            (src, target)
        })
    })
}

pub(super) fn add_batch(
    out: &mut Vec<Batch>,
    image: u32,
    pm: u32,
    depth: super::QuadDepth,
    bytes: &[u8],
) {
    if let Some(last) = out.last_mut() {
        if last.image == image
            && last.premultiplied == pm
            && last.depth == depth
            && last.bytes.len() + bytes.len() <= 64 * 128
        {
            last.bytes.extend(bytes);
            return;
        }
    }
    out.push(Batch {
        image,
        premultiplied: pm,
        depth,
        bytes: bytes.to_vec(),
    });
}

fn push_quad(out: &mut Vec<Batch>, source: &Source, ctx: Context, r: Rect, uv: [f64; 4]) {
    if r.w == 0. || r.h == 0. || ctx.clip.w == 0. || ctx.clip.h == 0. || ctx.alpha == 0. {
        return;
    }
    let mut bytes = [0; crate::quads::STRIDE];
    for (slot, v) in bytes[..80]
        .chunks_exact_mut(8)
        .zip([r.x, r.y, r.w, r.h].into_iter().chain(ctx.matrix))
    {
        slot.copy_from_slice(&v.to_le_bytes());
    }
    let u0 = (source.x + uv[0] * source.w) / source.iw;
    let u1 = (source.x + uv[2] * source.w) / source.iw;
    let mut v0 = (source.y + uv[1] * source.h) / source.ih;
    let mut v1 = (source.y + uv[3] * source.h) / source.ih;
    if source.premultiplied != 0 && !source.top_down {
        v0 = 1. - v0;
        v1 = 1. - v1;
    }
    for (slot, v) in bytes[80..].chunks_exact_mut(4).zip([
        u0,
        v0,
        u1,
        v1,
        source.color[0],
        source.color[1],
        source.color[2],
        source.color[3] * ctx.alpha,
        ctx.clip.x.floor(),
        ctx.clip.y.floor(),
        (ctx.clip.x + ctx.clip.w).ceil(),
        (ctx.clip.y + ctx.clip.h).ceil(),
    ]) {
        slot.copy_from_slice(&(v as f32).to_le_bytes());
    }
    add_batch(out, source.image, source.premultiplied, ctx.depth, &bytes);
}

impl PaintState {
    fn observe_bitmap(&mut self, src: Rect, dest: Rect, ctx: Context) {
        if !ctx.observe_bitmap
            || ctx.alpha <= 0.
            || transformed(ctx.matrix, dest).intersect(ctx.clip).w <= 0.
            || transformed(ctx.matrix, dest).intersect(ctx.clip).h <= 0.
        {
            return;
        }
        if let Some(observation) = &mut self.bitmap_observation {
            let [a, b, c, d, _, _] = ctx.matrix;
            observation.samples.extend([
                observation.node as f64,
                src.w.abs(),
                src.h.abs(),
                dest.w.abs() * a.hypot(b),
                dest.h.abs() * c.hypot(d),
            ]);
        }
    }

    pub(super) fn image_board(
        &mut self,
        n: &Node,
        token: &str,
        r: Rect,
        ctx: Context,
        out: &mut Vec<Batch>,
    ) -> Result<()> {
        let Some(image) = n.presentation.image(token) else {
            return Ok(());
        };
        let Some(mut source) = self.source(image, None) else {
            return Ok(());
        };
        if let Some(color) = n.a("color") {
            let v = parse_numbers(color)?;
            require(&v, 4)?;
            source.color = [v[1], v[2], v[3], v[0]].map(|channel| clamp(channel / 255., 0., 1.));
        }
        for (src, dest) in image_board_tiles(
            source.w as u32,
            source.h as u32,
            r,
            n.presentation.adapt_board,
        ) {
            self.observe_bitmap(src, dest, ctx);
            push_quad(
                out,
                &source,
                ctx,
                dest,
                [
                    src.x / source.w,
                    src.y / source.h,
                    (src.x + src.w) / source.w,
                    (src.y + src.h) / source.h,
                ],
            );
        }
        Ok(())
    }

    pub(super) fn tinted_image(
        &mut self,
        key: &str,
        src: Rect,
        r: Rect,
        color: Option<&str>,
        ctx: Context,
        out: &mut Vec<Batch>,
    ) {
        let Some(mut source) = self.source(key, None) else {
            return;
        };
        if src.w <= 0. || src.h <= 0. || r.w <= 0. || r.h <= 0. {
            return;
        }
        if let Some(color) = color {
            if let Ok(v) = parse_numbers(color) {
                if v.len() >= 4 {
                    source.color =
                        [v[1], v[2], v[3], v[0]].map(|channel| clamp(channel / 255., 0., 1.));
                }
            }
        }
        let crop = src.intersect(Rect {
            x: 0.,
            y: 0.,
            w: source.w,
            h: source.h,
        });
        if crop.w == 0. || crop.h == 0. {
            return;
        }
        let dest = Rect {
            x: r.x + (crop.x - src.x) * r.w / src.w,
            y: r.y + (crop.y - src.y) * r.h / src.h,
            w: crop.w * r.w / src.w,
            h: crop.h * r.h / src.h,
        };
        self.observe_bitmap(crop, dest, ctx);
        push_quad(
            out,
            &source,
            ctx,
            dest,
            [
                crop.x / source.w,
                crop.y / source.h,
                (crop.x + crop.w) / source.w,
                (crop.y + crop.h) / source.h,
            ],
        );
    }

    pub(super) fn invalidate_allocations(&mut self, invalid: &BTreeSet<u32>) -> bool {
        if invalid.contains(&0) {
            let changed = self.cache.len() != 0 || !self.sources.is_empty();
            self.cache = Default::default();
            self.sources.clear();
            return changed;
        }
        let before = self.sources.len();
        self.sources
            .retain(|_, source| !invalid.contains(&source.allocation));
        self.cache.invalidate(invalid) || before != self.sources.len()
    }

    pub(super) fn request(&mut self, key: String, value: Value, out: &mut Vec<Batch>) {
        if let Some(blocks) = self.raster_blocks(&key) {
            for b in blocks.iter() {
                add_batch(out, b.image, b.premultiplied, b.depth, &b.bytes)
            }
        } else {
            self.requests.entry(key.clone()).or_insert_with(|| {
                let mut v = value;
                v["key"] = Value::String(key);
                v
            });
        }
    }

    pub(super) fn raster(
        &mut self,
        kind: &str,
        source: &str,
        args: Vec<f64>,
        ctx: Context,
        extra: Value,
        out: &mut Vec<Batch>,
    ) {
        let value = json!({"kind":kind,"source":source,"args":args,"matrix":ctx.matrix,"clip":ctx.clip.array(),"alpha":ctx.alpha,"extra":extra});
        let key = serde_json::to_string(&value).unwrap();
        self.request(key, value, out);
    }

    pub(super) fn source(&mut self, key: &str, style: Option<&str>) -> Option<Source> {
        if let Some(s) = self.sources.get(key) {
            return Some(s.clone());
        }
        self.requests.entry(key.to_owned()).or_insert_with(||json!({"kind":if style.is_some(){"solid"}else{"source"},"key":key,"source":key,"style":style}));
        None
    }

    pub(super) fn image(
        &mut self,
        key: &str,
        mut src: Rect,
        mut r: Rect,
        ctx: Context,
        resident: bool,
        out: &mut Vec<Batch>,
    ) {
        let Some(source) = self.source(key, None) else {
            return;
        };
        if src.w == 0. || src.h == 0. || r.w == 0. || r.h == 0. {
            return;
        }
        let [a, b, c, d, e, f] = ctx.matrix;
        let integer = |n: f64| (n - round(n)).abs() < 1e-7;
        if !resident
            && !ctx.animated
            && (b != 0.
                || c != 0.
                || ![
                    a * r.w / src.w,
                    d * r.h / src.h,
                    a * r.x + e,
                    d * r.y + f,
                    a * (r.x + r.w) + e,
                    d * (r.y + r.h) + f,
                ]
                .iter()
                .all(|n| integer(*n)))
        {
            self.observe_bitmap(src, r, ctx);
            if self.desktop {
                if source.color[3] > 0. {
                    if let Some(bytes) = crate::quads::encode_image(
                        [src.x, src.y, src.w, src.h, r.x, r.y, r.w, r.h],
                        ctx.matrix,
                        ctx.clip.array(),
                        ctx.alpha,
                        source.w,
                        source.h,
                    ) {
                        add_batch(out, source.image, 0, super::QuadDepth::None, &bytes);
                    }
                }
                return;
            }
            self.raster(
                "image",
                key,
                [src.x, src.y, src.w, src.h, r.x, r.y, r.w, r.h].to_vec(),
                ctx,
                Value::Null,
                out,
            );
            return;
        }
        if src.w < 0. {
            src.x += src.w;
            src.w = -src.w
        }
        if src.h < 0. {
            src.y += src.h;
            src.h = -src.h
        }
        if r.w < 0. {
            r.x += r.w;
            r.w = -r.w
        }
        if r.h < 0. {
            r.y += r.h;
            r.h = -r.h
        }
        let crop = if ctx.depth != super::QuadDepth::None {
            // Keep authored UV edges for the dashboard's resident sampler.
            src
        } else {
            src.intersect(Rect {
                x: 0.,
                y: 0.,
                w: source.w,
                h: source.h,
            })
        };
        if crop.w == 0. || crop.h == 0. {
            return;
        }
        let dest = Rect {
            x: r.x + (crop.x - src.x) * r.w / src.w,
            y: r.y + (crop.y - src.y) * r.h / src.h,
            w: crop.w * r.w / src.w,
            h: crop.h * r.h / src.h,
        };
        self.observe_bitmap(crop, dest, ctx);
        push_quad(
            out,
            &source,
            ctx,
            dest,
            [
                crop.x / source.w,
                crop.y / source.h,
                (crop.x + crop.w) / source.w,
                (crop.y + crop.h) / source.h,
            ],
        );
    }

    pub(super) fn fill(&mut self, style: &str, r: Rect, ctx: Context, out: &mut Vec<Batch>) {
        let style = super::text_wrap::color(style);
        let key = format!("@solid:{}", style);
        let Some(s) = self.source(&key, Some(&style)) else {
            return;
        };
        let [a, b, c, d, e, f] = ctx.matrix;
        let integer = |n: f64| (n - round(n)).abs() < 1e-7;
        if !self.desktop
            && ctx.depth == super::QuadDepth::None
            && !ctx.animated
            && (b != 0.
                || c != 0.
                || ![
                    a * r.w,
                    d * r.h,
                    a * r.x + e,
                    d * r.y + f,
                    a * (r.x + r.w) + e,
                    d * (r.y + r.h) + f,
                ]
                .iter()
                .all(|n| integer(*n)))
        {
            self.raster("fill", &style, r.array().to_vec(), ctx, Value::Null, out)
        } else {
            push_quad(out, &s, ctx, r, [0., 0., 1., 1.]);
        }
    }

    fn region(&mut self, key: &str, src: Rect, mut r: Rect, ctx: Context, out: &mut Vec<Batch>) {
        if src.w == 0. || src.h == 0. {
            return;
        }
        let [a, b, c, d, e, f] = ctx.matrix;
        if b == 0. && c == 0. && a > 0. && d > 0. {
            let x = |n: f64| (round(n * a + e) - e) / a;
            let y = |n: f64| (round(n * d + f) - f) / d;
            let right = x(r.x + r.w);
            let bottom = y(r.y + r.h);
            r.x = x(r.x);
            r.y = y(r.y);
            r.w = right - r.x;
            r.h = bottom - r.y;
        }
        self.image(
            key,
            src,
            r,
            Context {
                observe_bitmap: false,
                ..ctx
            },
            false,
            out,
        );
    }

    fn strip(
        &mut self,
        key: &str,
        src: Rect,
        r: Rect,
        left: f64,
        right: f64,
        ctx: Context,
        out: &mut Vec<Batch>,
    ) {
        self.region(
            key,
            Rect {
                x: src.x + left,
                w: max(1., src.w - left - right),
                ..src
            },
            Rect {
                x: r.x + left,
                w: r.w - left - right,
                ..r
            },
            ctx,
            out,
        );
        self.region(
            key,
            Rect { w: left, ..src },
            Rect { w: left, ..r },
            ctx,
            out,
        );
        self.region(
            key,
            Rect {
                x: src.x + src.w - right,
                w: right,
                ..src
            },
            Rect {
                x: r.x + r.w - right,
                w: right,
                ..r
            },
            ctx,
            out,
        );
    }

    pub(super) fn frame(
        &mut self,
        n: &Node,
        frame: &FrameSource,
        r: Rect,
        ctx: Context,
        out: &mut Vec<Batch>,
    ) {
        let texture = frame.texture.as_str();
        let key = n.presentation.image(texture).unwrap_or_default();
        if texture.is_empty() || key.is_empty() {
            return;
        }
        let c = frame_client(Some(frame), r);
        self.strip(
            key,
            frame.caption,
            Rect {
                h: frame.caption.h,
                ..r
            },
            frame.caption_left_margin,
            frame.caption_right_margin,
            ctx,
            out,
        );
        self.region(
            key,
            frame.left,
            Rect {
                x: r.x,
                y: c.y,
                w: frame.left.w,
                h: c.h,
            },
            ctx,
            out,
        );
        self.region(
            key,
            frame.right,
            Rect {
                x: c.x + c.w,
                y: c.y,
                w: frame.right.w,
                h: c.h,
            },
            ctx,
            out,
        );
        self.strip(
            key,
            frame.bottom,
            Rect {
                x: r.x,
                y: c.y + c.h,
                w: r.w,
                h: frame.bottom.h,
            },
            frame.bottom_left_margin,
            frame.bottom_right_margin,
            ctx,
            out,
        );
        if frame.paints_client() {
            self.region(key, frame.client, c, ctx, out);
        }
    }
}
