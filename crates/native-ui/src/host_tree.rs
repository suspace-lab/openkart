//! Reusable host-facing UI tree assembly, dialect include expansion, asset
//! token collection, and logical-to-physical viewport projection helpers.

use crate::{dialect, tree};
pub use crate::tree::decode_geometry_bounds;
use bevy_ecs::world::World;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const MAX_INCLUDE_ROUNDS: usize = 8;

/// Reads an attribute string value from a parsed BML/XML JSON node.
pub fn xml_attr<'a>(node: &'a Value, key: &str) -> Option<&'a str> {
    node["attributes"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["name"] == key)
        .and_then(|a| a["value"].as_str())
}

/// Inserts or replaces an attribute string value on a parsed BML/XML JSON node.
pub fn set_xml_attr(node: &mut Value, key: &str, value: &str) {
    if let Some(attrs) = node["attributes"].as_array_mut() {
        if let Some(existing) = attrs.iter_mut().find(|a| a["name"] == key) {
            existing["value"] = Value::String(value.to_owned());
            return;
        }
        attrs.push(json!({"name": key, "value": value}));
    }
}

/// Depth-first mutable lookup for the first XML node whose `name` attribute matches `target`.
pub fn find_xml_mut<'a>(node: &'a mut Value, target: &str) -> Option<&'a mut Value> {
    if xml_attr(node, "name") == Some(target) {
        return Some(node);
    }
    for child in node["children"].as_array_mut().into_iter().flatten() {
        if let Some(found) = find_xml_mut(child, target) {
            return Some(found);
        }
    }
    None
}

/// Normalizes `DashboardPanel` tags to `CharPanel` across a template subtree.
pub fn rename_dashboard_panels(node: &mut Value) {
    if node["name"] == "DashboardPanel" {
        node["name"] = Value::String("CharPanel".into());
    }
    for child in node["children"].as_array_mut().into_iter().flatten() {
        rename_dashboard_panels(child);
    }
}

/// Marks each named XML node in `names` as `visible="false"`.
pub fn hide_named(root: &mut Value, names: &[&str]) {
    for &name in names {
        if let Some(node) = find_xml_mut(root, name) {
            set_xml_attr(node, "visible", "false");
        }
    }
}

/// Moves a top-level `minimap` node under `ScreenUI` when both exist.
pub fn reparent_minimap_into_screen(root: &mut Value) {
    let map_idx = root["children"].as_array().and_then(|children| {
        children
            .iter()
            .position(|child| xml_attr(child, "name") == Some("minimap"))
    });
    let Some(idx) = map_idx else {
        return;
    };
    let Some(map_node) = root["children"]
        .as_array_mut()
        .and_then(|children| (idx < children.len()).then(|| children.remove(idx)))
    else {
        return;
    };
    if let Some(screen) = find_xml_mut(root, "ScreenUI") {
        if let Some(children) = screen["children"].as_array_mut() {
            children.insert(0, map_node);
            return;
        }
    }
    if let Some(children) = root["children"].as_array_mut() {
        children.insert(idx.min(children.len()), map_node);
    }
}

/// Expands a UI XML template through [`dialect::template`], resolving `XmlFile`
/// includes via `load_include` until all includes converge.
///
/// Returns an explicit error if any required include cannot be loaded or if
/// expansion does not converge within `MAX_INCLUDE_ROUNDS`.
pub fn expand_dialect_includes<F>(
    dialect_name: &str,
    root: Value,
    mut load_include: F,
) -> Result<Value, String>
where
    F: FnMut(&str) -> Result<Option<(String, Value)>, String>,
{
    let mut includes = serde_json::Map::new();
    let mut last_missing: Vec<String> = Vec::new();
    for round in 0..=MAX_INCLUDE_ROUNDS {
        let packet = json!({
            "dialect": dialect_name,
            "root": root,
            "includes": Value::Object(includes.clone()),
        });
        let bytes = serde_json::to_vec(&packet).map_err(|e| e.to_string())?;
        let out = dialect::template(&bytes)?;
        if let Some(tree) = out.get("tree") {
            return Ok(tree.clone());
        }
        let Some(missing) = out.get("missing").and_then(Value::as_array) else {
            return Err("UI dialect expansion returned neither tree nor missing list".into());
        };
        last_missing = missing
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        if round == MAX_INCLUDE_ROUNDS {
            break;
        }
        let before = includes.len();
        let mut unresolved = Vec::new();
        for name in &last_missing {
            if includes.contains_key(name) {
                continue;
            }
            if let Some((path, xml)) = load_include(name)? {
                includes.insert(name.clone(), json!({"path": path, "tree": xml}));
            } else {
                unresolved.push(name.clone());
            }
        }
        if unresolved.is_empty() && includes.len() == before {
            return Err(format!(
                "UI template includes made no progress: {last_missing:?}"
            ));
        }
        if !unresolved.is_empty() {
            return Err(format!(
                "unresolved UI template includes: {}",
                unresolved.join(", ")
            ));
        }
    }
    Err(format!(
        "UI template include expansion did not converge after {MAX_INCLUDE_ROUNDS} rounds (missing: {})",
        last_missing.join(", ")
    ))
}

/// Flattens an expanded XML UI tree into `ui_tree_create` flat node rows while
/// indexing node names and parent chains.
pub struct FlatTreeBuilder {
    next_id: u32,
    pub nodes: Vec<Value>,
    named: HashMap<String, Vec<u32>>,
    parent_of: HashMap<u32, u32>,
}

impl FlatTreeBuilder {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            nodes: Vec::new(),
            named: HashMap::new(),
            parent_of: HashMap::new(),
        }
    }

    pub fn emit(&mut self, xml: &Value, parent: Option<u32>) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        if let Some(p) = parent {
            self.parent_of.insert(id, p);
        }
        let kind = xml["name"].as_str().unwrap_or("Window").to_owned();
        let mut attrs = Vec::new();
        for a in xml["attributes"].as_array().into_iter().flatten() {
            if let (Some(k), Some(v)) = (a["name"].as_str(), a["value"].as_str()) {
                if k == "name" {
                    self.named.entry(v.to_owned()).or_default().push(id);
                }
                attrs.push(json!([k, v]));
            }
        }
        let mut child_ids = Vec::new();
        for child in xml["children"].as_array().into_iter().flatten() {
            let cid = self.emit(child, Some(id));
            child_ids.push(cid);
        }
        let mut row = json!({
            "id": id,
            "kind": kind,
            "attrs": attrs,
            "children": child_ids,
            "meta": {
                "sourceBindings": true,
                "choice": false,
                "slotBinding": Value::Null,
                "imageAliases": {},
                "controlOwner": false,
                "action": false,
                "pageActions": false,
            },
        });
        if !xml["dialect"].is_null() {
            row["dialect"] = xml["dialect"].clone();
        }
        self.nodes.push(row);
        id
    }

    pub fn find_under(&self, ancestor: u32, name: &str) -> Option<u32> {
        let candidates = self.named.get(name)?;
        candidates.iter().copied().find(|&id| {
            let mut cur = Some(id);
            while let Some(c) = cur {
                if c == ancestor {
                    return true;
                }
                cur = self.parent_of.get(&c).copied();
            }
            false
        })
    }

    pub fn first_named(&self, name: &str) -> Option<u32> {
        self.named.get(name).and_then(|v| v.first().copied())
    }

    pub fn ancestors(&self, target: u32) -> Vec<u32> {
        let mut chain = Vec::new();
        let mut cur = Some(target);
        while let Some(id) = cur {
            chain.push(id);
            cur = self.parent_of.get(&id).copied();
        }
        chain.reverse();
        chain
    }

    pub fn set_hud_binding(&mut self, host_id: u32, binding: Value) {
        if let Some(node) = self.nodes.iter_mut().find(|n| n["id"] == host_id) {
            node["meta"]["hudBinding"] = binding;
        }
    }
}

impl Default for FlatTreeBuilder {
    fn default() -> Self {
        Self::new()
    }
}

/// Collects every unique image / bitmap-font asset token referenced by flat UI
/// node rows and optional frame definitions.
pub fn collect_asset_tokens(nodes: &[Value], frames_xml: Option<&Value>) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut seen = HashSet::new();
    for node in nodes {
        for pair in node["attrs"].as_array().into_iter().flatten() {
            let Some(k) = pair[0].as_str() else { continue };
            let Some(v) = pair[1].as_str() else { continue };
            let is_image_attr = matches!(
                k,
                "texture"
                    | "selectedTexture"
                    | "image"
                    | "normalImage"
                    | "overImage"
                    | "downImage"
                    | "disableImage"
                    | "backImage"
                    | "frontImage"
                    | "gaugeImage"
                    | "needleImage"
                    | "bFont"
            );
            if is_image_attr && !v.is_empty() && seen.insert(v.to_owned()) {
                tokens.push(v.to_owned());
            }
        }
    }
    if let Some(frames) = frames_xml {
        for frame in frames["children"].as_array().into_iter().flatten() {
            for part in frame["children"].as_array().into_iter().flatten() {
                for attr in part["attributes"].as_array().into_iter().flatten() {
                    let Some(k) = attr["name"].as_str() else {
                        continue;
                    };
                    let Some(v) = attr["value"].as_str() else {
                        continue;
                    };
                    if k == "texture" && !v.is_empty() && seen.insert(v.to_owned()) {
                        tokens.push(v.to_owned());
                    }
                }
            }
        }
    }
    tokens
}

/// Resolves a node's logical UI bounds `[x, y, w, h]` from geometry rows,
/// falling back to walking `ancestors` with `query_rect` when the node is
/// hidden or geometry has not been laid out yet.
pub fn resolve_node_bounds<F>(
    geometry: &[f64],
    target_node: u32,
    ancestors: &[u32],
    logical_size: [f64; 2],
    mut query_rect: F,
) -> Option<[f64; 4]>
where
    F: FnMut(u32, &[f64; 4]) -> Option<Vec<f64>>,
{
    if let Some(bounds) = decode_geometry_bounds(geometry, target_node) {
        return Some(bounds);
    }
    if ancestors.is_empty() {
        return None;
    }
    let mut current = [0.0, 0.0, logical_size[0], logical_size[1]];
    let mut resolved_any = false;
    for &id in ancestors {
        if let Some(projected) = decode_geometry_bounds(geometry, id) {
            current = projected;
            resolved_any = true;
            continue;
        }
        if let Some(rect) = query_rect(id, &current) {
            if rect.len() >= 4
                && rect[..4].iter().all(|v| v.is_finite())
                && rect[2] > 0.0
                && rect[3] > 0.0
            {
                current = [rect[0], rect[1], rect[2], rect[3]];
                resolved_any = true;
            }
        }
    }
    (resolved_any && current[2] > 0.0 && current[3] > 0.0).then_some(current)
}

/// Compiles a `ui_tree_create` source JSON in an isolated pure-compute world
/// and resolves `target_node`'s authored logical bounds `[x, y, w, h]`.
pub fn compile_and_resolve_bounds(
    source: &Value,
    target_node: u32,
    ancestors: &[u32],
    logical_size: [f64; 2],
) -> Result<[f64; 4], String> {
    let mut world = World::new();
    let tree_id = tree::create(&mut world, &source.to_string())?;
    let geometry = tree::geometry(&world, tree_id).unwrap_or_default();
    let bounds = resolve_node_bounds(
        &geometry,
        target_node,
        ancestors,
        logical_size,
        |id, parent| tree::rectangle(&world, tree_id, id, parent, "").ok(),
    )
    .ok_or_else(|| format!("unable to resolve UI bounds for node {target_node}"))?;
    let _ = tree::remove(&mut world, tree_id);
    Ok(bounds)
}

/// Projects an authored logical UI rect `[rx, ry, rw, rh]` inside `logical_ui`
/// into physical framebuffer coordinates `[left, top, width, height]` using
/// uniform aspect-preserving letterboxing.
pub fn viewport_rect_for_logical_bounds(
    physical: [u32; 2],
    logical_ui: [f64; 2],
    window_rect: [f64; 4],
) -> (f64, f64, f64, f64) {
    let [sw, sh] = [f64::from(physical[0]), f64::from(physical[1])];
    let [lw, lh] = logical_ui;
    let [rx, ry, rw, rh] = window_rect;
    let ratio = (sw / lw).min(sh / lh);
    let origin_x = (sw - lw * ratio) * 0.5;
    let origin_y = (sh - lh * ratio) * 0.5;
    (
        origin_x + rx * ratio,
        origin_y + ry * ratio,
        rw * ratio,
        rh * ratio,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eighth_include_wave_is_validated_without_loading_a_ninth() {
        let include = |i| json!({"name":"XmlFile","attributes":[{"name":"file","value":format!("part{i}")}],"children":[]});
        for count in [8, 9] {
            let mut calls = 0;
            let result = expand_dialect_includes("Modern", include(0), |name| {
                calls += 1;
                let child = if calls == count {
                    json!({"name":"Container","attributes":[],"children":[]})
                } else {
                    include(calls)
                };
                Ok(Some((format!("stage_/common/{name}.bml"), child)))
            });
            assert_eq!(calls, 8);
            assert_eq!(result.is_ok(), count == 8, "{result:?}");
        }
    }

    #[test]
    fn expand_dialect_includes_resolves_and_fails_on_missing_include() {
        let root = json!({
            "name": "Window",
            "attributes": [{"name": "name", "value": "root"}],
            "children": [
                {
                    "name": "XmlFile",
                    "attributes": [{"name": "file", "value": "missing_panel"}],
                    "children": []
                }
            ]
        });
        let err = expand_dialect_includes("Monocoque", root.clone(), |_| Ok(None)).unwrap_err();
        assert!(err.contains("missing_panel"), "{err}");

        let expanded = expand_dialect_includes("Monocoque", root, |name| {
            assert_eq!(name, "missing_panel");
            Ok(Some((
                "stage_/missing_panel.bml".into(),
                json!({
                    "name": "Window",
                    "attributes": [{"name": "name", "value": "includedPanel"}],
                    "children": []
                }),
            )))
        })
        .unwrap();
        let children = expanded["children"].as_array().unwrap();
        assert_eq!(children.len(), 1);
        assert_eq!(xml_attr(&children[0], "name"), Some("includedPanel"));
    }

    #[test]
    fn compile_and_resolve_bounds_reads_authored_minimap_rect_from_tree() {
        let xml = json!({
            "name": "Window",
            "attributes": [
                {"name": "name", "value": "root"},
                {"name": "windowRect", "value": "0 0 800 600"}
            ],
            "children": [
                {
                    "name": "Window",
                    "attributes": [
                        {"name": "name", "value": "minimap"},
                        {"name": "windowRect", "value": "576 209 768 401"},
                        {"name": "visible", "value": "false"}
                    ],
                    "children": []
                }
            ]
        });
        let mut builder = FlatTreeBuilder::new();
        let root_id = builder.emit(&xml, None);
        let minimap = builder.first_named("minimap").unwrap();
        let ancestors = builder.ancestors(minimap);
        let source = json!({
            "root": root_id,
            "sourceRows": true,
            "coordinateSpace": {"width": 800, "height": 600},
            "resources": {"frames": Value::Null, "assets": {}},
            "defaults": {},
            "nodes": builder.nodes,
        });
        let bounds =
            compile_and_resolve_bounds(&source, minimap, &ancestors, [800.0, 600.0]).unwrap();
        assert_eq!(bounds, [576.0, 209.0, 192.0, 192.0]);
    }

    #[test]
    fn viewport_projection_scales_across_hidpi_sizes() {
        let (left, top, w, h) = viewport_rect_for_logical_bounds(
            [2560, 1440],
            [1024.0, 768.0],
            [800.0, 200.0, 200.0, 200.0],
        );
        assert!((left - (320.0 + 800.0 * 1.875)).abs() < 1e-6);
        assert!((top - (200.0 * 1.875)).abs() < 1e-6);
        assert!((w - 200.0 * 1.875).abs() < 1e-6);
        assert!((h - 200.0 * 1.875).abs() < 1e-6);
    }

    #[test]
    fn geometry_bounds_decoder_applies_projection_and_horizontal_offset() {
        let mut row = [0.0f64; 17];
        row[0] = 42.0;
        row[1] = 100.0;
        row[2] = 50.0;
        row[3] = 200.0;
        row[4] = 150.0;
        row[10] = 1.0;
        row[11] = 1.28;
        row[12] = 1.28;
        row[13] = 10.0;
        row[14] = 20.0;
        row[15] = 5.0;
        let bounds = decode_geometry_bounds(&row, 42).unwrap();
        assert!((bounds[0] - (100.0 * 1.28 + 10.0 + 5.0)).abs() < 1e-6);
        assert!((bounds[1] - (50.0 * 1.28 + 20.0)).abs() < 1e-6);
        assert!((bounds[2] - 200.0 * 1.28).abs() < 1e-6);
        assert!((bounds[3] - 150.0 * 1.28).abs() < 1e-6);
        assert!(decode_geometry_bounds(&row, 99).is_none());
    }
}
