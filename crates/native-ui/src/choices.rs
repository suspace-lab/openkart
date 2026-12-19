//! Native MacComboBox state, compact list geometry and authored Show/Hide clock.
use crate::tree::{at, frame_client, number, Node, NodeMotion, Rect, Result, Tree};
use crate::tree_animation::{Window, WindowPhases};
use bevy_ecs::world::World;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[derive(Debug)]
pub(crate) struct ChoiceBinding {
    popup: u32,
    viewport: u32,
    scrollbar: u32,
    caption: u32,
    popup_identity: String,
    rows: Vec<u32>,
    values: Vec<[String; 2]>,
    templates: usize,
    plain_animation: bool,
    phases: Result<WindowPhases>,
}

impl ChoiceBinding {
    pub(crate) fn read(wire: &Value) -> Result<Arc<Self>> {
        let [popup, viewport, scrollbar, caption] =
            ["popup", "viewport", "scrollbar", "caption"].map(|key| id(&wire[key]));
        let [popup, viewport, scrollbar, caption] = [popup?, viewport?, scrollbar?, caption?];
        let rows = ids(&wire["rows"])?;
        let templates = at(wire, "templateCount");
        let values = || {
            wire["values"]
                .as_array()
                .filter(|values| values.len() <= rows.len())?
                .iter()
                .map(|value| {
                    let pair = value.as_array().filter(|pair| pair.len() == 2)?;
                    Some([pair[0].as_str()?.to_owned(), pair[1].as_str()?.to_owned()])
                })
                .collect::<Option<_>>()
        };
        if !templates.is_finite()
            || !(1. ..=4096.).contains(&templates)
            || templates.fract() != 0.
            || rows.is_empty()
            || rows.len() > 4096
        {
            return Err("Invalid choice content/capacity".into());
        }
        let values = values().ok_or("Invalid choice content/capacity")?;
        let animation = &wire["animation"];
        Ok(Arc::new(Self {
            popup,
            viewport,
            scrollbar,
            caption,
            popup_identity: wire["popup"].to_string(),
            rows,
            values,
            templates: templates as usize,
            plain_animation: animation
                .as_object()
                .is_some_and(|phases| phases.is_empty()),
            phases: WindowPhases::choice(animation),
        }))
    }

    fn owned(&self) -> impl Iterator<Item = u32> + '_ {
        [self.popup, self.viewport, self.scrollbar, self.caption]
            .into_iter()
            .chain(self.rows.iter().copied())
    }
}

#[derive(Clone)]
struct Choice {
    config: Arc<ChoiceBinding>,
    open: bool,
    visible: bool,
    first: usize,
    active: Option<usize>,
    selected: usize,
    capacity: usize,
    animation: Window,
    animation_phases: WindowPhases,
    motion: [f64; 4],
}

#[derive(Clone, Default)]
pub struct Choices {
    entries: BTreeMap<u32, Choice>,
    pub version: u32,
    published: Option<Vec<ChoiceState>>,
}

#[derive(Clone, Serialize, PartialEq, Eq)]
struct ChoiceState {
    id: u32,
    open: bool,
    visible: bool,
    first: usize,
    active: Option<usize>,
    capacity: usize,
    selected: usize,
    template: usize,
    rows: Vec<ChoiceRowState>,
}

#[derive(Clone, Serialize, PartialEq, Eq)]
struct ChoiceRowState {
    visible: bool,
    focused: bool,
}

fn id(v: &Value) -> Result<u32> {
    let n = number(v);
    if !n.is_finite() || n < 1. || n > u32::MAX as f64 || n.fract() != 0. {
        return Err("Invalid choice node ID".into());
    }
    Ok(n as u32)
}

fn ids(v: &Value) -> Result<Vec<u32>> {
    v.as_array()
        .ok_or("Missing choice nodes")?
        .iter()
        .map(id)
        .collect()
}

fn set(n: &mut Node, k: &str, v: impl ToString) {
    n.attrs.insert(k.into(), v.to_string());
}

fn rect(n: &mut Node, r: Rect) {
    set(
        n,
        "windowRect",
        format!("{} {} {} {}", r.x, r.y, r.x + r.w, r.y + r.h),
    );
}

fn visible_nodes(t: &Tree) -> BTreeSet<u32> {
    fn visit(t: &Tree, n: u32, out: &mut BTreeSet<u32>) {
        let node = &t.nodes[&n];
        if node.hidden() || node.is("nativeChoicePopup") {
            return;
        }
        out.insert(n);
        for child in &node.children {
            visit(t, *child, out)
        }
    }
    let mut out = BTreeSet::new();
    visit(t, t.root, &mut out);
    out
}

impl Choice {
    fn new(config: Arc<ChoiceBinding>, animation_phases: WindowPhases) -> Self {
        Self {
            config,
            open: false,
            visible: false,
            first: 0,
            active: None,
            selected: 0,
            capacity: 0,
            animation: Window::default(),
            animation_phases,
            motion: [0., 0., 1., 1.],
        }
    }
    fn close(&mut self, time: f64, immediate: bool) -> Result<()> {
        if self.open {
            self.open = false;
            self.animation.select(&self.animation_phases, 1, time)?;
        }
        if immediate || !self.animation.active {
            self.visible = false;
        }
        Ok(())
    }
    fn count(&self) -> usize {
        self.config.values.len()
    }
}

impl Choices {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn refresh(&mut self, t: &mut Tree) -> Result<()> {
        let shown = visible_nodes(t);
        let configs = t
            .nodes
            .values()
            .filter_map(|n| n.choice_binding.clone().map(|binding| (n.id, binding)))
            .collect::<Vec<_>>();
        self.entries
            .retain(|id, _| configs.iter().any(|(node, _)| node == id));
        for (node, binding) in configs {
            let config = binding?;
            for child in config.owned() {
                if !t.nodes.contains_key(&child) {
                    return Err("Stale choice binding".into());
                }
            }
            let plain = t.nodes[&node].kind == "ComboBox";
            let animation_phases = if plain {
                if !config.plain_animation {
                    return Err("Unexpected ComboBox animation".into());
                }
                WindowPhases::default()
            } else {
                config.phases.clone()?
            };
            let state = self
                .entries
                .entry(node)
                .or_insert_with(|| Choice::new(Arc::clone(&config), animation_phases.clone()));
            if state.config.popup_identity != config.popup_identity {
                *state = Choice::new(Arc::clone(&config), animation_phases.clone());
            }
            state.config = config;
            state.animation_phases = animation_phases;
            state.selected = state
                .config
                .values
                .iter()
                .position(|v| Some(v[0].as_str()) == t.nodes[&node].a("value"))
                .unwrap_or(0);
            if !shown.contains(&node)
                || t.nodes[&node].a("enable") == Some("false")
                || !t.nodes[&node].presentation.action
            {
                state.close(t.frame_time, true)?;
            }
            let popup = t.nodes.get_mut(&state.config.popup).unwrap();
            set(popup, "visible", state.visible);
            popup.motion = Some(NodeMotion::scaled([state.motion[2], state.motion[3]]));
        }
        Ok(())
    }

    pub fn layout(&mut self, t: &mut Tree) -> Result<bool> {
        let mut changed = false;
        for (&node, state) in &mut self.entries {
            let Some(bounds) = t
                .layouts
                .iter()
                .find(|l| l.node == node)
                .map(|l| l.projection.map_or(l.rect, |p| p.display(l.rect)))
            else {
                continue;
            };
            let popup = state.config.popup;
            let viewport = state.config.viewport;
            let scrollbar = state.config.scrollbar;
            let rows = &state.config.rows;
            let count = state.count();
            let combo = &t.nodes[&node];
            let auto_extent = combo.dialect.automatic_choice_extent;
            let length = combo.n("listLength", t.defaults.choice.list_length);
            if !length.is_finite() || length <= 0. {
                return Err("Invalid choice listLength".into());
            }
            let frame = t.nodes[&popup].frame();
            let maximum = frame_client(
                frame,
                Rect {
                    x: 0.,
                    y: 0.,
                    w: bounds.w,
                    h: length,
                },
            );
            let size = t.intrinsic(rows[0], maximum, 0)?;
            if !(size.h > 0. && (auto_extent || maximum.h >= size.h)) {
                return Err("Choice row exceeds list".into());
            }
            let content_height = (count.max(1) as f64) * size.h + length - maximum.h;
            let height = if auto_extent {
                content_height
            } else if combo.kind == "ComboBox" && !combo.is("autoComboListSizing") {
                length
            } else {
                length.min(content_height)
            };
            let c = frame_client(
                frame,
                Rect {
                    x: 0.,
                    y: 0.,
                    w: bounds.w,
                    h: height,
                },
            );
            let scroll = t.nodes[&node].a("scrollBarVisible") != Some("false")
                && count as f64 * size.h > c.h;
            let width = t.nodes[&node].n("scrollWidth", t.defaults.choice.scroll_width);
            if !width.is_finite() || width <= 0. || c.w <= if scroll { width } else { 0. } {
                return Err("Invalid choice scrollbar width".into());
            }
            state.capacity = (c.h / size.h).floor() as usize;
            state.first = state.first.min(count.saturating_sub(state.capacity));
            let shown = count.min(state.capacity);
            let top = if t.defaults.choice.center_visible_items {
                ((c.h - shown as f64 * size.h) / 2.).floor()
            } else {
                0.
            };
            let before = [
                t.nodes[&popup].attrs.clone(),
                t.nodes[&viewport].attrs.clone(),
                t.nodes[&scrollbar].attrs.clone(),
            ];
            rect(
                t.nodes.get_mut(&popup).unwrap(),
                Rect {
                    x: 0.,
                    y: 0.,
                    w: bounds.w,
                    h: height,
                },
            );
            rect(
                t.nodes.get_mut(&viewport).unwrap(),
                Rect {
                    x: 0.,
                    y: 0.,
                    w: c.w - if scroll { width } else { 0. },
                    h: c.h,
                },
            );
            let bar = t.nodes.get_mut(&scrollbar).unwrap();
            rect(
                bar,
                Rect {
                    x: c.w - width,
                    y: 0.,
                    w: width,
                    h: c.h,
                },
            );
            set(bar, "visible", scroll);
            set(bar, "enable", state.open && count > state.capacity);
            set(bar, "scrollExtent", c.h.max(count as f64 * size.h));
            set(
                bar,
                "scrollStep",
                1. / count.saturating_sub(state.capacity).max(1) as f64,
            );
            set(
                bar,
                "value",
                state.first as f64 / count.saturating_sub(state.capacity).max(1) as f64,
            );
            changed |= before
                != [
                    t.nodes[&popup].attrs.clone(),
                    t.nodes[&viewport].attrs.clone(),
                    t.nodes[&scrollbar].attrs.clone(),
                ];
            for (i, row) in rows.iter().enumerate() {
                let n = t.nodes.get_mut(row).unwrap();
                let old = n.attrs.clone();
                set(n, "visible", i >= state.first && i < state.first + shown);
                set(n, "enable", true);
                set(n, "nativeChoiceFocus", state.active == Some(i));
                let moved = n.presentation.constraints.place_choice([
                    t.defaults.choice.margin_x,
                    top + (i as f64 - state.first as f64) * size.h,
                ]);
                changed |= old != n.attrs || moved;
            }
        }
        self.publish()?;
        Ok(changed)
    }

    fn states(&self) -> Vec<ChoiceState> {
        self.entries
            .iter()
            .map(|(&id, state)| ChoiceState {
                id,
                open: state.open,
                visible: state.visible,
                first: state.first,
                active: state.active,
                capacity: state.capacity,
                selected: state.selected,
                template: state.selected.min(state.config.templates - 1),
                rows: (0..state.config.rows.len())
                    .map(|index| ChoiceRowState {
                        visible: index >= state.first
                            && index < state.first + state.count().min(state.capacity),
                        focused: state.active == Some(index),
                    })
                    .collect(),
            })
            .collect()
    }

    fn publish(&mut self) -> Result<()> {
        if self.entries.is_empty() && self.version == 0 {
            return Ok(());
        }
        let next = self.states();
        if self.published.as_ref() != Some(&next) {
            self.version = self
                .version
                .checked_add(1)
                .ok_or("Choice version overflow")?;
            self.published = Some(next);
        }
        Ok(())
    }

    pub fn advance(&mut self, t: &mut Tree, time: f64) -> Result<bool> {
        let mut changed = false;
        for c in self.entries.values_mut() {
            let before = (c.visible, c.motion);
            if c.animation.active {
                c.motion = c.animation.update(&c.animation_phases, time)?;
            }
            if !c.open && !c.animation.active {
                c.visible = false
            }
            changed |= before != (c.visible, c.motion);
        }
        if changed {
            self.refresh(t)?;
            self.publish()?;
        }
        Ok(changed)
    }

    fn command(
        &mut self,
        t: &mut Tree,
        node: u32,
        op: u32,
        arg: f64,
        time: f64,
    ) -> Result<Option<usize>> {
        if !arg.is_finite() || !time.is_finite() || time < 0. {
            return Err("Invalid choice input".into());
        }
        if op == 1 {
            for (&other, c) in &mut self.entries {
                if other != node {
                    c.close(time, false)?;
                }
            }
        }
        let c = self.entries.get_mut(&node).ok_or("Stale choice")?;
        let count = c.count();
        let mut accepted = None;
        match op {
            0 => {}
            1 => {
                if c.open {
                    c.close(time, false)?
                } else {
                    c.open = true;
                    c.visible = true;
                    c.active = None;
                    c.animation.select(&c.animation_phases, 0, time)?;
                    if c.animation.active {
                        c.motion = c.animation.update(&c.animation_phases, time)?;
                    }
                }
            }
            2 | 3 => c.close(time, op == 3)?,
            4 => {
                c.first = (c.first as f64 + arg)
                    .max(0.)
                    .min(count.saturating_sub(c.capacity) as f64) as usize
            }
            5 => c.first = arg.max(0.).min(count.saturating_sub(c.capacity) as f64) as usize,
            6 => {
                c.first = (arg * count.saturating_sub(c.capacity) as f64)
                    .floor()
                    .max(0.)
                    .min(count.saturating_sub(c.capacity) as f64) as usize
            }
            10..=14 => {
                if !c.open {
                    c.open = true;
                    c.visible = true;
                    c.active = None;
                    c.animation.select(&c.animation_phases, 0, time)?;
                    if c.animation.active {
                        c.motion = c.animation.update(&c.animation_phases, time)?;
                    }
                } else if op == 14 {
                    if count > 0 {
                        accepted = Some(c.active.unwrap_or(c.selected));
                    }
                } else {
                    let current = c.active.unwrap_or(c.selected);
                    let index = match op {
                        10 => (current + 1).min(count.saturating_sub(1)),
                        11 => current.saturating_sub(1),
                        12 => 0,
                        _ => count.saturating_sub(1),
                    };
                    c.active = Some(index);
                    c.first = c
                        .first
                        .min(index)
                        .max((index + 1).saturating_sub(c.capacity));
                }
            }
            20 => {
                if arg >= 0. && arg.fract() == 0. && c.open && (arg as usize) < count {
                    accepted = Some(arg as usize)
                }
            }
            _ => return Err("Unknown choice input".into()),
        }
        if let Some(index) = accepted {
            if index < count {
                c.selected = index;
                set(
                    t.nodes.get_mut(&node).unwrap(),
                    "value",
                    &c.config.values[index][0],
                );
                c.close(time, false)?;
            } else {
                accepted = None
            }
        }
        self.refresh(t)?;
        self.publish()?;
        Ok(accepted)
    }
}

pub fn command(
    world: &mut World,
    handle: u32,
    node: u32,
    op: u32,
    arg: f64,
    time: f64,
) -> Result<String> {
    if !arg.is_finite() || !time.is_finite() || time < 0. {
        return Err("Invalid choice input".into());
    }
    // Source patches already relayout/publish choice bindings atomically. A
    // status sync must not clone and relayout the whole HUD on every frame.
    if node == 0 && op == 0 {
        return status(world, handle);
    }
    let mut tree = crate::tree::get_mut(world, handle)?;
    // Stage only mutable choice/slot nodes and layout output. Paint snapshots,
    // assets, and unrelated source nodes are never copied or modified here.
    let mut owned = BTreeSet::new();
    for (&id, c) in &tree.choices.entries {
        owned.insert(id);
        owned.extend([c.config.popup, c.config.viewport, c.config.scrollbar]);
        owned.extend(c.config.rows.iter().copied());
    }
    owned.extend(tree.slots.0.keys().copied());
    let saved = owned
        .into_iter()
        .map(|id| (id, tree.nodes[&id].clone()))
        .collect::<Vec<_>>();
    let previous = tree.choices.clone();
    let old_time = tree.frame_time;
    let revision = tree.revision;
    let dirty = (tree.geometry_dirty, tree.paint_dirty);
    let mut layout_backup = None;
    let result = (|| {
        tree.frame_time = time;
        let mut next = previous.clone();
        let accepted = next.command(&mut tree, node, op, arg, time)?;
        // Focus alone changes paint/ARIA, not geometry. Open/close/scroll and
        // window motion still pass through the one canonical tree layout.
        let geometry = next.entries.iter().any(|(id, c)| {
            previous.entries.get(id).is_none_or(|p| {
                p.open != c.open
                    || p.visible != c.visible
                    || p.first != c.first
                    || p.motion != c.motion
            })
        });
        // Structural choice changes use canonical whole-tree layout after local
        // staging. Any dirty-subtree optimization must preserve anchor, clip and
        // plane dependencies and rollback.
        if geometry {
            layout_backup = Some((
                tree.layouts.clone(),
                tree.arrangements.clone(),
                tree.slots.clone(),
            ));
            tree.choices = next;
            tree.relayout()?;
        } else {
            for c in next.entries.values() {
                for (i, row) in c.config.rows.iter().enumerate() {
                    set(
                        tree.nodes.get_mut(row).unwrap(),
                        "nativeChoiceFocus",
                        c.active == Some(i),
                    );
                }
            }
            tree.choices = next;
        }
        tree.paint_dirty = true;
        Ok(json!({"version":tree.choices.version,"states":tree.choices.states(),"accepted":accepted}).to_string())
    })();
    if result.is_err() {
        for (id, node) in saved {
            tree.nodes.insert(id, node);
        }
        tree.choices = previous;
        tree.frame_time = old_time;
        tree.revision = revision;
        tree.geometry_dirty = dirty.0;
        tree.paint_dirty = dirty.1;
        if let Some((layouts, arrangements, slots)) = layout_backup {
            tree.layouts = layouts;
            tree.arrangements = arrangements;
            tree.slots = slots;
        }
    }
    result
}

pub fn status(world: &World, handle: u32) -> Result<String> {
    let t = crate::tree::get(world, handle)?;
    Ok(
        json!({"version":t.choices.version,"states":t.choices.states(),"accepted":null})
            .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choice_publishes_typed_rows_and_rejects_stale_binding_atomically() {
        let row = |id, kind, attrs, children, meta| json!({"id":id,"kind":kind,"attrs":attrs,"children":children,"meta":meta});
        let binding = json!({
            "popup":"3", "viewport":4, "scrollbar":5, "caption":6,
            "rows":[7,8], "values":[["one","First"],["two","Second"]],
            "templateCount":"2", "animation":{},
        });
        let mut world = World::new();
        let tree = json!({"root":1,"nodes":[
            row(1, "Panel", json!([["windowRect","0 0 200 100"]]), json!([2,3]), json!({})),
            row(2, "ComboBox", json!([["windowRect","0 0 120 20"],["value","one"],["listLength","60"],["scrollWidth","14"]]),
                json!([]), json!({"action":true,"choiceBinding":binding})),
            row(3, "Panel", json!([["windowRect","0 0 120 60"],["nativeChoicePopup","true"]]), json!([4,5,6]), json!({})),
            row(4, "Panel", json!([["windowRect","0 0 120 60"]]), json!([7,8]), json!({})),
            row(5, "ScrollBar", json!([["windowRect","0 0 20 60"]]), json!([]), json!({})),
            row(6, "Label", json!([["windowRect","0 0 120 20"]]), json!([]), json!({})),
            row(7, "Panel", json!([["windowRect","0 0 120 20"]]), json!([]), json!({})),
            row(8, "Panel", json!([["windowRect","0 0 120 20"]]), json!([]), json!({})),
        ]});
        let handle = crate::tree::create(&mut world, &tree.to_string()).unwrap();
        let first: Value = serde_json::from_str(&status(&world, handle).unwrap()).unwrap();
        assert_eq!(first["states"][0]["template"], 0);
        let open: Value =
            serde_json::from_str(&command(&mut world, handle, 2, 1, 0., 10.).unwrap()).unwrap();
        assert_eq!(open["states"][0]["open"], true);
        assert_eq!(
            open["states"][0]["rows"],
            json!([
                {"visible":true,"focused":false}, {"visible":true,"focused":false}
            ])
        );
        let selected: Value =
            serde_json::from_str(&command(&mut world, handle, 2, 20, 1., 20.).unwrap()).unwrap();
        assert_eq!(selected["accepted"], 1);
        assert_eq!(selected["states"][0]["template"], 1);
        let mut malformed = binding;
        malformed["popup"] = 999.into();
        let before = status(&world, handle).unwrap();
        let change = json!({"nodes":[{"id":2,"metaPatch":{"choiceBinding":malformed}}]});
        assert_eq!(
            crate::tree::patch(&mut world, handle, &change.to_string()).unwrap_err(),
            "Stale choice binding"
        );
        assert_eq!(status(&world, handle).unwrap(), before);
    }
}
