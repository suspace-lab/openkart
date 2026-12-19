//! Retained NativeUI source tree with explicit layout, hit-testing and paint state.
//! Layout arithmetic preserves explicit f32/floor conversion order so signed
//! zero, nested clips and fractional projections remain stable.
mod constraints;
mod defaults;
mod geometry;
mod layout_solver;
mod node;
mod patch_and_query;
#[cfg(test)]
mod patch_tests;
#[cfg(test)]
mod tests;
mod walk_and_scroll;

use super::classes::{grid_dimensions, layout_class, LayoutClass};
use bevy_ecs::prelude::*;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) use defaults::{ButtonTextDefaults, ComboDefaults, LayoutDefaults};
pub(crate) use geometry::frame_client;
pub use geometry::{
    arrangement, client, decode_geometry_bounds, geometry, hit, rectangle, slider, slider_value,
    surface_clients, Arrangement, CoordinateSpace, Layout, Projection, Rect,
};
pub use node::Node;
pub(crate) use node::{CharacterLayout, FontBinding, GraduationLayout, NodeMotion, StagedFont};
pub use patch_and_query::{patch, patch_fields};
pub use walk_and_scroll::menu;

pub type Result<T> = std::result::Result<T, String>;

pub fn number(v: &Value) -> f64 {
    if let Some(n) = v.as_f64() {
        n
    } else if let Some(s) = v.as_str() {
        s.parse().unwrap_or(f64::NAN)
    } else {
        0.
    }
}

pub fn at(v: &Value, k: &str) -> f64 {
    number(&v[k])
}

pub fn yes(v: &Value) -> bool {
    v.as_bool().unwrap_or(false)
}

pub fn text<'a>(v: &'a Value) -> &'a str {
    v.as_str().unwrap_or("")
}

fn id(v: &Value) -> Result<u32> {
    let n = number(v);
    if !n.is_finite() || n < 1. || n > u32::MAX as f64 || n.fract() != 0. {
        return Err("Invalid UI node identity".into());
    }
    Ok(n as u32)
}

fn f(n: f64) -> f64 {
    n as f32 as f64
}

// Minimum and maximum operations distinguish signed zero; layout preserves that behavior.
pub fn min(a: f64, b: f64) -> f64 {
    if a == b && a == 0. {
        if a.is_sign_negative() || b.is_sign_negative() {
            -0.
        } else {
            0.
        }
    } else {
        a.min(b)
    }
}

pub fn max(a: f64, b: f64) -> f64 {
    if a == b && a == 0. {
        if a.is_sign_positive() || b.is_sign_positive() {
            0.
        } else {
            -0.
        }
    } else {
        a.max(b)
    }
}

pub fn clamp(n: f64, lo: f64, hi: f64) -> f64 {
    max(lo, min(hi, n))
}

pub fn parse_numbers(s: &str) -> Result<Vec<f64>> {
    let v = s
        .split_whitespace()
        .map(|s| s.parse::<f64>().map_err(|_| "Invalid UI number".into()))
        .collect::<Result<Vec<_>>>()?;
    if v.iter().any(|n| !n.is_finite()) {
        Err("Non-finite UI attribute".into())
    } else {
        Ok(v)
    }
}

pub fn bits(s: &str) -> u32 {
    s.split(|c: char| c.is_ascii_whitespace() || c.is_ascii_punctuation())
        .fold(0, |v, k| {
            v | match k {
                "left" | "hleft" => 1,
                "right" | "hright" => 2,
                "hcenter" => 4,
                "top" | "vtop" => 16,
                "bottom" | "vbottom" => 32,
                "vcenter" => 64,
                "center" => 68,
                _ => 0,
            }
        })
}

pub fn require(v: &[f64], n: usize) -> Result<()> {
    if v.len() != n || v.iter().any(|v| !v.is_finite()) {
        Err("Invalid UI attribute arity".into())
    } else {
        Ok(())
    }
}

#[derive(Component, Clone)]
pub struct Tree {
    pub root: u32,
    pub coordinate_space: CoordinateSpace,
    pub nodes: BTreeMap<u32, Node>,
    // Authored rows stay separate from engine-owned choice/animation state.
    source_rows: BTreeMap<u32, patch_and_query::SourceRow>,
    raw_sources: patch_and_query::RawSources,
    pub(crate) defaults: LayoutDefaults,
    source_resources: std::sync::Arc<crate::tree_source::SourceResources>,
    pub layouts: Vec<Layout>,
    pub arrangements: BTreeMap<u32, Arrangement>,
    pub revision: u32,
    pub geometry_dirty: bool,
    pub paint_dirty: bool,
    pub frame: [f64; 9],
    pub interaction: [u32; 3],
    pub tooltip_target: u32,
    tooltip_regions: Vec<(u32, Rect)>,
    pub open_menu: u32,
    pub menu_leave_at: Option<f64>,
    pub paint: crate::tree_paint::PaintState,
    pub animations: crate::tree_animation::Animations,
    pub choices: crate::choices::Choices,
    pub fade_starts: BTreeMap<u32, Option<f64>>,
    pub frame_time: f64,
    pub slots: crate::slots::SlotFrames,
}

#[derive(Resource, Default)]
pub(super) struct Trees {
    pub next: u32,
    pub handles: BTreeMap<u32, Entity>,
}

fn parse(s: &str) -> Result<Value> {
    if s.len() > 2 * 1024 * 1024 {
        return Err("UI source packet budget".into());
    }
    serde_json::from_str(s).map_err(|_| "Invalid UI source JSON".into())
}

impl Tree {
    #[cfg(test)]
    pub(super) fn read(v: &Value) -> Result<Self> {
        use crate::tree_source::SourceInput;
        let rows = v["nodes"]
            .as_array()
            .map(|rows| rows.iter().cloned().map(SourceInput::RawJson).collect());
        Self::read_with_resources(
            v,
            LayoutDefaults::from_wire(&v["defaults"]),
            patch_and_query::source_resources(v, None),
            rows,
        )
    }

    fn read_with_resources(
        v: &Value,
        defaults: LayoutDefaults,
        source_resources: std::sync::Arc<crate::tree_source::SourceResources>,
        rows: Option<Vec<crate::tree_source::SourceInput>>,
    ) -> Result<Self> {
        let root = id(&v["root"])?;
        let coordinate_space = CoordinateSpace::read(v.get("coordinateSpace"))?;
        let Rect { w, h, .. } = coordinate_space.rect();
        let mut nodes = BTreeMap::new();
        let mut source_rows = BTreeMap::new();
        for row in rows.ok_or("Missing UI nodes")? {
            let patch_and_query::AcceptedInput {
                node: n, source, ..
            } = row.accept(None)?;
            source_rows.insert(n.id, source);
            if nodes.insert(n.id, n).is_some() {
                return Err("Duplicate UI node".into());
            }
        }
        let t = Self {
            root,
            coordinate_space,
            nodes,
            source_rows,
            raw_sources: patch_and_query::RawSources::default(),
            defaults,
            source_resources,
            layouts: vec![],
            arrangements: BTreeMap::new(),
            revision: 0,
            geometry_dirty: true,
            paint_dirty: true,
            frame: [w, h, w, h, 1., 0., 0., 0., 0.],
            interaction: [0; 3],
            tooltip_target: 0,
            tooltip_regions: vec![],
            open_menu: 0,
            menu_leave_at: None,
            paint: Default::default(),
            animations: Default::default(),
            choices: Default::default(),
            fade_starts: BTreeMap::new(),
            frame_time: 0.,
            slots: Default::default(),
        };
        t.validate()?;
        Ok(t)
    }

    pub(super) fn validate(&self) -> Result<()> {
        if self.nodes.len() > 4096 {
            return Err("UI tree node budget".into());
        }
        fn walk(t: &Tree, id: u32, seen: &mut BTreeSet<u32>, depth: usize) -> Result<()> {
            if depth > 128 || !seen.insert(id) {
                return Err("UI cycle/shared-child/depth".into());
            }
            let n = t.nodes.get(&id).ok_or("Missing UI child")?;
            for child in &n.children {
                walk(t, *child, seen, depth + 1)?
            }
            Ok(())
        }
        let mut seen = BTreeSet::new();
        walk(self, self.root, &mut seen, 0)?;
        if seen.len() != self.nodes.len() {
            return Err("Detached UI nodes".into());
        }
        Ok(())
    }
}

fn entity(world: &World, handle: u32) -> Result<Entity> {
    world
        .get_resource::<Trees>()
        .and_then(|t| t.handles.get(&handle).copied())
        .ok_or("Stale UI tree".into())
}

pub fn create(world: &mut World, source: &str) -> Result<u32> {
    let mut v = parse(source)?;
    let resources = patch_and_query::source_resources(&v, None);
    let header = patch_and_query::PatchHeader::from_wire(&v);
    let mut wire_rows = patch_and_query::take_sources(&mut v);
    let raw_sources =
        patch_and_query::stage_raw_sources(world, None, &header, wire_rows.as_mut(), &resources)?;
    let defaults = LayoutDefaults::from_wire(&v["defaults"]);
    let rows = patch_and_query::compile_sources(world, wire_rows, &defaults, &resources)?;
    let mut tree = Tree::read_with_resources(&v, defaults, resources, rows)?;
    tree.relayout()?;
    raw_sources.apply(&mut tree.raw_sources);
    world.init_resource::<Trees>();
    let next = world
        .resource::<Trees>()
        .next
        .checked_add(1)
        .ok_or("UI handle overflow")?;
    let e = world.spawn(tree).id();
    let mut trees = world.resource_mut::<Trees>();
    trees.next = next;
    trees.handles.insert(next, e);
    Ok(next)
}

pub fn remove(world: &mut World, handle: u32) -> Result<()> {
    let e = entity(world, handle)?;
    world.despawn(e);
    world.resource_mut::<Trees>().handles.remove(&handle);
    Ok(())
}

pub fn get_mut(world: &mut World, handle: u32) -> Result<Mut<'_, Tree>> {
    let e = entity(world, handle)?;
    world.get_mut::<Tree>(e).ok_or("Stale UI entity".into())
}

pub fn get(world: &World, handle: u32) -> Result<&Tree> {
    let e = entity(world, handle)?;
    world.get::<Tree>(e).ok_or("Stale UI entity".into())
}

/// [trees,accepted nodes,accepted source rows,layout rows,resource images].
pub fn stats(world: &World) -> Vec<f64> {
    let Some(registry) = world.get_resource::<Trees>() else {
        return vec![0.; 5];
    };
    let mut out = vec![0.; 5];
    for entity in registry.handles.values() {
        if let Some(tree) = world.get::<Tree>(*entity) {
            out[0] += 1.;
            out[1] += tree.nodes.len() as f64;
            out[2] += tree.source_rows.len() as f64;
            out[3] += tree.layouts.len() as f64;
            out[4] += tree.source_resources.image_count() as f64;
        }
    }
    out
}
