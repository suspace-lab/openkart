use super::node::{
    text_safe, Fields, MetadataPatch, NodeDelta, NodeEdit, NodeMotion, PresentationUpdates,
    TextField,
};
use super::{entity, id, parse, text, yes, LayoutDefaults, Node, Result, Tree};
use crate::tree_animation::PanelScale;
pub(super) use crate::tree_source::source_field::SourceField;
pub(super) use crate::tree_source::source_field::{source_metadata, SourceMetadata};
use crate::tree_source::{
    CompiledFonts, CompiledSource, CompiledWidgets, PresentationBindings, PresentationField,
    SourceFontDependencies, SourceInput, SourceResources,
};
use bevy_ecs::world::World;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(super) struct PatchHeader {
    authored: bool,
    replaces_sources: bool,
    root: Result<Option<u32>>,
    removed: Result<Vec<u32>>,
}

impl PatchHeader {
    pub(super) fn from_wire(wire: &Value) -> Self {
        Self {
            authored: yes(&wire["sourceRows"]),
            replaces_sources: !wire["resources"].is_null() || !wire["defaults"].is_null(),
            root: (!wire["root"].is_null())
                .then(|| id(&wire["root"]))
                .transpose(),
            removed: wire["remove"]
                .as_array()
                .into_iter()
                .flatten()
                .map(id)
                .collect(),
        }
    }

    fn permits_local_edit(&self, root: u32) -> Result<bool> {
        if self.replaces_sources {
            return Ok(false);
        }
        let root_matches = self
            .root
            .as_ref()
            .map_err(String::clone)?
            .is_none_or(|next| next == root);
        Ok(root_matches && self.removed.as_ref().is_ok_and(Vec::is_empty))
    }
}

enum SourceUpdate {
    Keep,
    Resources(Arc<SourceResources>),
    Defaults {
        layout: Box<LayoutDefaults>,
        resources: Arc<SourceResources>,
    },
}

impl SourceUpdate {
    fn from_wire(wire: &Value) -> Self {
        if !wire["resources"].is_null() {
            Self::Resources(Arc::new(SourceResources::from_wire(&wire["resources"])))
        } else if !wire["defaults"].is_null() {
            Self::Defaults {
                layout: Box::new(LayoutDefaults::from_wire(&wire["defaults"])),
                resources: Arc::new(SourceResources::from_wire(&wire["defaults"]["resources"])),
            }
        } else {
            Self::Keep
        }
    }

    fn compile_resources(&self, tree: &Tree) -> Arc<SourceResources> {
        match self {
            Self::Resources(resources) => Arc::clone(resources),
            Self::Keep | Self::Defaults { .. } => Arc::clone(&tree.source_resources),
        }
    }

    fn apply(self, tree: &mut Tree) {
        match self {
            Self::Keep => {}
            Self::Resources(resources) => tree.source_resources = resources,
            Self::Defaults { layout, resources } => {
                tree.defaults = *layout;
                tree.source_resources = resources;
            }
        }
    }
}

pub(super) fn source_resources(v: &Value, previous: Option<&Tree>) -> Arc<SourceResources> {
    if !v["resources"].is_null() {
        Arc::new(SourceResources::from_wire(&v["resources"]))
    } else if let Some(tree) = previous {
        Arc::clone(&tree.source_resources)
    } else {
        Arc::new(SourceResources::from_wire(&v["defaults"]["resources"]))
    }
}

pub(super) fn take_sources(v: &mut Value) -> Option<Vec<Value>> {
    v.get_mut("nodes")
        .and_then(Value::as_array_mut)
        .map(std::mem::take)
}

pub(super) fn compile_sources(
    world: &World,
    rows: Option<Vec<Value>>,
    defaults: &LayoutDefaults,
    resources: &SourceResources,
) -> Result<Option<Vec<SourceInput>>> {
    rows.map(|rows| {
        rows.into_iter()
            .map(|row| crate::tree_source::compile(world, row, resources, defaults))
            .collect()
    })
    .transpose()
}

fn paint_attributes<'a>(keys: impl IntoIterator<Item = &'a String>, text_safe: bool) -> bool {
    keys.into_iter().all(|key| {
        matches!(
            key.as_str(),
            "defaultVal"
                | "uvRect"
                | "focusedUv"
                | "ordinaryUv"
                | "disableUv"
                | "disabledUv"
                | "textColor"
                | "textColor2"
                | "textOpacity"
                | "color"
                | "hudFillX"
                | "hudFillY"
                | "hudOffsetX"
                | "hudOpacity"
                | "hudBlink"
                | "hudSkipPaint"
        ) || text_safe && matches!(key.as_str(), "text" | "stateText" | "caption")
    })
}

// Visibility changes remove layouts even for decorative panels. Keep them
// separate from paint-only attributes and recompute the actual layout.
fn hud_leaf(tree: &Tree, node: &Node) -> bool {
    matches!(node.kind.as_str(), "Panel" | "CharPanel")
        && (node.a("hudSourceTemplate").is_some() || node.is("hudSlotIcon"))
        && node.children.is_empty()
        && ["windowRect", "windowSize", "leftTopWH", "leftTopTex"]
            .iter()
            .any(|key| node.a(key).is_some())
        && node.motion.is_none()
        && node.animation_inputs.icon.is_none()
        && node.animation_inputs.panel.is_none()
        && node.slot_binding.is_none()
        && node.choice_binding.is_none()
        && !node.is("useAlphaFade")
        && !tree.fade_starts.contains_key(&node.id)
        && node.presentation.hit_mask == 0
        && !node.presentation.button
        && !node.presentation.action
        && !node.presentation.owner
        && text_safe(node)
        && tree.can_recompute_layout()
}

struct LocalPatch {
    nodes: Vec<Node>,
    relayout: bool,
}

// Only a closed allowlist can skip graph/layout validation. Stage every touched
// node before mutation: a malformed later row must not partially apply a frame.
fn local_patch(
    tree: &Tree,
    header: &PatchHeader,
    rows: Option<&[NodeEdit]>,
) -> Result<Option<LocalPatch>> {
    if !header.permits_local_edit(tree.root)? {
        return Ok(None);
    }
    let Some(rows) = rows else {
        return Ok(None);
    };
    let mut seen = BTreeSet::new();
    let mut relayout = false;
    let mut staged = Vec::with_capacity(rows.len());
    for row in rows {
        let node_id = row.node_id()?;
        let Some(old) = tree.nodes.get(&node_id) else {
            return Ok(None);
        };
        if !seen.insert(node_id) {
            return Ok(None);
        }
        let text_safe = text_safe(old);
        match row {
            NodeEdit::Replace(_) | NodeEdit::Compiled(_) => return Ok(None),
            NodeEdit::Raw(row) => {
                let Some(patch) = row.partial() else {
                    return Ok(None);
                };
                if patch.changes_structure() {
                    return Ok(None);
                }
                let visibility = patch.attribute_keys()?.any(|key| key == "visible");
                if visibility && !hud_leaf(tree, old)
                    || !paint_attributes(
                        patch.attribute_keys()?.filter(|key| *key != "visible"),
                        text_safe,
                    )
                    || !patch.paint_metadata(text_safe)?
                {
                    // Sliding windows mix geometry, visibility and paint.
                    // The topology remains valid. Recompute every layout,
                    // excluding trees whose layout mutates choices or slots.
                    if !tree.can_recompute_layout()
                        || rows.len() == 1
                            && !patch.attribute_keys()?.any(|key| {
                                matches!(key.as_str(), "windowRect" | "nativeControlStartMs")
                            })
                    {
                        return Ok(None);
                    }
                    relayout = true;
                }
                relayout |= visibility;
                staged.push(patch.apply(old)?);
            }
            NodeEdit::Change { delta, .. } => {
                if delta.kind.is_some()
                    || delta.children.is_some()
                    || delta.motion.is_some()
                    || delta.panel.is_some()
                    || delta.widgets.is_some()
                    || delta
                        .fonts
                        .as_ref()
                        .is_some_and(|fonts| !fonts.paint_only(text_safe))
                    || delta.presentation.is_some()
                    || !paint_attributes(delta.attrs.keys(), text_safe)
                    || !text_safe && !delta.text.is_empty()
                    || delta
                        .meta
                        .as_ref()
                        .is_some_and(|meta| !meta.paint_only(text_safe))
                {
                    return Ok(None);
                }
                staged.push(old.apply_delta(delta.clone())?);
            }
        }
    }
    Ok(Some(LocalPatch {
        nodes: staged,
        relayout,
    }))
}

// A position sample cannot change graph topology, resources or animation
// bindings. Reuse the accepted graph, keeping the full layout walk for clipping,
// anchors and hit geometry. Choices and slots also write node state during
// layout, so those trees retain the complete candidate transaction.
pub(super) fn motion_offsets(
    tree: &Tree,
    header: &PatchHeader,
    rows: Option<&[NodeEdit]>,
) -> Option<Vec<(u32, NodeMotion)>> {
    if !tree.can_recompute_layout() || !header.permits_local_edit(tree.root).ok()? {
        return None;
    }
    let mut seen = BTreeSet::new();
    rows?
        .iter()
        .map(|row| {
            let node_id = row.node_id().ok()?;
            if !seen.insert(node_id) {
                return None;
            }
            let next = match row {
                NodeEdit::Raw(row) => row.partial()?.translation_sample()?,
                NodeEdit::Change { delta, .. }
                    if delta.kind.is_none()
                        && delta.children.is_none()
                        && delta.attrs.is_empty()
                        && delta.text.is_empty()
                        && delta.presentation.is_none()
                        && delta.panel.is_none()
                        && delta.fonts.is_none()
                        && delta.widgets.is_none()
                        && delta.meta.is_none() =>
                {
                    delta.motion.as_ref()?.as_ref()?.clone()
                }
                _ => return None,
            };
            let before = tree.nodes.get(&node_id)?.motion.as_ref()?;
            Some((node_id, before.translation(next)?))
        })
        .collect()
}

/// The accepted authored identity, ordered attributes and children are retained
/// separately from the live node. Host metadata is compared at the patch edge.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SourceRow {
    pub(super) kind: String,
    pub(super) attrs: Vec<[String; 2]>,
    pub(super) children: Vec<u32>,
    pub(super) meta: SourceMetadata,
}

impl SourceRow {
    fn accepted(node: &Node, attrs: Vec<[String; 2]>, meta: SourceMetadata) -> Self {
        Self {
            kind: node.kind.clone(),
            attrs,
            children: node.children.clone(),
            meta,
        }
    }

    fn effective_attrs(&self) -> BTreeMap<&str, &str> {
        let mut attrs = BTreeMap::new();
        for [key, value] in &self.attrs {
            attrs.entry(key.as_str()).or_insert(value.as_str());
        }
        attrs
    }
}

enum SourceEdits {
    Replace,
    Patch {
        text: BTreeMap<TextField, String>,
        extra_metadata: Option<MetadataPatch>,
    },
}

impl SourceEdits {
    fn read(
        wire: &Map<String, Value>,
        before: Option<&SourceRow>,
        current: &SourceMetadata,
    ) -> Self {
        let Some(before) = before else {
            return Self::Replace;
        };
        // A missing key removes its old binding. An explicit null remains an
        // authored value and can still be applied as a partial edit.
        if before.meta.keys().any(|key| !current.contains_key(key)) {
            return Self::Replace;
        }
        let mut strings = BTreeMap::new();
        let mut extra_metadata = Vec::new();
        for (key, value) in wire {
            if key == "motion" || before.meta.get(key) == current.get(key) {
                continue;
            }
            if let Some(field) = TextField::from_key(key) {
                strings.insert(field, text(value).to_owned());
            } else {
                extra_metadata.push((key, value));
            }
        }
        Self::Patch {
            text: strings,
            extra_metadata: (!extra_metadata.is_empty())
                .then(|| MetadataPatch::from_wire(extra_metadata)),
        }
    }
}

pub(super) struct AcceptedInput {
    pub node: Node,
    pub source: SourceRow,
    edits: SourceEdits,
    presentation: Option<Arc<PresentationBindings>>,
    panel: Option<Arc<PanelScale>>,
    fonts: Option<CompiledFonts>,
    widgets: Option<CompiledWidgets>,
}

impl SourceInput {
    fn node_id(&self) -> Result<u32> {
        match self {
            Self::RawJson(row) => id(&row["id"]),
            Self::Compiled(source) => Ok(source.node.id),
        }
    }

    pub(super) fn accept(self, before: Option<&SourceRow>) -> Result<AcceptedInput> {
        let (mut node, attrs, metadata, presentation, panel, fonts, widgets) = match self {
            Self::RawJson(mut row) => {
                let node = Node::parse(&row)?;
                let attrs = Node::authored_attrs(&row);
                let Value::Object(metadata) = std::mem::take(&mut row["meta"]) else {
                    unreachable!("validated UI metadata");
                };
                (node, attrs, metadata, None, None, None, None)
            }
            Self::Compiled(source) => {
                let CompiledSource {
                    node,
                    attrs,
                    metadata,
                    presentation,
                    panel,
                    fonts,
                    widgets,
                } = *source;
                (
                    node,
                    attrs,
                    metadata,
                    Some(presentation),
                    panel,
                    Some(fonts),
                    Some(widgets),
                )
            }
        };
        let mut current = source_metadata(&metadata);
        if let Some(presentation) = &presentation {
            current.extend(presentation.source_metadata());
        }
        if let Some(panel) = &panel {
            current.insert("panelPhase".into(), SourceField::read(panel.as_ref()));
        }
        if let Some(fonts) = &fonts {
            current.extend(fonts.source_metadata());
        }
        if let Some(widgets) = &widgets {
            current.extend(widgets.source_metadata());
        }
        let edits = SourceEdits::read(&metadata, before, &current);
        if let Some(bindings) = &presentation {
            node = node.with_metadata(&metadata, Some(bindings), panel.clone(), fonts.as_ref())?;
        }
        if let Some(widgets) = &widgets {
            node = node.with_widgets(widgets);
        }
        let source = SourceRow::accepted(&node, attrs, current);
        Ok(AcceptedInput {
            node,
            source,
            edits,
            presentation,
            panel,
            fonts,
            widgets,
        })
    }

    fn into_edit(self) -> NodeEdit {
        match self {
            Self::RawJson(row) => NodeEdit::from_wire(row),
            Self::Compiled(source) => NodeEdit::Compiled(source),
        }
    }
}

pub(super) struct SourceRowsPatch {
    rows: Vec<(u32, SourceRow)>,
    removed: Vec<u32>,
    fields: Vec<(u32, usize, String)>,
    field_metadata: Vec<(u32, SourceMetadata)>,
}

impl SourceRowsPatch {
    fn apply(self, rows: &mut BTreeMap<u32, SourceRow>) {
        for (id, row) in self.rows {
            rows.insert(id, row);
        }
        for (id, index, value) in self.fields {
            rows.get_mut(&id).expect("validated typed UI source").attrs[index][1] = value;
        }
        for (id, metadata) in self.field_metadata {
            rows.get_mut(&id)
                .expect("validated typed UI source")
                .meta
                .extend(metadata);
        }
        // Preserve the accepted packet's insert-then-remove order, including a
        // node supplied in both lists. This commit cannot fail validation.
        for id in self.removed {
            rows.remove(&id);
        }
    }
}

pub(super) fn source_delta(
    tree: &Tree,
    header: &PatchHeader,
    incoming: Vec<SourceInput>,
) -> Result<(Vec<NodeEdit>, SourceRowsPatch)> {
    // Compare compiled rows with the accepted source, including metadata
    // shape. The editable graph receives native nodes and deltas directly.
    let mut rows = Vec::with_capacity(incoming.len());
    let mut changed = Vec::new();
    let mut seen = BTreeSet::new();
    for row in incoming {
        let node_id = row.node_id()?;
        if !seen.insert(node_id) {
            return Err("Duplicate UI source row".into());
        }
        let before = tree.source_rows.get(&node_id);
        let AcceptedInput {
            node: next,
            source: accepted,
            edits,
            presentation,
            panel,
            fonts,
            widgets,
        } = row.accept(before)?;
        if let (
            Some(before),
            SourceEdits::Patch {
                text,
                extra_metadata,
            },
        ) = (before, edits)
        {
            if before != &accepted {
                let old_meta = &before.meta;
                let next_meta = &accepted.meta;
                let mut delta = NodeDelta {
                    kind: (before.kind != next.kind).then_some(next.kind),
                    children: (before.children != next.children).then_some(next.children),
                    motion: (old_meta.get("motion") != next_meta.get("motion"))
                        .then_some(next.motion),
                    panel: panel
                        .filter(|_| old_meta.get("panelPhase") != next_meta.get("panelPhase")),
                    fonts: fonts.and_then(|fonts| fonts.changed(old_meta, next_meta)),
                    widgets: widgets.and_then(|widgets| widgets.changed(old_meta, next_meta)),
                    text,
                    meta: extra_metadata,
                    ..NodeDelta::default()
                };
                let before_attrs = before.effective_attrs();
                for (key, value) in &next.attrs {
                    if before_attrs.get(key.as_str()).copied() != Some(value.as_str()) {
                        delta.attrs.insert(key.clone(), Some(value.clone()));
                    }
                }
                for key in before_attrs.keys().copied() {
                    if !next.attrs.contains_key(key) {
                        delta.attrs.insert(key.to_owned(), None);
                    }
                }
                if let Some(bindings) = presentation {
                    let fields: Vec<_> = PresentationField::ALL
                        .into_iter()
                        .filter(|field| {
                            field.produced(&bindings)
                                && old_meta.get(field.key()) != next_meta.get(field.key())
                        })
                        .collect();
                    if !fields.is_empty() {
                        delta.presentation = Some(PresentationUpdates { fields, bindings });
                    }
                }
                if !delta.is_empty() {
                    changed.push(NodeEdit::Change { id: node_id, delta });
                }
            }
        } else {
            changed.push(NodeEdit::Replace(Box::new(next)));
        }
        rows.push((node_id, accepted));
    }
    let removed = header.removed.clone()?;
    Ok((
        changed,
        SourceRowsPatch {
            rows,
            removed,
            fields: Vec::new(),
            field_metadata: Vec::new(),
        },
    ))
}

// Immutable canonical JSON preserves all metadata, missing/null fields, array
// order (including duplicate attrs), f64 roundtrips and signed zero. Comparing
// before Node::parse/compile also avoids rebuilding unchanged compiled metadata.
// Arc keeps atomic Tree clones from duplicating these bounded string buffers.
const RAW_SOURCE_BYTES: usize = 2 * 1024 * 1024;
const RAW_SOURCE_ROWS: usize = 4096;

#[derive(Clone, Default)]
pub(super) struct RawSources {
    pub(super) rows: BTreeMap<u32, Arc<str>>,
    bytes: usize,
}

pub(super) struct RawSourcesPatch {
    reset: bool,
    touched: Vec<u32>,
    rows: Vec<(u32, Arc<str>)>,
    removed: Vec<u32>,
}

impl RawSourcesPatch {
    pub(super) fn apply(self, cache: &mut RawSources) {
        if self.reset {
            *cache = RawSources::default();
        }
        for id in self.touched.into_iter().chain(self.removed) {
            if let Some(old) = cache.rows.remove(&id) {
                cache.bytes -= old.len();
            }
        }
        for (id, row) in self.rows {
            if let Some(old) = cache.rows.remove(&id) {
                cache.bytes -= old.len();
            }
            if row.len() > RAW_SOURCE_BYTES {
                continue;
            }
            if cache.bytes + row.len() > RAW_SOURCE_BYTES || cache.rows.len() >= RAW_SOURCE_ROWS {
                *cache = RawSources::default();
            }
            cache.bytes += row.len();
            cache.rows.insert(id, row);
        }
        // Every cached ID belongs to the accepted tree: layout validation caps
        // it at 4096 nodes, while the paint path only patches existing nodes.
        debug_assert!(cache.rows.len() <= RAW_SOURCE_ROWS);
    }
}

pub(super) fn stage_raw_sources(
    world: &World,
    tree: Option<&Tree>,
    header: &PatchHeader,
    incoming: Option<&mut Vec<Value>>,
    resources: &SourceResources,
) -> Result<RawSourcesPatch> {
    let mut staged = RawSourcesPatch {
        reset: tree.is_none(),
        touched: vec![],
        rows: vec![],
        removed: vec![],
    };
    // Full/partial compiled patches can change accepted state without authored
    // rows. Resource/default replacement may affect every compiler dependency.
    // Invalidate only on successful commit; rejected packets retain the cache.
    if tree.is_some() && (!header.authored || header.replaces_sources) {
        staged.reset = true;
        return Ok(staged);
    }
    let Some(incoming) = incoming else {
        return Ok(staged);
    };
    let mut seen = BTreeSet::new();
    // This stage is only an optimization. For ambiguous/invalid identities,
    // preserve the complete packet so compile_sources -> source_delta reports
    // the first validation error (which may precede the bad ID or duplicate).
    let identities: Option<Vec<_>> = incoming
        .iter()
        .map(|row| id(&row["id"]).ok().filter(|node_id| seen.insert(*node_id)))
        .collect();
    let Some(identities) = identities.filter(|_| header.removed.is_ok()) else {
        staged.reset = true;
        return Ok(staged);
    };
    staged.removed = header
        .removed
        .as_ref()
        .expect("validated removal identities")
        .clone();
    let mut unchanged = BTreeSet::new();
    let mut staged_bytes = 0;
    for (node_id, row) in identities.iter().copied().zip(incoming.iter()) {
        // Mutable Face font/glyph owners have no accepted metadata generation
        // schema. Keep compiling these rows until release, reuse and eviction
        // stamps are tracked; live immutable bitmap/filter chains and pure rows
        // can still skip compilation.
        if !SourceFontDependencies::from_wire(row).reusable(world, resources) {
            staged.touched.push(node_id);
            continue;
        }
        let raw = serde_json::to_string(row).map_err(|_| "Invalid UI source row")?;
        if tree.is_some_and(|tree| {
            tree.raw_sources
                .rows
                .get(&node_id)
                .is_some_and(|old| old.as_ref() == raw)
        }) {
            unchanged.insert(node_id);
        } else {
            staged.touched.push(node_id);
            if staged_bytes + raw.len() <= RAW_SOURCE_BYTES {
                staged_bytes += raw.len();
                staged.rows.push((node_id, Arc::from(raw)));
            }
        }
    }
    // Removed IDs win over supplied rows, matching source_delta and Tree patch.
    staged.rows.retain(|(id, _)| !staged.removed.contains(id));
    if tree.is_some() && !unchanged.is_empty() {
        let mut identities = identities.into_iter();
        incoming.retain(|_| {
            !unchanged.contains(&identities.next().expect("one source identity per row"))
        });
    }
    Ok(staged)
}

// Structural and general layout edits validate a full candidate. Paint,
// decorative HUD visibility and motion samples can stage only touched rows.
pub fn patch(world: &mut World, handle: u32, source: &str) -> Result<u32> {
    try_patch_with_fields(world, handle, source, &[], &[])
}

pub fn patch_fields(
    world: &mut World,
    handle: u32,
    source: &str,
    rows: &[u32],
    strings: &[u16],
) -> Result<u32> {
    if rows.is_empty() && !strings.is_empty() {
        return Err("Invalid typed UI field packet".into());
    }
    try_patch_with_fields(world, handle, source, rows, strings)
}

// Keep validation and commit errors independent of the host boundary,
// including in native tests. Layout-dependent updates always stage a complete
// candidate.
pub(super) fn try_patch_with_fields(
    world: &mut World,
    handle: u32,
    source: &str,
    rows: &[u32],
    strings: &[u16],
) -> Result<u32> {
    let e = entity(world, handle)?;
    let mut input = parse(source)?;
    let mut fields = if rows.is_empty() {
        None
    } else {
        Some(Fields::read(
            world.get::<Tree>(e).unwrap(),
            &input,
            rows,
            strings,
        )?)
    };
    if let Some(fields) = &mut fields {
        fields.compile_dependencies(world, world.get::<Tree>(e).unwrap())?;
    }
    let tree = world.get::<Tree>(e).ok_or("Stale UI entity")?;
    let header = PatchHeader::from_wire(&input);
    let update = SourceUpdate::from_wire(&input);
    let resources = update.compile_resources(tree);
    let mut wire_rows = take_sources(&mut input);
    let mut raw_sources =
        stage_raw_sources(world, Some(tree), &header, wire_rows.as_mut(), &resources)?;
    let incoming = compile_sources(world, wire_rows, &tree.defaults, &resources)?;
    let (mut rows, mut source_rows) = if header.authored {
        let incoming = incoming.ok_or("Missing UI source rows")?;
        let (edits, rows) = source_delta(tree, &header, incoming)?;
        (Some(edits), Some(rows))
    } else {
        (
            incoming.map(|rows| rows.into_iter().map(SourceInput::into_edit).collect()),
            None,
        )
    };
    if let Some(fields) = &mut fields {
        fields.merge(rows.as_mut().expect("typed sourceRows checked"));
        raw_sources
            .touched
            .extend(fields.edits.iter().map(|(node, _, _)| *node));
        source_rows
            .as_mut()
            .expect("typed sourceRows checked")
            .fields
            .append(&mut fields.edits);
        source_rows
            .as_mut()
            .expect("typed sourceRows checked")
            .field_metadata
            .append(&mut fields.metadata);
    }
    let staged = local_patch(
        world.get::<Tree>(e).ok_or("Stale UI entity")?,
        &header,
        rows.as_deref(),
    )?;
    if let Some(staged) = staged {
        let mut tree = world.get_mut::<Tree>(e).unwrap();
        if staged.relayout {
            // Swap only staged rows. Layout and its revision are published
            // together, before committing either source cache.
            let fades = tree.fade_starts.clone();
            let previous: Vec<_> = staged
                .nodes
                .into_iter()
                .map(|node| {
                    let hidden = tree.nodes[&node.id].hidden();
                    update_fade(&mut tree, &node, hidden);
                    tree.nodes
                        .insert(node.id, node)
                        .expect("existing local node")
                })
                .collect();
            if let Err(error) = tree.recompute_layout() {
                tree.fade_starts = fades;
                for node in previous {
                    tree.nodes.insert(node.id, node);
                }
                return Err(error);
            }
        } else if !staged.nodes.is_empty() {
            for node in staged.nodes {
                tree.nodes.insert(node.id, node);
            }
            tree.paint_dirty = true;
        }
        if let Some(rows) = source_rows {
            rows.apply(&mut tree.source_rows);
        }
        raw_sources.apply(&mut tree.raw_sources);
        return Ok(tree.revision);
    }
    if let Some(offsets) = motion_offsets(
        world.get::<Tree>(e).ok_or("Stale UI entity")?,
        &header,
        rows.as_deref(),
    ) {
        let mut tree = world.get_mut::<Tree>(e).unwrap();
        tree.apply_motion_offsets(offsets)?;
        if let Some(rows) = source_rows {
            rows.apply(&mut tree.source_rows);
        }
        raw_sources.apply(&mut tree.raw_sources);
        return Ok(tree.revision);
    }
    let mut next = world.get::<Tree>(e).ok_or("Stale UI entity")?.clone();
    if let Some(rows) = rows {
        for row in rows {
            let node_id = row.node_id()?;
            let old = next.nodes.get(&node_id);
            let was_hidden = old.is_some_and(Node::hidden);
            let node = row.apply(old)?;
            update_fade(&mut next, &node, was_hidden);
            next.nodes.insert(node.id, node);
        }
    }
    for node_id in header.removed? {
        next.nodes.remove(&node_id);
        next.fade_starts.remove(&node_id);
    }
    if let Some(root) = header.root? {
        next.root = root;
    }
    update.apply(&mut next);
    if let Some(rows) = source_rows {
        rows.apply(&mut next.source_rows);
    }
    next.validate()?;
    next.geometry_dirty = true;
    next.paint_dirty = true;
    next.relayout()?;
    raw_sources.apply(&mut next.raw_sources);
    let revision = next.revision;
    world.entity_mut(e).insert(next);
    Ok(revision)
}

fn update_fade(tree: &mut Tree, node: &Node, was_hidden: bool) {
    if node.is("useAlphaFade") && !node.hidden() {
        if was_hidden {
            tree.fade_starts.insert(node.id, None);
        }
    } else {
        tree.fade_starts.remove(&node.id);
    }
}
