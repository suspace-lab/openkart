//! NativeUI paint semantics, retained raster requests and ordered GPU quads.
//! Raster and font work is an explicit host request; layout has no paint callbacks.
mod color_label;
mod controls;
mod frame_resources;
mod panels_and_captions;
mod primitives;
mod rasters;
#[cfg(test)]
mod tests;
mod text_wrap;

use crate::tree::*;
use bevy_ecs::world::World;
use frame_resources::FrameResources;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub use text_wrap::{tooltip_geometry, tooltip_text, wrap_rows, wrapped_text};

#[derive(Clone, Debug)]
pub struct Batch {
    pub image: u32,
    pub premultiplied: u32,
    pub depth: QuadDepth,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum QuadDepth {
    #[default]
    None,
    Dashboard,
    DashboardMask,
}

#[derive(Debug)]
pub struct Snapshot {
    segments: Vec<Vec<Batch>>,
    barriers: Vec<PaintBarrier>,
    bytes: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct PaintBarrier {
    pub node: u32,
    pub kind: u32,
    /// Physical pixel rectangles, with their origin at the top left.
    pub viewport: [f64; 4],
    pub clip: [f64; 4],
    pub source_size: [f64; 2],
}

pub struct PaintSegment {
    snapshot: Arc<Snapshot>,
    index: usize,
}

impl PaintSegment {
    pub fn batches(&self) -> &[Batch] {
        &self.snapshot.segments[self.index]
    }
}

#[derive(Clone, Debug)]
struct Source {
    allocation: u32,
    image: u32,
    premultiplied: u32,
    top_down: bool,
    w: f64,
    h: f64,
    x: f64,
    y: f64,
    iw: f64,
    ih: f64,
    color: [f64; 4],
}

#[derive(Clone, Default)]
struct BitmapObservation {
    node: u32,
    samples: Vec<f64>,
}

#[derive(Clone, Copy)]
struct Context {
    observe_bitmap: bool,
    matrix: [f64; 6],
    clip: Rect,
    alpha: f64,
    animated: bool,
    ratio: f64,
    depth: QuadDepth,
}

#[derive(Clone, Default)]
pub struct PaintState {
    sources: FrameResources<Source>,
    cache: rasters::Rasters,
    desktop: bool,
    live_rasters: BTreeSet<String>,
    requests: BTreeMap<String, Value>,
    pub snapshots: BTreeMap<u32, Arc<Snapshot>>,
    reusable: Option<Arc<Snapshot>>,
    pub version: u32,
    blink: BTreeMap<u32, [u32; 4]>,
    notice_blink: BTreeMap<u32, [u32; 4]>,
    scroll_arrow_blink: BTreeMap<u32, (u32, bool)>,
    bitmap_observation: Option<BitmapObservation>,
}

impl PaintState {
    fn raster_blocks(&mut self, key: &str) -> Option<&[Batch]> {
        self.live_rasters.insert(key.to_owned());
        self.cache.get(key, self.version.saturating_add(1))
    }
}

/// Opt in only for the host that supplies whole, top-down bitmaps. External
/// atlas hosts keep the existing source and raster request protocol.
pub fn create_desktop(world: &mut World, source: &str) -> Result<u32> {
    let handle = crate::tree::create(world, source)?;
    get_mut(world, handle)?.paint.desktop = true;
    Ok(handle)
}

/// Only textures outside this set can be retired between desktop paint passes.
pub fn leased_images(world: &World, handle: u32) -> Result<BTreeSet<u32>> {
    let paint = &get(world, handle)?.paint;
    let mut images: BTreeSet<_> = paint.sources.values().map(|s| s.image).collect();
    for snapshot in paint.snapshots.values().chain(paint.reusable.iter()) {
        images.extend(snapshot.segments.iter().flatten().map(|batch| batch.image));
    }
    Ok(images)
}

pub fn discard(world: &mut World, handle: u32, version: u32) -> Result<()> {
    get_mut(world, handle)?.paint.snapshots.remove(&version);
    Ok(())
}

pub fn advance(
    world: &mut World,
    handle: u32,
    time: f64,
    frame: &[f64],
    input: &[u32],
    events: &[f64],
) -> Result<Vec<f64>> {
    if events.len() % 3 != 0
        || events.len() > 4096 * 3
        || events.chunks_exact(3).any(|e| {
            e[0] < 1.
                || e[0] > u32::MAX as f64
                || e[0].fract() != 0.
                || !(0. ..=3.).contains(&e[1])
                || e[1].fract() != 0.
                || e.iter().any(|n| !n.is_finite())
                || e[2] < 0.
                || e[2] > 9007199254740991.
        })
        || !time.is_finite()
        || time < 0.
        || time > 9007199254740991.
        || !matches!(frame.len(), 9 | 10 | 12)
        || frame.iter().any(|n| !n.is_finite())
        || frame[..5].iter().any(|n| *n <= 0.)
        || input.len() != 3
    {
        return Err("Invalid UI frame".into());
    }
    let observe_bitmaps = frame.get(9) == Some(&1.);
    let pointer = frame.get(10..12);
    let frame = &frame[..9];
    let mut tree = get_mut(world, handle)?;
    tree.frame_time = time;
    if !tree.fade_starts.is_empty() {
        const ALPHA_FADE_DURATION_MS: f64 = 150.;
        let mut completed = Vec::new();
        for (&id, start) in &mut tree.fade_starts {
            match start {
                None => *start = Some(time),
                Some(origin) if time - *origin >= ALPHA_FADE_DURATION_MS => {
                    completed.push(id);
                }
                _ => {}
            }
        }
        for id in completed {
            tree.fade_starts.remove(&id);
        }
        tree.paint_dirty = true;
    }
    let mut choices = std::mem::take(&mut tree.choices);
    let animated_choices = choices.advance(&mut tree, time);
    tree.choices = choices;
    tree.geometry_dirty |= animated_choices?;
    if tree.frame != frame {
        // Host raster/atlas eviction advances an epoch, so conservatively
        // invalidate cached host quads before a new paint. Tiles stay alive
        // through submission; keep eviction, source replacement, same-frame
        // snapshots and resize/device recovery behavior stable.
        if tree.frame[8] != frame[8] {
            tree.paint.cache = Default::default();
            tree.paint.reusable = None;
            tree.paint.sources.clear();
        }
        tree.frame.copy_from_slice(frame);
        tree.geometry_dirty = true;
        tree.paint_dirty = true
    }
    if tree.interaction != input {
        tree.interaction.copy_from_slice(input);
        tree.paint_dirty = true
    }
    let mut animations = std::mem::take(&mut tree.animations);
    let animated = animations.advance(&mut tree.nodes, time, input[1], events);
    tree.animations = animations;
    let (geometry, paint_changed) = animated.inspect_err(|_| {
        tree.paint_dirty = true;
    })?;
    tree.geometry_dirty |= geometry;
    tree.paint_dirty |= paint_changed || tree.geometry_dirty;
    if tree.geometry_dirty {
        tree.relayout()?;
    }
    let tooltip_target = match (input[0], input[1], pointer) {
        (_, 1.., _) => 0,
        (_, 0, None) if tree.nodes[&tree.root].is("nativeTooltipNeedsPointer") => 0,
        (0, 0, Some(p)) => tree.tooltip_at(p[0], p[1]),
        (hover, _, _) => hover,
    };
    if tree.tooltip_target != tooltip_target {
        tree.tooltip_target = tooltip_target;
        tree.paint_dirty = true;
    }
    let mut paint = std::mem::take(&mut tree.paint);
    if observe_bitmaps != paint.bitmap_observation.is_some() {
        paint.bitmap_observation = observe_bitmaps.then(BitmapObservation::default);
        paint.reusable = None;
    }
    if tree.paint_dirty {
        paint.reusable = None;
    }
    let result = (|| -> Result<()> {
        let snapshot = if let Some(snapshot) = &paint.reusable {
            snapshot.clone()
        } else {
            paint.requests.clear();
            paint.live_rasters.clear();
            if let Some(observation) = &mut paint.bitmap_observation {
                observation.samples.clear();
            }
            paint.sources.begin();
            let mut out = vec![];
            let mut segments = vec![];
            let mut barriers = vec![];
            let mut clocked = tree.menu_leave_at.is_some();
            for l in &tree.layouts {
                let n = &tree.nodes[&l.node];
                let fading = l
                    .fade_window
                    .is_some_and(|id| tree.fade_starts.contains_key(&id));
                clocked |= fading
                    || n.a("nativeNoticeBlink").is_some() && n.is("nativeNoticeBlinkEnabled")
                    || n.presentation.scroll_owner != 0 && n.a("scrollArrowBlink").is_some()
                    || n.a("hudSkipPaint").is_some()
                    || l.control_window.is_some()
                    || n.kind == "StateButton"
                        && n.a("idleBlink").is_some()
                        && n.a("idleBlinkEnabled") != Some("false");
                paint.node(&tree, l, time, &mut out, &mut barriers, &mut segments)?;
            }
            segments.push(out);
            paint.sources.finish();
            paint.cache.prune(&paint.live_rasters);
            if !paint.requests.is_empty() {
                return Ok(());
            }
            let bytes = segments.iter().flatten().map(|b| b.bytes.len()).sum();
            let snapshot = Arc::new(Snapshot {
                segments,
                barriers,
                bytes,
            });
            if !clocked {
                paint.reusable = Some(snapshot.clone());
            }
            snapshot
        };
        let pending_bytes: usize = paint.snapshots.values().map(|s| s.bytes).sum();
        if paint.snapshots.len() >= 64
            || pending_bytes.saturating_add(snapshot.bytes) > rasters::FRAME_BYTES
        {
            return Err("UI pending-frame budget".into());
        }
        paint.version = paint
            .version
            .checked_add(1)
            .ok_or("UI paint revision overflow")?;
        paint.cache.publish();
        paint.snapshots.insert(paint.version, snapshot);
        Ok(())
    })();
    if let Err(e) = result {
        tree.paint = paint;
        return Err(e);
    }
    let requests = paint.requests.len();
    let mut result = vec![
        tree.revision as f64,
        paint.version as f64,
        requests as f64,
        paint
            .snapshots
            .get(&paint.version)
            .map_or(0., |s| s.barriers.len() as f64),
    ];
    result.push(tree.choices.version as f64);
    tree.paint = paint;
    tree.paint_dirty = false;
    Ok(result)
}

pub fn surface_bitmaps(world: &World, handle: u32) -> Result<Vec<f64>> {
    let tree = get(world, handle)?;
    Ok(tree
        .paint
        .bitmap_observation
        .as_ref()
        .map_or_else(Vec::new, |value| value.samples.clone()))
}

pub fn requests(world: &World, handle: u32) -> Result<String> {
    Ok(serde_json::to_string(
        &get(world, handle)?
            .paint
            .requests
            .values()
            .collect::<Vec<_>>(),
    )
    .unwrap())
}

/// Allocation identities are monotonic within the host realm. Zero requests a
/// bounded journal/owner rollover fallback. Never invalidate published snapshots:
/// their old tiles remain leased until the existing ordered submission retires.
pub fn allocations(world: &mut World, handle: u32, invalid: &[u32]) -> Result<()> {
    if invalid.len() > 4096 {
        return Err("UI allocation invalidation budget".into());
    }
    let invalid = invalid.iter().copied().collect::<BTreeSet<_>>();
    let mut tree = get_mut(world, handle)?;
    let changed = tree.paint.invalidate_allocations(&invalid);
    // A reusable snapshot may include replies too large for history.
    if changed || !invalid.is_empty() {
        tree.paint.reusable = None;
    }
    tree.paint_dirty |= changed;
    Ok(())
}

pub fn resolve(
    world: &mut World,
    handle: u32,
    source: &str,
    rows: &[u32],
    bytes: &[u8],
) -> Result<()> {
    if source.len() > 2 * 1024 * 1024 || rows.len() % 5 != 0 || bytes.len() > 8 * 1024 * 1024 {
        return Err("UI asset response budget".into());
    }
    let values: Value = serde_json::from_str(source).map_err(|_| "Invalid UI asset response")?;
    let mut tree = get_mut(world, handle)?;
    let mut paint = tree.paint.clone();
    let mut seen = BTreeSet::new();
    for row in values.as_array().ok_or("Invalid UI asset response rows")? {
        let key = text(&row["key"]);
        if !paint.requests.contains_key(key) {
            return Err("Unknown UI asset request".into());
        }
        if !seen.insert(key) {
            return Err("Duplicate UI asset response".into());
        }
        let source_request = matches!(
            paint.requests[key]["kind"].as_str(),
            Some("source" | "solid" | "textSource")
        );
        if source_request == row["image"].is_null() {
            return Err("Mismatched UI asset response".into());
        }
        if row["image"].is_null() {
            continue;
        }
        let image = at(row, "image");
        let allocation = if row["allocation"].is_null() {
            0
        } else {
            let n = number(&row["allocation"]);
            if !n.is_finite() || n < 0. || n > u32::MAX as f64 || n.fract() != 0. {
                return Err("Invalid UI source allocation".into());
            }
            n as u32
        };
        let w = at(row, "width");
        let h = at(row, "height");
        let iw = at(row, "imageWidth");
        let ih = at(row, "imageHeight");
        let x = at(row, "x");
        let y = at(row, "y");
        let pm = at(row, "premultiplied");
        if ![x, y, pm].iter().all(|v| v.is_finite())
            || x < 0.
            || y < 0.
            || x + w > iw
            || y + h > ih
            || !(pm == 0. || pm == 1.)
            || image <= 0.
            || image > u32::MAX as f64
            || image.fract() != 0.
            || ![w, h, iw, ih].iter().all(|n| n.is_finite() && *n > 0.)
        {
            return Err("Invalid UI source tile".into());
        }
        let mut color = [1.; 4];
        if let Some(v) = row["color"].as_array() {
            if v.len() != 4 {
                return Err("Invalid UI source color".into());
            }
            for (i, v) in v.iter().enumerate() {
                color[i] = number(v);
                if !color[i].is_finite() {
                    return Err("Invalid UI source color".into());
                }
            }
        }
        if paint.sources.len() >= 4096 && !paint.sources.contains_key(key) {
            return Err("UI source cache budget".into());
        }
        paint.sources.insert(
            key.to_owned(),
            Source {
                allocation,
                image: image as u32,
                premultiplied: at(row, "premultiplied") as u32,
                top_down: yes(&row["topDown"]),
                w,
                h,
                x: at(row, "x"),
                y: at(row, "y"),
                iw,
                ih,
                color,
            },
        );
    }
    // External hosts may split replies across calls. Desktop sends one complete wave.
    if paint.desktop && seen.len() != paint.requests.len() {
        return Err("Incomplete UI asset response".into());
    }
    let keys = values.as_array().unwrap();
    let mut grouped: BTreeMap<String, Vec<Batch>> = BTreeMap::new();
    let mut decoded = 0usize;
    for r in rows.chunks_exact(5) {
        let key = keys
            .get(r[0] as usize)
            .map(|v| text(&v["key"]))
            .ok_or("Invalid UI raster request index")?;
        if !paint.requests.contains_key(key)
            || !keys[r[0] as usize]["image"].is_null()
            || r[4] as usize % 128 != 0
            || r[3] as usize > bytes.len()
            || r[4] as usize > bytes.len() - r[3] as usize
            || r[1] == 0
            || r[2] > 1
        {
            return Err("Invalid UI raster response".into());
        }
        // Different rows may address the same input range.
        decoded += r[4] as usize;
        if decoded > rasters::FRAME_BYTES {
            return Err("UI pending-frame budget".into());
        }
        let block = bytes[r[3] as usize..r[3] as usize + r[4] as usize].to_vec();
        crate::quads::expand(&block)?;
        grouped.entry(key.to_owned()).or_default().push(Batch {
            depth: QuadDepth::None,
            image: r[1],
            premultiplied: r[2],
            bytes: block,
        });
    }
    for row in keys {
        let key = text(&row["key"]);
        if row["image"].is_null() {
            let allocations = if row["allocations"].is_null() {
                Vec::new()
            } else {
                let values = row["allocations"]
                    .as_array()
                    .ok_or("Invalid UI raster allocations")?;
                if values.len() > 4096 {
                    return Err("UI raster allocation budget".into());
                }
                values
                    .iter()
                    .map(|value| {
                        let n = number(value);
                        if !n.is_finite() || n < 1. || n > u32::MAX as f64 || n.fract() != 0. {
                            Err("Invalid UI raster allocation".to_string())
                        } else {
                            Ok(n as u32)
                        }
                    })
                    .collect::<std::result::Result<Vec<_>, String>>()?
            };
            let blocks = grouped.remove(key).unwrap_or_default();
            paint.cache.stage(key.to_owned(), blocks, allocations)?;
        }
    }
    tree.paint = paint;
    tree.paint_dirty = true;
    Ok(())
}

pub fn barriers(world: &World, handle: u32, version: u32) -> Result<Vec<u32>> {
    Ok(paint_barriers(world, handle, version)?
        .iter()
        .flat_map(|barrier| [barrier.node, barrier.kind])
        .collect())
}

pub fn paint_barriers(world: &World, handle: u32, version: u32) -> Result<&[PaintBarrier]> {
    let snapshot = get(world, handle)?
        .paint
        .snapshots
        .get(&version)
        .ok_or("Stale UI paint snapshot")?;
    Ok(&snapshot.barriers)
}

pub fn snapshot(world: &World, handle: u32, version: u32, segment: u32) -> Result<PaintSegment> {
    let t = get(world, handle)?;
    let index = segment as usize;
    let snapshot = t
        .paint
        .snapshots
        .get(&version)
        .filter(|s| index < s.segments.len())
        .cloned()
        .ok_or("Stale UI paint segment")?;
    Ok(PaintSegment { snapshot, index })
}

pub fn finish(world: &mut World) {
    let mut query = world.query::<&mut Tree>();
    for mut t in query.iter_mut(world) {
        t.paint.snapshots.clear();
    }
}
