use super::{at, max, min, number, require, Result};
use bevy_ecs::world::World;
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    #[serde(rename = "width")]
    pub w: f64,
    #[serde(rename = "height")]
    pub h: f64,
}

impl Rect {
    pub fn value(v: &Value) -> Self {
        if v.is_array() {
            Self {
                x: number(&v[0]),
                y: number(&v[1]),
                w: number(&v[2]),
                h: number(&v[3]),
            }
        } else {
            Self {
                x: at(v, "x"),
                y: at(v, "y"),
                w: at(v, "width"),
                h: at(v, "height"),
            }
        }
    }
    pub fn array(self) -> [f64; 4] {
        [self.x, self.y, self.w, self.h]
    }
    pub fn intersect(self, b: Self) -> Self {
        let x = max(self.x, b.x);
        let y = max(self.y, b.y);
        Self {
            x,
            y,
            w: max(0., min(self.x + self.w, b.x + b.w) - x),
            h: max(0., min(self.y + self.h, b.y + b.h) - y),
        }
    }
    pub fn contains(self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CoordinateSpace {
    pub width: u32,
    pub height: u32,
}

impl CoordinateSpace {
    pub fn read(value: Option<&Value>) -> Result<Self> {
        let Some(value) = value else {
            return Ok(Self {
                width: 800,
                height: 600,
            });
        };
        let dimension = |key: &str| {
            value[key]
                .as_u64()
                .and_then(|value| u32::try_from(value).ok())
                .filter(|value| *value != 0)
                .ok_or_else(|| format!("Invalid UI coordinate space {key}"))
        };
        Ok(Self {
            width: dimension("width")?,
            height: dimension("height")?,
        })
    }

    pub fn rect(self) -> Rect {
        Rect {
            x: 0.,
            y: 0.,
            w: self.width as f64,
            h: self.height as f64,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Projection {
    pub sx: f64,
    pub sy: f64,
    pub ox: f64,
    pub oy: f64,
}

impl Projection {
    pub fn display(self, r: Rect) -> Rect {
        Rect {
            x: r.x * self.sx + self.ox,
            y: r.y * self.sy + self.oy,
            w: r.w * self.sx,
            h: r.h * self.sy,
        }
    }
    pub fn source(self, r: Rect) -> Rect {
        Rect {
            x: (r.x - self.ox) / self.sx,
            y: (r.y - self.oy) / self.sy,
            w: r.w / self.sx,
            h: r.h / self.sy,
        }
    }
    pub fn valid(self) -> Result<Self> {
        if self.sx > 0.
            && self.sy > 0.
            && [self.sx, self.sy, self.ox, self.oy]
                .iter()
                .all(|n| n.is_finite())
        {
            Ok(self)
        } else {
            Err("Invalid UI projection".into())
        }
    }
}

pub fn client(frame: &Value, r: Rect) -> Rect {
    if frame.is_null() {
        return r;
    }
    client_with_border(
        r,
        [
            at(&frame["left"], "width"),
            at(&frame["right"], "width"),
            at(&frame["caption"], "height"),
            at(&frame["bottom"], "height"),
        ],
    )
}

pub(crate) fn frame_client(frame: Option<&crate::tree_source::FrameSource>, r: Rect) -> Rect {
    frame.map_or(r, |frame| client_with_border(r, frame.border()))
}

fn client_with_border(r: Rect, [left, right, top, bottom]: [f64; 4]) -> Rect {
    Rect {
        x: r.x + left,
        y: r.y + top,
        w: r.w - left - right,
        h: r.h - top - bottom,
    }
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub node: u32,
    pub control_window: Option<u32>,
    pub fade_window: Option<u32>,
    pub tooltip_source: Option<u32>,
    pub rect: Rect,
    pub clip: Option<Rect>,
    pub projection: Option<Projection>,
    pub horizontal: f64,
    pub plane: usize,
    pub animated_motion: bool,
}

#[derive(Clone, Default, Debug)]
pub struct Arrangement {
    pub rect: Rect,
    pub children: Vec<Rect>,
    pub view: Option<Rect>,
    pub scrollable: bool,
    pub vertical: bool,
    pub max_scroll: f64,
    pub(super) rigid_visibility: Option<Vec<bool>>,
}

pub(super) fn encode_layouts(layouts: &[Layout]) -> Vec<f64> {
    let mut out = vec![];
    for l in layouts {
        out.push(l.node as f64);
        out.extend(l.rect.array());
        out.push(l.clip.is_some() as u8 as f64);
        out.extend(l.clip.unwrap_or_default().array());
        out.push(l.projection.is_some() as u8 as f64);
        let p = l.projection.unwrap_or(Projection {
            sx: 1.,
            sy: 1.,
            ox: 0.,
            oy: 0.,
        });
        out.extend([p.sx, p.sy, p.ox, p.oy, l.horizontal, l.plane as f64]);
    }
    out
}

pub(super) fn layout_revision(revision: u32, before: &[f64], layouts: &[Layout]) -> Result<u32> {
    let after = encode_layouts(layouts);
    if before.len() == after.len()
        && before
            .iter()
            .zip(&after)
            .all(|(a, b)| a.to_bits() == b.to_bits())
    {
        Ok(revision)
    } else {
        revision.checked_add(1).ok_or("UI revision overflow".into())
    }
}

pub(super) fn screen_rect_at(layout: &Layout, rect: Rect) -> Rect {
    let mut rect = layout
        .projection
        .map_or(rect, |projection| projection.display(rect));
    rect.x += layout.horizontal;
    rect
}

pub(super) fn screen_rect(layout: &Layout) -> Rect {
    let rect = screen_rect_at(layout, layout.rect);
    layout
        .clip
        .map_or(rect, |clip| rect.intersect(screen_rect_at(layout, clip)))
}

pub fn geometry(world: &World, handle: u32) -> Result<Vec<f64>> {
    let tree = super::get(world, handle)?;
    Ok(encode_layouts(&tree.layouts))
}

/// Decodes a node's screen-space logical bounds `[x, y, w, h]` from the
/// 17-word rows emitted by [`geometry`].
pub fn decode_geometry_bounds(geometry: &[f64], target_node: u32) -> Option<[f64; 4]> {
    for row in geometry.chunks_exact(17) {
        if row[0] as u32 != target_node {
            continue;
        }
        let [x, y, w, h] = [row[1], row[2], row[3], row[4]];
        let has_proj = row[10] != 0.0;
        let horizontal = row[15];
        let rect = if has_proj {
            let [sx, sy, ox, oy] = [row[11], row[12], row[13], row[14]];
            [x * sx + ox + horizontal, y * sy + oy, w * sx, h * sy]
        } else {
            [x + horizontal, y, w, h]
        };
        if rect.iter().all(|v| v.is_finite()) && rect[2] > 0.0 && rect[3] > 0.0 {
            return Some(rect);
        }
    }
    None
}

pub fn surface_clients(world: &World, handle: u32) -> Result<Vec<f64>> {
    let tree = super::get(world, handle)?;
    let mut clients = Vec::with_capacity(tree.layouts.len() * 5);
    for layout in &tree.layouts {
        clients.push(f64::from(layout.node));
        let rect = tree.nodes[&layout.node].client(layout.rect);
        clients.extend(screen_rect_at(layout, rect).array());
    }
    Ok(clients)
}

pub fn rectangle(
    world: &World,
    handle: u32,
    node: u32,
    parent: &[f64],
    source: &str,
) -> Result<Vec<f64>> {
    require(parent, 4)?;
    let t = super::get(world, handle)?;
    let scratch;
    if !source.is_empty() {
        let mut v = super::parse(source)?;
        let resources = super::patch_and_query::source_resources(&v, Some(t));
        let wire_rows = super::patch_and_query::take_sources(&mut v);
        let rows =
            super::patch_and_query::compile_sources(world, wire_rows, &t.defaults, &resources)?;
        scratch = Some(super::Tree::read_with_resources(
            &v,
            t.defaults.clone(),
            resources,
            rows,
        )?);
    } else {
        scratch = None;
    }
    let tree = scratch.as_ref().unwrap_or(t);
    Ok(tree
        .intrinsic(
            node,
            Rect {
                x: parent[0],
                y: parent[1],
                w: parent[2],
                h: parent[3],
            },
            0,
        )?
        .array()
        .to_vec())
}

pub fn arrangement(world: &World, handle: u32, node: u32) -> Result<Vec<f64>> {
    let t = super::get(world, handle)?;
    let a = t
        .arrangements
        .get(&node)
        .ok_or("UI node has no arrangement")?;
    let mut v = a.rect.array().to_vec();
    v.extend([
        a.scrollable as u8 as f64,
        a.vertical as u8 as f64,
        a.max_scroll,
        a.view.is_some() as u8 as f64,
    ]);
    v.extend(a.view.unwrap_or_default().array());
    for r in &a.children {
        v.extend(r.array());
    }
    Ok(v)
}

pub fn hit(world: &World, handle: u32, x: f64, y: f64, mask: u32) -> Result<u32> {
    if !x.is_finite() || !y.is_finite() {
        return Err("Invalid UI pointer".into());
    }
    let t = super::get(world, handle)?;
    for l in t.layouts.iter().rev() {
        let n = &t.nodes[&l.node];
        if n.presentation.hit_mask & mask == 0 {
            continue;
        }
        if screen_rect(l).contains(x, y) {
            return Ok(l.node);
        }
    }
    Ok(0)
}

pub fn slider(world: &World, handle: u32, node: u32) -> Result<Vec<f64>> {
    let t = super::get(world, handle)?;
    let n = t.nodes.get(&node).ok_or("Stale UI scrollbar")?;
    let l = t
        .layouts
        .iter()
        .find(|l| l.node == node)
        .ok_or("Hidden UI scrollbar")?;
    let a = t.scrollbar(n, l.rect)?;
    let vertical = n.a("scrollType") == Some("vertical");
    let mut out = Vec::new();
    for k in ["area", "previous", "next", "thumb"] {
        out.extend(a[k].array());
    }
    out.extend([
        if vertical {
            a["area"].h - a["thumb"].h
        } else {
            a["area"].w - a["thumb"].w
        },
        vertical as u8 as f64,
    ]);
    Ok(out)
}

pub fn slider_value(world: &World, handle: u32, node: u32, x: f64, y: f64) -> Result<f64> {
    if !x.is_finite() || !y.is_finite() {
        return Err("Invalid UI slider pointer".into());
    }
    let v = slider(world, handle, node)?;
    Ok(if v[16] != 0. {
        super::clamp(
            (if v[17] != 0. {
                y - v[1] - v[15] / 2.
            } else {
                x - v[0] - v[14] / 2.
            }) / v[16],
            0.,
            1.,
        )
    } else {
        0.
    })
}
