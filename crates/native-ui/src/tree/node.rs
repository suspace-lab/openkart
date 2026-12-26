use super::constraints::LayoutConstraint;
use super::patch_and_query::{SourceField, SourceMetadata};
use super::{at, frame_client, id, number, parse_numbers, require, text, yes, Rect, Result, Tree};
use crate::bindings::{HudBinding, SlotBinding};
use crate::choices::ChoiceBinding;
use crate::tree_animation::{AnimationEdits, AnimationInputs, PanelScale};
use crate::tree_source::{
    CompiledFonts, CompiledSource, CompiledWidgets, FrameSource, ImageSize, PresentationBindings,
    PresentationField,
};
use bevy_ecs::world::World;
use serde::Deserialize;
use serde_json::{value::RawValue, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};

pub(super) enum NodeEdit {
    Raw(Box<RawNodeEdit>),
    Compiled(Box<CompiledSource>),
    Replace(Box<Node>),
    Change { id: u32, delta: NodeDelta },
}

pub(super) struct RawNodeEdit {
    node_id: Result<u32>,
    operation: RawOperation,
}

enum RawOperation {
    Replace(Result<Box<Node>>),
    Patch {
        patch: RawNodePatch,
        missing_node_error: &'static str,
    },
}

impl RawNodeEdit {
    pub(super) fn partial(&self) -> Option<&RawNodePatch> {
        match &self.operation {
            RawOperation::Replace(_) => None,
            RawOperation::Patch { patch, .. } => Some(patch),
        }
    }
}

type AttributeEdits = Vec<(String, Result<Option<String>>)>;

pub(super) struct RawNodePatch {
    kind: Option<Result<String>>,
    children: Option<Result<Vec<u32>>>,
    attrs: Option<Result<AttributeEdits>>,
    meta: Option<Result<RawMetadataPatch>>,
    motion_row: bool,
}

struct RawMetadataPatch {
    fields: MetadataPatch,
    motion: Option<Option<NodeMotion>>,
}

impl RawNodePatch {
    fn from_wire(wire: &Value) -> Self {
        let kind = wire.get("kind").map(|kind| {
            let kind = text(kind);
            if kind.is_empty() {
                Err("Invalid UI node type".into())
            } else {
                Ok(kind.to_owned())
            }
        });
        let children = wire.get("children").map(|children| {
            children
                .as_array()
                .ok_or("Invalid UI child patch")?
                .iter()
                .map(id)
                .collect()
        });
        let attrs = wire.get("attrsPatch").map(|attrs| {
            Ok(attrs
                .as_object()
                .ok_or("Invalid UI attribute patch")?
                .iter()
                .map(|(key, value)| {
                    let value = if value.is_null() {
                        Ok(None)
                    } else {
                        value
                            .as_str()
                            .map(|value| Some(value.to_owned()))
                            .ok_or_else(|| "Invalid UI attribute value".into())
                    };
                    (key.clone(), value)
                })
                .collect())
        });
        let meta = wire.get("metaPatch").map(|meta| {
            let wire = meta.as_object().ok_or("Invalid UI metadata patch")?;
            let motion = wire.get("motion").map(NodeMotion::from_wire);
            let fields = MetadataPatch::from_wire(wire.iter().filter(|(key, _)| *key != "motion"));
            Ok(RawMetadataPatch { fields, motion })
        });
        Self {
            kind,
            children,
            attrs,
            meta,
            motion_row: wire.as_object().is_some_and(|fields| fields.len() == 2),
        }
    }

    pub(super) fn changes_structure(&self) -> bool {
        self.kind.is_some() || self.children.is_some()
    }

    pub(super) fn attribute_keys(&self) -> Result<impl Iterator<Item = &String>> {
        Ok(self
            .attrs
            .as_ref()
            .map(|attrs| attrs.as_ref().map_err(String::clone))
            .transpose()?
            .into_iter()
            .flatten()
            .map(|(key, _)| key))
    }

    pub(super) fn paint_metadata(&self, text_safe: bool) -> Result<bool> {
        let meta = self
            .meta
            .as_ref()
            .map(|meta| meta.as_ref().map_err(String::clone))
            .transpose()?;
        Ok(meta.is_none_or(|meta| meta.motion.is_none() && meta.fields.paint_only(text_safe)))
    }

    pub(super) fn translation_sample(&self) -> Option<NodeMotion> {
        if !self.motion_row {
            return None;
        }
        let meta = self.meta.as_ref()?.as_ref().ok()?;
        if !meta.fields.is_empty {
            return None;
        }
        meta.motion.as_ref()?.clone()
    }

    pub(super) fn apply(&self, node: &Node) -> Result<Node> {
        let mut next = node.clone();
        if let Some(kind) = &self.kind {
            next.kind = kind.clone()?;
        }
        if let Some(children) = &self.children {
            next.children = children.clone()?;
        }
        if let Some(attrs) = &self.attrs {
            for (key, value) in attrs.as_ref().map_err(String::clone)? {
                next.apply_attribute(key.clone(), value.clone()?)?;
            }
        }
        let meta = if let Some(meta) = &self.meta {
            if next.metadata.is_none() {
                return Err("Invalid UI metadata target".into());
            }
            let meta = meta.as_ref().map_err(String::clone)?;
            if let Some(motion) = &meta.motion {
                next.motion = motion.clone();
            }
            Some(meta.fields.clone())
        } else {
            None
        };
        next.apply_metadata_patch(meta)?;
        Ok(next)
    }
}

#[derive(Clone, Default)]
pub(super) struct NodeDelta {
    pub kind: Option<String>,
    pub children: Option<Vec<u32>>,
    pub attrs: BTreeMap<String, Option<String>>,
    // An authored null clears the current sample. An omitted field leaves it alone.
    pub motion: Option<Option<NodeMotion>>,
    pub panel: Option<Arc<PanelScale>>,
    pub fonts: Option<CompiledFonts>,
    pub(super) text: BTreeMap<TextField, String>,
    pub widgets: Option<CompiledWidgets>,
    pub presentation: Option<PresentationUpdates>,
    pub meta: Option<MetadataPatch>,
}

impl NodeDelta {
    pub(super) fn is_empty(&self) -> bool {
        self.kind.is_none()
            && self.children.is_none()
            && self.attrs.is_empty()
            && self.motion.is_none()
            && self.panel.is_none()
            && self.fonts.is_none()
            && self.text.is_empty()
            && self.widgets.is_none()
            && self.presentation.is_none()
            && self.meta.is_none()
    }
}

#[derive(Clone)]
pub(super) struct PresentationUpdates {
    pub fields: Vec<PresentationField>,
    pub bindings: Arc<PresentationBindings>,
}

impl NodeEdit {
    pub(super) fn from_wire(row: Value) -> Self {
        let node_id = id(&row["id"]);
        let operation = if row.get("attrs").is_some() {
            RawOperation::Replace(Node::parse(&row).map(Box::new))
        } else {
            RawOperation::Patch {
                patch: RawNodePatch::from_wire(&row),
                missing_node_error: authored_kind(&row).err().unwrap_or("Missing UI attributes"),
            }
        };
        Self::Raw(Box::new(RawNodeEdit { node_id, operation }))
    }

    pub(super) fn node_id(&self) -> Result<u32> {
        match self {
            Self::Raw(row) => row.node_id.clone(),
            Self::Compiled(source) => Ok(source.node.id),
            Self::Replace(node) => Ok(node.id),
            Self::Change { id, .. } => Ok(*id),
        }
    }

    pub(super) fn apply(self, old: Option<&Node>) -> Result<Node> {
        match self {
            Self::Raw(row) => match row.operation {
                RawOperation::Replace(replacement) => replacement.map(|node| *node),
                RawOperation::Patch {
                    patch,
                    missing_node_error,
                } => patch.apply(old.ok_or(missing_node_error)?),
            },
            Self::Compiled(source) => source
                .node
                .with_metadata(
                    &source.metadata,
                    Some(&source.presentation),
                    source.panel,
                    Some(&source.fonts),
                )
                .map(|node| node.with_widgets(&source.widgets)),
            Self::Replace(node) => Ok(*node),
            Self::Change { delta, .. } => {
                old.ok_or("Invalid UI metadata object")?.apply_delta(delta)
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Node {
    pub id: u32,
    pub kind: String,
    pub attrs: BTreeMap<String, String>,
    pub dialect: crate::dialect::DialectSemantics,
    pub children: Vec<u32>,
    pub(crate) metadata: Option<BTreeMap<String, Box<RawValue>>>,
    pub(crate) presentation: NodePresentation,
    pub(crate) motion: Option<NodeMotion>,
    pub(crate) animation: AnimationSamples,
    pub(crate) animation_inputs: AnimationInputs,
    pub(crate) choice_binding: Option<Result<Arc<ChoiceBinding>>>,
    pub slot_binding: Option<SlotBinding>,
    pub hud_binding: Option<HudBinding>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct AnimationSamples {
    pub(crate) icon_motion: Option<[f64; 4]>,
    pub(crate) icon_state: u32,
    pub(crate) icon_state_word: Option<u64>,
    pub(crate) tab: Option<[f64; 3]>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct NodePresentation {
    images: BTreeMap<String, String>,
    image_sizes: BTreeMap<String, [f64; 2]>,
    frame: Option<FrameSource>,
    pub(crate) frames: Vec<Option<FrameSource>>,
    pub(crate) backing: Option<FrameSource>,
    pub(crate) leg: Option<FrameSource>,
    pub(crate) caption_bg: Option<FrameSource>,
    pub(crate) combo_frames: Vec<Option<FrameSource>>,
    pub(crate) icon_size: Option<[f64; 2]>,
    pub(crate) character: CharacterLayout,
    pub(crate) graduation: GraduationLayout,
    pub(crate) digit_roll: Option<std::result::Result<Vec<DigitRollRow>, &'static str>>,
    pub(super) layout: NodeLayout,
    pub(crate) adapt_board: bool,
    pub(crate) viewport_backdrop: bool,
    pub(crate) paint_node: bool,
    pub(crate) button: bool,
    pub(crate) choice: bool,
    pub(crate) action: bool,
    pub(crate) owner: bool,
    pub(crate) skip_paint: bool,
    pub(crate) scroll_owner: u32,
    pub(crate) hover_state_source: u32,
    pub(crate) text: NodeText,
    pub(crate) constraints: LayoutConstraint,
    pub(crate) intrinsic_children: Option<Vec<u32>>,
    pub(crate) hit_mask: u32,
    pub(super) measured_size: Option<[Option<f64>; 2]>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CharacterLayout {
    pub(crate) left: f64,
    pub(crate) top: f64,
    pub(crate) right: f64,
    pub(crate) glyph_width: f64,
    pub(crate) glyph_height: f64,
    pub(crate) glyph_x: f64,
    pub(crate) glyph_y: f64,
    pub(crate) space_offset: f64,
    pub(crate) center_align: bool,
    pub(crate) right_align: bool,
    pub(crate) row_width: f64,
    pub(crate) glyphs: Vec<u32>,
}

impl CharacterLayout {
    fn read(value: &Value) -> Self {
        Self {
            left: at(value, "left"),
            top: at(value, "top"),
            right: at(value, "right"),
            glyph_width: at(value, "fontWidth"),
            glyph_height: at(value, "fontHeight"),
            glyph_x: at(value, "fontX"),
            glyph_y: at(value, "fontY"),
            space_offset: at(value, "spaceOffset"),
            center_align: yes(&value["centerAlign"]),
            right_align: yes(&value["rightAlign"]),
            row_width: at(value, "rowWidth"),
            glyphs: text(&value["fontCharacters"])
                .chars()
                .map(u32::from)
                .collect(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct GraduationLayout {
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) min_degree: f64,
    pub(crate) max_degree: f64,
    pub(crate) min_value: f64,
    pub(crate) max_value: f64,
    pub(crate) axis_x: f64,
    pub(crate) axis_y: f64,
    pub(crate) uv: [f64; 4],
}

impl GraduationLayout {
    fn read(value: &Value) -> Self {
        let uv = &value["uv"];
        Self {
            width: at(value, "width"),
            height: at(value, "height"),
            min_degree: at(value, "minDegree"),
            max_degree: at(value, "maxDegree"),
            min_value: at(value, "minValue"),
            max_value: at(value, "maxValue"),
            axis_x: at(value, "axisX"),
            axis_y: at(value, "axisY"),
            uv: [
                at(uv, "left"),
                at(uv, "top"),
                at(uv, "right"),
                at(uv, "bottom"),
            ],
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DigitRollRow {
    pub(crate) previous: f64,
    pub(crate) current: f64,
    pub(crate) offset: f64,
}

fn digit_roll(value: &Value) -> std::result::Result<Vec<DigitRollRow>, &'static str> {
    let values = value.as_array().ok_or("Invalid digit roll")?;
    if values.len() > 256 {
        return Err("Invalid digit roll values");
    }
    values
        .iter()
        .map(|value| {
            let [previous, current, offset] =
                ["previous", "current", "offset"].map(|key| at(value, key));
            if [previous, current, offset]
                .iter()
                .any(|word| !word.is_finite())
            {
                return Err("Invalid digit roll values");
            }
            Ok(DigitRollRow {
                previous,
                current,
                offset,
            })
        })
        .collect()
}

#[derive(Clone, Debug, Default)]
pub(super) struct NodeLayout {
    pub(super) image: Option<[f64; 2]>,
    pub(super) button_image: Option<[f64; 2]>,
    pub(super) positioned_bitmap: Option<PositionedBitmap>,
    pub(super) flow: FlowLayout,
    pub(super) coordinate: Option<CoordinateReference>,
    pub(super) horizontal: f64,
    pub(super) scroll: f64,
    pub(super) scroll_frames: ScrollFrames,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct PositionedBitmap {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) unit: f64,
    pub(super) baseline: f64,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct CoordinateReference {
    pub(super) vertical: bool,
    pub(super) dimension: f64,
    pub(super) anchor_at_bottom_right: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FlowPacking {
    #[default]
    Start,
    Center,
    Spread,
}

#[derive(Clone, Debug, Default)]
pub(super) struct FlowLayout {
    pub(super) configured: bool,
    pub(super) vertical: bool,
    pub(super) first_child_origin: bool,
    pub(super) packing: FlowPacking,
    pub(super) gap: Option<f64>,
    pub(super) first_gap: Option<f64>,
    pub(super) children: Option<Vec<u32>>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ScrollFrames {
    pub(super) previous: [f64; 2],
    pub(super) next: [f64; 2],
    pub(super) thumb: [f64; 2],
}

#[derive(Clone, Debug, Default)]
struct FontMetrics {
    height: f64,
    advances: BTreeMap<char, f64>,
}

impl FontMetrics {
    fn from_wire(value: &Value) -> Self {
        let advances = value["advances"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| {
                let mut chars = key.chars();
                let glyph = chars.next()?;
                chars.next().is_none().then(|| (glyph, number(value)))
            })
            .collect();
        Self {
            height: at(value, "height"),
            advances,
        }
    }

    fn measure(&self, content: &str) -> f64 {
        content.chars().fold(0., |sum, glyph| {
            sum + self.advances.get(&glyph).copied().unwrap_or(0.)
        })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct FontBinding {
    metrics: FontMetrics,
    pub(crate) source: SourceField,
}

impl FontBinding {
    fn from_wire(wire: &Value) -> Arc<Self> {
        Arc::new(Self {
            metrics: FontMetrics::from_wire(wire),
            source: SourceField::read(wire),
        })
    }

    pub(crate) fn cleared() -> Arc<Self> {
        Self::from_wire(&Value::Null)
    }

    pub(crate) fn measured(font: crate::compute::MeasuredFont) -> Arc<Self> {
        let source = SourceField::read(&font);
        let metrics = FontMetrics {
            height: font.height as f64,
            advances: font
                .advances
                .into_iter()
                .map(|(glyph, width)| (glyph, width as f64))
                .collect(),
        };
        Arc::new(Self { metrics, source })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct StagedFont {
    pub(crate) name: String,
    pub(crate) binding: Arc<FontBinding>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct NodeText {
    pub(crate) display: String,
    pub(crate) layout: String,
    pub(crate) translated: String,
    pub(crate) font_name: Option<String>,
    font: Option<Arc<FontBinding>>,
    width_font: Option<Arc<FontBinding>>,
    states: Vec<Option<StagedFont>>,
}

impl NodeText {
    fn font_sources(&self) -> [Option<Arc<FontBinding>>; 2] {
        [self.font.clone(), self.width_font.clone()]
    }

    fn apply_fonts(&mut self, fonts: &CompiledFonts) {
        if let Some(name) = &fonts.name {
            self.font_name = Some(name.clone());
        }
        if let Some(font) = &fonts.font {
            self.font = Some(Arc::clone(font));
        }
        if let Some(font) = &fonts.width_font {
            self.width_font = Some(Arc::clone(font));
        }
        if let Some(states) = &fonts.states {
            self.states = states.clone();
        }
    }

    pub(crate) fn auto_width(&self) -> f64 {
        self.width_font
            .as_ref()
            .map_or(0., |font| font.metrics.measure(&self.translated))
    }
}

impl NodePresentation {
    fn apply_bindings(&mut self, bindings: &PresentationBindings, fields: &[PresentationField]) {
        let frames = &bindings.frames;
        let images = &bindings.images;
        let single = |frame: &Option<FrameSource>| frame.clone().map(FrameSource::for_layout);
        let states = |frames: &[Option<FrameSource>]| frames.iter().map(single).collect();
        for field in fields {
            match field {
                PresentationField::Normal => self.frame = single(&frames.frame),
                PresentationField::States => self.frames = states(&frames.frames),
                PresentationField::Backing => self.backing = single(&frames.backing),
                PresentationField::Caption => self.caption_bg = single(&frames.caption_bg),
                PresentationField::Leg => self.leg = single(&frames.leg),
                PresentationField::Combo => self.combo_frames = states(&frames.combo_frames),
                PresentationField::Scroll => {
                    self.layout.scroll_frames = frames.scroll_frames.as_ref().map_or_else(
                        ScrollFrames::default,
                        |frames| {
                            let size = |frame: &Option<FrameSource>| {
                                frame.as_ref().map_or([0.; 2], FrameSource::scroll_extent)
                            };
                            ScrollFrames {
                                previous: size(&frames.previous),
                                next: size(&frames.next),
                                thumb: size(&frames.thumb),
                            }
                        },
                    );
                }
                PresentationField::Images => self.images = images.layout_images(),
                PresentationField::ImageSizes => {
                    self.image_sizes = images
                        .image_sizes
                        .iter()
                        .map(|(token, size)| (token.clone(), size.layout()))
                        .collect();
                }
                PresentationField::Image => {
                    if let Some(image) = &images.image {
                        self.layout.image = image.as_ref().map(ImageSize::layout);
                    }
                }
                PresentationField::ButtonImage => {
                    if let Some(size) = &images.button_image_size {
                        self.layout.button_image = Some(size.layout());
                    }
                }
            }
        }
    }

    pub(crate) fn image(&self, token: &str) -> Option<&str> {
        self.images.get(token).map(String::as_str)
    }

    pub(crate) fn image_size(&self, token: &str) -> [f64; 2] {
        self.image_sizes.get(token).copied().unwrap_or([0.; 2])
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MotionField<T> {
    Absent,
    Null,
    Present(T),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MotionShape {
    clip: MotionField<bool>,
    scale: MotionField<[(u64, bool); 2]>,
}

#[derive(Clone, Debug)]
pub(crate) struct NodeMotion {
    pub(crate) offset: [f64; 2],
    pub(crate) clip: bool,
    pub(crate) scale: Option<[f64; 2]>,
    shape: Option<MotionShape>,
}

impl NodeMotion {
    pub(super) fn from_wire(value: &Value) -> Option<Self> {
        if value.is_null() {
            return None;
        }
        Some(Self {
            offset: [number(&value["offset"][0]), number(&value["offset"][1])],
            clip: yes(&value["clip"]),
            scale: (!value["scale"].is_null())
                .then(|| [at(&value["scale"], "x"), at(&value["scale"], "y")]),
            shape: Self::translation_shape(value),
        })
    }

    fn translation_shape(value: &Value) -> Option<MotionShape> {
        let fields = value.as_object()?;
        if fields
            .keys()
            .any(|key| !matches!(key.as_str(), "offset" | "clip" | "scale"))
        {
            return None;
        }
        let word = |value: &Value| {
            if value.as_str() == Some("-0") {
                Some(((-0.0_f64).to_bits(), true))
            } else {
                value
                    .as_f64()
                    .filter(|value| value.is_finite())
                    .map(|value| (value.to_bits(), false))
            }
        };
        let offset = value["offset"].as_array()?;
        if offset.len() != 2 || offset.iter().any(|value| word(value).is_none()) {
            return None;
        }
        let clip = match fields.get("clip") {
            None => MotionField::Absent,
            Some(Value::Null) => MotionField::Null,
            Some(value) => MotionField::Present(value.as_bool()?),
        };
        let scale = match fields.get("scale") {
            None => MotionField::Absent,
            Some(Value::Null) => MotionField::Null,
            Some(value) => {
                if value.as_object()?.len() != 2 {
                    return None;
                }
                MotionField::Present([word(&value["x"])?, word(&value["y"])?])
            }
        };
        Some(MotionShape { clip, scale })
    }

    pub(super) fn translation(&self, next: Self) -> Option<Self> {
        (self.shape.is_some() && self.shape == next.shape).then_some(next)
    }

    pub(crate) fn scaled(scale: [f64; 2]) -> Self {
        Self {
            offset: [0., 0.],
            clip: false,
            scale: Some(scale),
            shape: None,
        }
    }
}

type MeasuredSize = [Option<f64>; 2];

#[derive(Clone)]
struct DeferredMetadata {
    size: Option<Result<Option<MeasuredSize>>>,
    animation: Result<AnimationEdits>,
    choice: Option<Option<Result<Arc<ChoiceBinding>>>>,
    slot: Option<Option<SlotBinding>>,
    hud: Option<Option<HudBinding>>,
    extensions: BTreeMap<String, Box<RawValue>>,
}

impl DeferredMetadata {
    fn from_wire(mut wire: Map<String, Value>) -> Self {
        let size = wire
            .remove("measuredSize")
            .map(|value| Self::measured_size(&value));
        let animation = AnimationEdits::take(&mut wire);
        let choice = wire
            .remove("choiceBinding")
            .map(|value| (!value.is_null()).then(|| ChoiceBinding::read(&value)));
        let slot = wire
            .remove("slotBinding")
            .map(|value| (!value.is_null()).then(|| SlotBinding::read(&value)));
        let hud = wire
            .remove("hudBinding")
            .map(|value| (!value.is_null()).then(|| HudBinding::read(&value)));
        let extensions = wire
            .into_iter()
            .map(|(key, value)| {
                (
                    key,
                    serde_json::value::to_raw_value(&value).expect("serializable UI metadata"),
                )
            })
            .collect();
        Self {
            size,
            animation,
            choice,
            slot,
            hud,
            extensions,
        }
    }

    // An omitted dimension keeps automatic sizing for that axis.
    fn measured_size(value: &Value) -> Result<Option<MeasuredSize>> {
        if value.is_null() {
            return Ok(None);
        }
        let values = value.as_array().ok_or("Invalid UI measured size")?;
        if values.len() != 2 {
            return Err("Invalid UI measured size".into());
        }
        let mut size = [None, None];
        for (index, value) in values.iter().enumerate() {
            if value.is_null() {
                continue;
            }
            let length = value.as_f64().ok_or("Invalid UI measured size")?;
            if !length.is_finite() || length < 0. {
                return Err("Invalid UI measured size".into());
            }
            size[index] = Some(length);
        }
        Ok(Some(size))
    }
}

#[derive(Clone)]
pub(super) struct MetadataPatch {
    is_empty: bool,
    paint_fields_only: bool,
    edits: Vec<RetainedEdit>,
    deferred: DeferredMetadata,
}

impl MetadataPatch {
    pub(super) fn from_wire<'a>(wire: impl IntoIterator<Item = (&'a String, &'a Value)>) -> Self {
        let mut is_empty = true;
        let mut paint_fields_only = true;
        let mut edits = Vec::new();
        let mut deferred = Map::new();
        for (key, value) in wire {
            is_empty = false;
            paint_fields_only &= matches!(
                key.as_str(),
                "font"
                    | "widthFont"
                    | "layoutText"
                    | "translatedText"
                    | "displayText"
                    | "digitRoll"
            );
            if let Some(edit) = RetainedEdit::from_wire(key, value) {
                edits.push(edit);
            } else {
                deferred.insert(key.clone(), value.clone());
            }
        }
        Self {
            is_empty,
            paint_fields_only,
            edits,
            deferred: DeferredMetadata::from_wire(deferred),
        }
    }

    pub(super) fn paint_only(&self, text_safe: bool) -> bool {
        self.is_empty || text_safe && self.paint_fields_only
    }
}

#[derive(Clone)]
enum RetainedEdit {
    Frame(Option<Box<FrameSource>>),
    Frames(Vec<Option<FrameSource>>),
    Backing(Option<Box<FrameSource>>),
    Leg(Option<Box<FrameSource>>),
    Caption(Option<Box<FrameSource>>),
    ComboFrames(Vec<Option<FrameSource>>),
    Images(BTreeMap<String, String>),
    ImageSizes(BTreeMap<String, [f64; 2]>),
    Character(CharacterLayout),
    Graduation(GraduationLayout),
    DigitRoll(Option<std::result::Result<Vec<DigitRollRow>, &'static str>>),
    IconSize(Option<[f64; 2]>),
    AdaptBoard(bool),
    ViewportBackdrop(bool),
    PaintNode(bool),
    Button(bool),
    Choice(bool),
    Action(bool),
    Owner(bool),
    SkipPaint(bool),
    ScrollOwner(u32),
    HoverStateSource(u32),
    Constraint(Box<LayoutConstraint>),
    IntrinsicChildren(Option<Vec<u32>>),
    Hit(u32),
    Image(Option<[f64; 2]>),
    ButtonImage(Option<[f64; 2]>),
    PositionedBitmap(Option<PositionedBitmap>),
    Flow(FlowLayout),
    Coordinate(Option<CoordinateReference>),
    Horizontal(f64),
    Scroll(f64),
    ScrollFrames(ScrollFrames),
    Text(TextField, String),
    FontName(Option<String>),
    Font(Arc<FontBinding>),
    WidthFont(Arc<FontBinding>),
    StateFonts(Vec<Option<StagedFont>>),
    IconMotion(Option<[f64; 4]>),
    IconState(u32, Option<u64>),
    Tab(Option<[f64; 3]>),
}

impl RetainedEdit {
    fn from_wire(key: &str, value: &Value) -> Option<Self> {
        let dimensions = |value: &Value| [number(&value[0]), number(&value[1])];
        let frames = |value: &Value| {
            value
                .as_array()
                .into_iter()
                .flatten()
                .map(FrameSource::from_wire)
                .collect()
        };
        let frame = |value: &Value| FrameSource::from_wire(value).map(Box::new);
        Some(match key {
            "frame" => Self::Frame(frame(value)),
            "frames" => Self::Frames(frames(value)),
            "backing" => Self::Backing(frame(value)),
            "leg" => Self::Leg(frame(value)),
            "captionBg" => Self::Caption(frame(value)),
            "comboFrames" => Self::ComboFrames(frames(value)),
            "images" => Self::Images(
                value
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(key, value)| {
                        value.as_str().map(|name| (key.clone(), name.to_owned()))
                    })
                    .collect(),
            ),
            "imageSizes" => Self::ImageSizes(
                value
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(key, value)| (key.clone(), dimensions(value)))
                    .collect(),
            ),
            "character" => Self::Character(CharacterLayout::read(value)),
            "graduation" => Self::Graduation(GraduationLayout::read(value)),
            "digitRoll" => Self::DigitRoll((!value.is_null()).then(|| digit_roll(value))),
            "iconSize" => Self::IconSize((!value.is_null()).then(|| dimensions(value))),
            "adaptBoard" => Self::AdaptBoard(yes(value)),
            "viewportBackdrop" => Self::ViewportBackdrop(yes(value)),
            "paintNode" => Self::PaintNode(yes(value)),
            "button" => Self::Button(yes(value)),
            "choice" => Self::Choice(yes(value)),
            "action" => Self::Action(yes(value)),
            "owner" => Self::Owner(yes(value)),
            "skipPaint" => Self::SkipPaint(yes(value)),
            "scrollOwner" => Self::ScrollOwner(number(value) as u32),
            "hoverStateSource" => Self::HoverStateSource(number(value) as u32),
            "constraint" => Self::Constraint(Box::new(LayoutConstraint::from_wire(value))),
            "intrinsicChildren" => Self::IntrinsicChildren(
                value
                    .as_array()
                    .map(|rows| rows.iter().map(|row| number(row) as u32).collect()),
            ),
            "hit" => Self::Hit(number(value) as u32),
            "image" => Self::Image((!value.is_null()).then(|| dimensions(value))),
            "buttonImageSize" => Self::ButtonImage(value.is_array().then(|| dimensions(value))),
            "positionedBitmap" => {
                Self::PositionedBitmap((!value.is_null()).then(|| PositionedBitmap {
                    x: at(value, "x"),
                    y: at(value, "y"),
                    unit: at(value, "unit"),
                    baseline: at(value, "baseline"),
                }))
            }
            "flow" => Self::Flow(FlowLayout {
                configured: !value.is_null(),
                vertical: text(&value["axis"]) == "vertical",
                first_child_origin: text(&value["origin"]) == "firstChild",
                packing: match text(&value["packing"]) {
                    "center" => FlowPacking::Center,
                    "spread" => FlowPacking::Spread,
                    _ => FlowPacking::Start,
                },
                gap: value["gap"].as_f64(),
                first_gap: value["firstGap"].as_f64(),
                children: value["children"]
                    .as_array()
                    .map(|rows| rows.iter().map(|row| number(row) as u32).collect()),
            }),
            "coordinate" => Self::Coordinate((!value.is_null()).then(|| {
                let vertical = !value["height"].is_null();
                CoordinateReference {
                    vertical,
                    dimension: at(value, if vertical { "height" } else { "width" }),
                    anchor_at_bottom_right: text(&value["anchor"]) == "right-bottom",
                }
            })),
            "horizontal" => Self::Horizontal(number(value)),
            "scroll" => Self::Scroll(number(value)),
            "scrollFrames" => {
                let size = |frame: &Value| {
                    [
                        at(&frame["left"], "width")
                            + at(&frame["right"], "width")
                            + at(&frame["client"], "width"),
                        at(&frame["caption"], "height")
                            + at(&frame["bottom"], "height")
                            + at(&frame["client"], "height"),
                    ]
                };
                Self::ScrollFrames(ScrollFrames {
                    previous: size(&value["previous"]),
                    next: size(&value["next"]),
                    thumb: size(&value["thumb"]),
                })
            }
            "fontName" => Self::FontName(value.as_str().map(str::to_owned)),
            "font" => Self::Font(FontBinding::from_wire(value)),
            "widthFont" => Self::WidthFont(FontBinding::from_wire(value)),
            "stateFonts" => Self::StateFonts(
                value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|row| {
                        Some(StagedFont {
                            name: row["name"].as_str()?.to_owned(),
                            binding: FontBinding::from_wire(&row["metrics"]),
                        })
                    })
                    .collect(),
            ),
            "iconMotion" => Self::IconMotion(
                (!value.is_null())
                    .then(|| ["x", "y", "scaleX", "scaleY"].map(|axis| at(value, axis))),
            ),
            "iconState" => Self::IconState(number(value) as u32, value.as_u64()),
            "tab" => Self::Tab(
                (!value.is_null()).then(|| ["x", "y", "scale"].map(|axis| at(value, axis))),
            ),
            _ => Self::Text(TextField::from_key(key)?, text(value).to_owned()),
        })
    }

    fn apply(self, node: &mut Node) {
        let presentation = &mut node.presentation;
        let animation = &mut node.animation;
        match self {
            Self::Frame(value) => presentation.frame = value.map(|frame| *frame),
            Self::Frames(value) => presentation.frames = value,
            Self::Backing(value) => presentation.backing = value.map(|frame| *frame),
            Self::Leg(value) => presentation.leg = value.map(|frame| *frame),
            Self::Caption(value) => presentation.caption_bg = value.map(|frame| *frame),
            Self::ComboFrames(value) => presentation.combo_frames = value,
            Self::Images(value) => presentation.images = value,
            Self::ImageSizes(value) => presentation.image_sizes = value,
            Self::Character(value) => presentation.character = value,
            Self::Graduation(value) => presentation.graduation = value,
            Self::DigitRoll(value) => presentation.digit_roll = value,
            Self::IconSize(value) => presentation.icon_size = value,
            Self::AdaptBoard(value) => presentation.adapt_board = value,
            Self::ViewportBackdrop(value) => presentation.viewport_backdrop = value,
            Self::PaintNode(value) => presentation.paint_node = value,
            Self::Button(value) => presentation.button = value,
            Self::Choice(value) => presentation.choice = value,
            Self::Action(value) => presentation.action = value,
            Self::Owner(value) => presentation.owner = value,
            Self::SkipPaint(value) => presentation.skip_paint = value,
            Self::ScrollOwner(value) => presentation.scroll_owner = value,
            Self::HoverStateSource(value) => presentation.hover_state_source = value,
            Self::Constraint(value) => presentation.constraints = *value,
            Self::IntrinsicChildren(value) => presentation.intrinsic_children = value,
            Self::Hit(value) => presentation.hit_mask = value,
            Self::Image(value) => presentation.layout.image = value,
            Self::ButtonImage(value) => presentation.layout.button_image = value,
            Self::PositionedBitmap(value) => presentation.layout.positioned_bitmap = value,
            Self::Flow(value) => presentation.layout.flow = value,
            Self::Coordinate(value) => presentation.layout.coordinate = value,
            Self::Horizontal(value) => presentation.layout.horizontal = value,
            Self::Scroll(value) => presentation.layout.scroll = value,
            Self::ScrollFrames(value) => presentation.layout.scroll_frames = value,
            Self::Text(field, value) => field.apply(&mut presentation.text, value),
            Self::FontName(value) => presentation.text.font_name = value,
            Self::Font(value) => presentation.text.font = Some(value),
            Self::WidthFont(value) => presentation.text.width_font = Some(value),
            Self::StateFonts(value) => presentation.text.states = value,
            Self::IconMotion(value) => animation.icon_motion = value,
            Self::IconState(value, word) => {
                animation.icon_state = value;
                animation.icon_state_word = word;
            }
            Self::Tab(value) => animation.tab = value,
        }
    }
}

fn authored_kind(v: &Value) -> std::result::Result<&str, &'static str> {
    if !v["meta"].is_object() {
        return Err("Invalid UI metadata object");
    }
    let kind = text(&v["kind"]);
    if kind.is_empty() {
        return Err("Missing UI node type");
    }
    Ok(kind)
}

impl Node {
    pub(crate) fn uses_tooltip_text(&self) -> bool {
        self.kind == "ToolTipWindow" || (self.kind == "Label" && self.is("vertAutoSizing"))
    }

    pub fn parse(v: &Value) -> Result<Self> {
        let node_id = id(&v["id"])?;
        let kind = authored_kind(v)?.to_owned();
        let mut attrs = BTreeMap::new();
        for a in v["attrs"].as_array().ok_or("Missing UI attributes")? {
            if !a.is_array()
                || a.as_array().unwrap().len() != 2
                || !a[0].is_string()
                || !a[1].is_string()
            {
                return Err("Invalid UI attribute tuple".into());
            }
            let key = text(&a[0]);
            let value = text(&a[1]);
            if key.len() > 256 || value.len() > 32768 {
                return Err("UI attribute budget".into());
            }
            attrs
                .entry(key.to_owned())
                .or_insert_with(|| value.to_owned());
        }
        let children = v["children"]
            .as_array()
            .ok_or("Missing UI children")?
            .iter()
            .map(id)
            .collect::<Result<Vec<_>>>()?;
        let node = Self {
            id: node_id,
            kind,
            attrs,
            dialect: crate::dialect::DialectSemantics::read(&v["dialect"])?,
            children,
            metadata: None,
            presentation: NodePresentation::default(),
            motion: None,
            animation: AnimationSamples::default(),
            animation_inputs: AnimationInputs::default(),
            choice_binding: None,
            slot_binding: None,
            hud_binding: None,
        };
        node.with_metadata(v["meta"].as_object().unwrap(), None, None, None)
    }

    pub(crate) fn with_metadata(
        mut self,
        metadata: &Map<String, Value>,
        bindings: Option<&PresentationBindings>,
        panel: Option<Arc<PanelScale>>,
        fonts: Option<&CompiledFonts>,
    ) -> Result<Self> {
        let MetadataPatch {
            edits, deferred, ..
        } = MetadataPatch::from_wire(metadata.iter().filter(|(key, _)| *key != "motion"));
        self.presentation = NodePresentation::default();
        self.animation = AnimationSamples::default();
        for edit in edits {
            edit.apply(&mut self);
        }
        if let Some(bindings) = bindings {
            self.presentation
                .apply_bindings(bindings, &PresentationField::ALL);
        }
        self.motion = metadata.get("motion").and_then(NodeMotion::from_wire);
        self.metadata = Some(BTreeMap::new());
        self.animation_inputs = AnimationInputs::default();
        self.choice_binding = None;
        self.slot_binding = None;
        self.hud_binding = None;
        self.apply_metadata(deferred)?;
        if let Some(panel) = panel {
            self.animation_inputs.panel = Some(panel);
        }
        if let Some(fonts) = fonts {
            self.presentation.text.apply_fonts(fonts);
        }
        Ok(self)
    }

    pub(super) fn with_widgets(mut self, widgets: &CompiledWidgets) -> Self {
        if let Some(character) = &widgets.character {
            self.presentation.character = character.layout.clone();
        }
        if let Some(graduation) = &widgets.graduation {
            self.presentation.graduation = graduation.layout.clone();
        }
        if let Some(adapt_board) = widgets.adapt_board {
            self.presentation.adapt_board = adapt_board;
        }
        if let Some(button) = widgets.button {
            self.presentation.button = button;
        }
        if let Some(hit) = widgets.hit {
            self.presentation.hit_mask = hit;
        }
        self
    }

    /// The raw attributes have already been validated by `parse`. Keep all
    /// tuples in order for compact field edits, including duplicate keys.
    pub(crate) fn authored_attrs(row: &Value) -> Vec<[String; 2]> {
        row["attrs"]
            .as_array()
            .expect("validated UI attributes")
            .iter()
            .map(|attr| {
                [
                    attr[0].as_str().unwrap().to_owned(),
                    attr[1].as_str().unwrap().to_owned(),
                ]
            })
            .collect()
    }

    pub fn patch(&self, v: &Value) -> Result<Self> {
        if v.get("attrs").is_some() {
            Self::parse(v)
        } else {
            RawNodePatch::from_wire(v).apply(self)
        }
    }

    pub(super) fn apply_delta(&self, delta: NodeDelta) -> Result<Self> {
        let mut next = self.clone();
        if let Some(kind) = delta.kind {
            next.kind = kind;
        }
        if let Some(children) = delta.children {
            next.children = children;
        }
        for (key, value) in delta.attrs {
            next.apply_attribute(key, value)?;
        }
        if (delta.motion.is_some()
            || delta.presentation.is_some()
            || delta.panel.is_some()
            || delta.fonts.is_some()
            || !delta.text.is_empty()
            || delta.widgets.is_some())
            && next.metadata.is_none()
        {
            return Err("Invalid UI metadata target".into());
        }
        if let Some(motion) = delta.motion {
            next.motion = motion;
        }
        if let Some(update) = delta.presentation {
            next.presentation
                .apply_bindings(&update.bindings, &update.fields);
        }
        for (field, value) in delta.text {
            field.apply(&mut next.presentation.text, value);
        }
        next.apply_metadata_patch(delta.meta)?;
        if let Some(panel) = delta.panel {
            next.animation_inputs.panel = Some(panel);
        }
        if let Some(fonts) = delta.fonts {
            next.presentation.text.apply_fonts(&fonts);
        }
        if let Some(widgets) = delta.widgets {
            next = next.with_widgets(&widgets);
        }
        Ok(next)
    }

    fn apply_attribute(&mut self, key: String, value: Option<String>) -> Result<()> {
        if let Some(value) = value {
            if key.len() > 256 || value.len() > 32768 {
                return Err("UI attribute patch budget".into());
            }
            self.attrs.insert(key, value);
        } else {
            self.attrs.remove(&key);
        }
        Ok(())
    }

    fn apply_metadata_patch(&mut self, meta: Option<MetadataPatch>) -> Result<()> {
        let Some(meta) = meta else {
            self.text_tab_edges()?;
            return Ok(());
        };
        if self.metadata.is_none() {
            return Err("Invalid UI metadata target".into());
        }
        for edit in meta.edits {
            edit.apply(self);
        }
        self.apply_metadata(meta.deferred)
    }

    fn apply_metadata(&mut self, fields: DeferredMetadata) -> Result<()> {
        if let Some(size) = fields.size {
            self.presentation.measured_size = size?;
        }
        self.text_tab_edges()?;
        fields.animation?.apply(&mut self.animation_inputs);
        if let Some(choice) = fields.choice {
            self.choice_binding = choice;
        }
        if let Some(slot) = fields.slot {
            self.slot_binding = slot;
        }
        if let Some(hud) = fields.hud {
            self.hud_binding = hud;
        }
        if let Some(metadata) = &mut self.metadata {
            metadata.extend(fields.extensions);
        }
        Ok(())
    }

    pub fn a(&self, k: &str) -> Option<&str> {
        self.attrs.get(k).map(String::as_str)
    }

    pub(super) fn text_tab_edges(&self) -> Result<Option<[f64; 4]>> {
        let Some(value) = self.a("nativeTextTabEdges") else {
            return Ok(None);
        };
        let values = parse_numbers(value)?;
        require(&values, 4)?;
        if self.kind != "TextButton" {
            return Err("Text tab edges require a TextButton".into());
        }
        Ok(Some(values.try_into().unwrap()))
    }

    pub fn s<'a>(&'a self, k: &str, default: &'a str) -> &'a str {
        self.a(k).unwrap_or(default)
    }

    pub fn n(&self, k: &str, default: f64) -> f64 {
        self.a(k)
            .map_or(default, |s| s.parse::<f64>().unwrap_or(f64::NAN))
    }

    pub fn is(&self, k: &str) -> bool {
        self.a(k) == Some("true")
    }

    pub fn nums(&self, k: &str, default: &str) -> Result<Vec<f64>> {
        parse_numbers(self.s(k, default))
    }

    pub fn hidden(&self) -> bool {
        self.a("visible") == Some("false") || self.kind == "Skip"
    }

    pub(crate) fn frame(&self) -> Option<&FrameSource> {
        self.presentation.frame.as_ref()
    }

    /// Client rectangle used for child layout, reported surfaces and text hits.
    ///
    /// A `List` scrolls its authored outer rectangle: its frame is painted
    /// behind those rows, not used as an extra client inset. A fixed-size
    /// `Label` likewise exposes its authored rectangle as the layout/surface
    /// client instead of shrinking it by the frame border (AlertLabelBlue on
    /// a 28px count badge would otherwise report a 4px client for a 21px run).
    /// Auto-sized labels still measure their text as the framed client so
    /// Window adds the skin sides to the natural extent, and an explicit
    /// dialect `clientRect` already defines the framed client.
    pub(crate) fn content_client(
        &self,
        frame: Option<&crate::tree_source::FrameSource>,
        r: Rect,
    ) -> Rect {
        if self.kind == "List" {
            return r;
        }
        if matches!(self.kind.as_str(), "Label" | "ColorLabel")
            && self.dialect.client_rect.is_none()
            && !matches!(self.s("autoSizing", ""), "true" | "height")
        {
            return r;
        }
        frame_client(frame, r)
    }

    pub fn client(&self, r: Rect) -> Rect {
        self.content_client(self.frame(), r)
    }

    pub fn measure(&self, s: &str) -> f64 {
        self.presentation
            .text
            .font
            .as_ref()
            .map_or(0., |font| font.metrics.measure(s))
    }

    pub fn height(&self) -> f64 {
        self.presentation
            .text
            .font
            .as_ref()
            .map_or(0., |font| font.metrics.height)
    }

    pub(crate) fn for_text_state(&self, state: usize) -> Option<Self> {
        let font = self.presentation.text.states.get(state)?.as_ref()?;
        let mut styled = self.clone();
        styled.presentation.text.font_name = Some(font.name.clone());
        styled.presentation.text.font = Some(Arc::clone(&font.binding));
        Some(styled)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
pub(super) enum TextField {
    #[serde(rename = "displayText")]
    Display,
    #[serde(rename = "layoutText")]
    Layout,
    #[serde(rename = "translatedText")]
    Translated,
}

impl TextField {
    pub(super) fn from_key(key: &str) -> Option<Self> {
        match key {
            "displayText" => Some(Self::Display),
            "layoutText" => Some(Self::Layout),
            "translatedText" => Some(Self::Translated),
            _ => None,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Display => "displayText",
            Self::Layout => "layoutText",
            Self::Translated => "translatedText",
        }
    }

    fn apply(self, text: &mut NodeText, value: String) {
        match self {
            Self::Display => text.display = value,
            Self::Layout => text.layout = value,
            Self::Translated => text.translated = value,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Field {
    code: u32,
    attribute: String,
    kind: String,
    exclude_kind: String,
    text_safe: bool,
    typed: bool,
    metadata: Vec<TextField>,
}

#[derive(Deserialize)]
struct TextLayoutBlocker {
    kind: String,
    attribute: String,
    values: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FieldSchema {
    max_field_rows: usize,
    max_string_units: usize,
    text_layout_blockers: Vec<TextLayoutBlocker>,
    fields: Vec<Field>,
}

static FIELD_SCHEMA: LazyLock<FieldSchema> = LazyLock::new(|| {
    serde_json::from_str(include_str!("ui_field_schema.json")).expect("UI field schema")
});

pub(super) struct Fields {
    pub edits: Vec<(u32, usize, String)>,
    pub metadata: Vec<(u32, SourceMetadata)>,
    patches: BTreeMap<u32, NodeDelta>,
    order: BTreeMap<u32, usize>,
}

fn attribute(attributes: &[[String; 2]], name: &str) -> Result<usize> {
    let mut positions = attributes
        .iter()
        .enumerate()
        .filter(|(_, row)| row[0] == name);
    if let (Some((index, _)), None) = (positions.next(), positions.next()) {
        Ok(index)
    } else {
        Err("Typed UI field requires one accepted attribute".into())
    }
}

pub(super) fn text_safe(node: &Node) -> bool {
    !FIELD_SCHEMA.text_layout_blockers.iter().any(|rule| {
        (rule.kind.is_empty() || rule.kind == node.kind)
            && node
                .a(&rule.attribute)
                .is_some_and(|value| rule.values.iter().any(|v| v == value))
    })
}

impl Fields {
    pub fn read(tree: &Tree, input: &Value, rows: &[u32], strings: &[u16]) -> Result<Self> {
        if rows.len() % 5 != 0
            || rows.len() > FIELD_SCHEMA.max_field_rows * 5
            || strings.len() > FIELD_SCHEMA.max_string_units
            || !yes(&input["sourceRows"])
            || !input["resources"].is_null()
            || !input["defaults"].is_null()
            || input["remove"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
        {
            return Err("Invalid typed UI field packet".into());
        }
        let cold = input["nodes"].as_array().ok_or("Missing UI source rows")?;
        let mut slots = BTreeMap::new();
        let mut field_nodes = BTreeSet::new();
        let mut field_keys = BTreeSet::new();
        let mut edits = Vec::new();
        let mut patches = BTreeMap::<u32, NodeDelta>::new();
        for row in rows.chunks_exact(5) {
            let (ordinal, node, field, offset, length) = (
                row[0] as usize,
                row[1],
                row[2],
                row[3] as usize,
                row[4] as usize,
            );
            if offset > strings.len() || length > strings.len() - offset {
                return Err("Invalid typed UI field row".into());
            }
            match slots.entry(ordinal) {
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert(node);
                }
                std::collections::btree_map::Entry::Occupied(slot) => {
                    if *slot.get() != node {
                        return Err("Invalid typed UI field row".into());
                    }
                }
            }
            if !field_keys.insert((node, field)) {
                return Err("Invalid typed UI field row".into());
            }
            field_nodes.insert(node);
            let current = tree.nodes.get(&node).ok_or("Stale typed UI field node")?;
            let field = FIELD_SCHEMA
                .fields
                .iter()
                .find(|spec| spec.code == field)
                .ok_or("Unsupported typed UI field code")?;
            if !field.typed
                || !field.kind.is_empty() && field.kind != current.kind
                || field.exclude_kind == current.kind
                || field.text_safe && !text_safe(current)
            {
                return Err(format!(
                    "Unsupported typed UI field node {node} ({}.{})",
                    current.kind, field.attribute
                ));
            }
            let accepted = tree
                .source_rows
                .get(&node)
                .ok_or("Missing typed UI field source")?;
            let index = attribute(&accepted.attrs, &field.attribute)?;
            let value = String::from_utf16(&strings[offset..offset + length])
                .map_err(|_| "Invalid typed UI field UTF16")?;
            if !field.metadata.is_empty() && value.contains("#sb(") {
                return Err("Typed UI text requires resolved source bindings".into());
            }
            if accepted.attrs[index][1] != value {
                let patch = patches.entry(node).or_default();
                patch
                    .attrs
                    .insert(field.attribute.clone(), Some(value.clone()));
                for &field in &field.metadata {
                    patch.text.insert(field, value.clone());
                }
            }
            edits.push((node, index, value));
        }
        let count = cold.len() + slots.len();
        if count > 4096 || slots.keys().any(|ordinal| *ordinal >= count) {
            return Err("Typed UI field row budget".into());
        }
        let mut cold = cold.iter();
        let mut order = BTreeMap::new();
        for ordinal in 0..count {
            if let Some(node) = slots.get(&ordinal) {
                order.insert(*node, ordinal);
            } else if let Some(row) = cold.next() {
                // Invalid cold identities still follow the stable validation order.
                // Typed fields cannot introduce a cold-row alias.
                if let Ok(node) = id(&row["id"]) {
                    if field_nodes.contains(&node) {
                        return Err("Duplicate typed UI field source".into());
                    }
                    order.insert(node, ordinal);
                }
            }
        }
        Ok(Self {
            edits,
            metadata: Vec::new(),
            patches,
            order,
        })
    }

    pub fn compile_dependencies(&mut self, world: &World, tree: &Tree) -> Result<()> {
        for (&node, patch) in &mut self.patches {
            if patch.text.is_empty() {
                continue;
            }
            let current = &tree.nodes[&node];
            let strings = [TextField::Layout, TextField::Translated, TextField::Display]
                .map(|field| patch.text.get(&field).map_or("", String::as_str));
            let fonts = crate::tree_source::measure_text_fonts(
                world,
                &current.kind,
                &current.attrs,
                current.dialect.themed_text_button,
                &tree.source_resources,
                strings,
            )?
            .with_retained_fonts(current.presentation.text.font_sources());
            // Commit the same canonical values as the live text patch.
            let mut accepted = fonts.source_metadata();
            accepted.extend(
                patch
                    .text
                    .iter()
                    .map(|(&field, value)| (field.key().into(), SourceField::read(value))),
            );
            self.metadata.push((node, accepted));
            patch.fonts = Some(fonts);
        }
        Ok(())
    }

    pub fn merge(&mut self, rows: &mut Vec<NodeEdit>) {
        rows.extend(
            std::mem::take(&mut self.patches)
                .into_iter()
                .map(|(id, delta)| NodeEdit::Change { id, delta }),
        );
        rows.sort_by_key(|row| {
            row.node_id()
                .ok()
                .and_then(|id| self.order.get(&id))
                .copied()
                .unwrap_or(usize::MAX)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_keeps_order_and_rejects_duplicate_or_missing_attribute() {
        let attrs = |pairs: &[[&str; 2]]| {
            pairs
                .iter()
                .map(|[key, value]| [(*key).to_owned(), (*value).to_owned()])
                .collect::<Vec<_>>()
        };
        assert_eq!(
            attribute(
                &attrs(&[["name", "hand"], ["defaultVal", "-0"], ["color", "x"]]),
                "defaultVal"
            )
            .unwrap(),
            1
        );
        assert!(attribute(
            &attrs(&[["defaultVal", "1"], ["defaultVal", "2"]]),
            "defaultVal"
        )
        .is_err());
        assert!(attribute(&attrs(&[["name", "hand"]]), "defaultVal").is_err());
        assert_eq!(
            attribute(&attrs(&[["name", "kmh"], ["text", "000"]]), "text").unwrap(),
            1
        );
    }

    #[test]
    fn shared_schema_rejects_layout_and_compiler_dependencies() {
        for (kind, flags) in [
            ("Label", vec![("nativeTextWidth", "true")]),
            ("Label", vec![("autoSizing", "true")]),
            ("Label", vec![("autoSizing", "height")]),
            ("ToolTipWindow", vec![("vertAutoSizing", "true")]),
        ] {
            let mut attrs = vec![
                ("text", "old"),
                ("textColor", "black"),
                ("textColor2", "black"),
                ("visible", "false"),
            ];
            attrs.extend(flags);
            let tree = Tree::read(&serde_json::json!({"root":1,"nodes":[{
                "id":1,"kind":kind,"attrs":attrs,"children":[],"meta":{}
            }]}))
            .unwrap();
            let input = serde_json::json!({"sourceRows":true,"nodes":[]});
            for code in [1, 3, 5] {
                assert!(
                    Fields::read(&tree, &input, &[0, 1, code, 0, 3], &[110, 101, 119]).is_err()
                );
            }
            assert!(Fields::read(&tree, &input, &[0, 1, 4, 0, 4], &[116, 114, 117, 101]).is_ok());
        }
        let tree = Tree::read(&serde_json::json!({"root":1,"nodes":[{
            "id":1,"kind":"Graduation","attrs":[["uvRect","0 0 8 8"]],"children":[],"meta":{}
        }]}))
        .unwrap();
        assert!(Fields::read(
            &tree,
            &serde_json::json!({"sourceRows":true,"nodes":[]}),
            &[0, 1, 2, 0, 7],
            &[50, 32, 48, 32, 54, 32, 56]
        )
        .is_err());
    }
}
