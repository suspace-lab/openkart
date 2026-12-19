//! Compile authored NativeUI resources plus host capabilities into the
//! retained tree schema. This is the sole production metadata compiler.
use crate::tree::{number, text, yes, FontBinding, LayoutDefaults, Node, Rect, Result, StagedFont};
use crate::tree_animation::PanelScale;
use bevy_ecs::world::World;
#[cfg(test)]
use serde_json::json;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(crate) mod source_field;
mod widget_layout;
use source_field::{SourceField, SourceFieldValue, SourceFieldWriter, SourceMetadata};
pub(crate) use widget_layout::CompiledWidgets;

fn attrs(v: &Value) -> BTreeMap<String, String> {
    v["attributes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            Some((
                a["name"].as_str()?.to_owned(),
                a["value"].as_str()?.to_owned(),
            ))
        })
        .rev()
        .collect()
}

fn uv(a: &BTreeMap<String, String>, key: &str) -> Result<Rect> {
    let p = nums(a, key, "0 0 0 0", 4, false)?;
    Ok(Rect {
        x: p[0],
        y: p[1],
        w: p[2] - p[0],
        h: p[3] - p[1],
    })
}

fn nums(
    a: &BTreeMap<String, String>,
    key: &str,
    fallback: &str,
    count: usize,
    float: bool,
) -> Result<Vec<f64>> {
    let raw = a.get(key).map(String::as_str).unwrap_or(fallback);
    let values = crate::tree::parse_numbers(raw)?;
    if values.len() != count {
        return Err(format!("Invalid UI source {key} arity"));
    }
    Ok(if float {
        values.into_iter().map(|n| n as f32 as f64).collect()
    } else {
        values
    })
}

fn n(a: &BTreeMap<String, String>, key: &str, fallback: f64) -> Result<f64> {
    if !a.contains_key(key) {
        Ok(fallback)
    } else {
        Ok(nums(a, key, "", 1, true)?[0])
    }
}

fn boolean(a: &BTreeMap<String, String>, key: &str) -> Result<bool> {
    match a.get(key).map(String::as_str) {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        _ => Err(format!("Invalid UI source boolean {key}")),
    }
}

#[derive(Default)]
pub(crate) struct SourceResources {
    frames: BTreeMap<String, Vec<BTreeMap<String, String>>>,
    assets: BTreeMap<String, Option<SourceImage>>,
    fonts: BTreeMap<String, u32>,
    skin: SourceSkin,
}

#[derive(Default)]
struct SourceSkin {
    frame_aliases: BTreeMap<String, String>,
    widget_frames: BTreeMap<String, String>,
    missing_frame_fallback: Option<String>,
    font_style_fallback: bool,
    combo_respects_show_flag: bool,
}

#[derive(Clone, serde::Serialize)]
#[serde(untagged)]
enum SourceImageId {
    Name(String),
    Number(serde_json::Number),
}

impl SourceFieldValue for SourceImageId {
    fn encode(&self, out: &mut SourceFieldWriter) {
        match self {
            Self::Name(value) => value.encode(out),
            Self::Number(value) => value.encode(out),
        }
    }
}

struct SourceImage {
    id: Option<SourceImageId>,
    size: ImageSize,
}

#[derive(Clone, serde::Serialize)]
#[serde(transparent)]
pub(crate) struct ImageSize([Option<serde_json::Number>; 2]);

impl SourceFieldValue for ImageSize {
    fn encode(&self, out: &mut SourceFieldWriter) {
        self.0.as_slice().encode(out);
    }
}

impl ImageSize {
    pub(crate) fn layout(&self) -> [f64; 2] {
        self.0.each_ref().map(|value| {
            value
                .as_ref()
                .and_then(serde_json::Number::as_f64)
                .unwrap_or(0.)
        })
    }
}

impl SourceResources {
    pub(crate) fn from_wire(resources: &Value) -> Self {
        let mut frames = BTreeMap::new();
        for frame in resources["frames"]["children"]
            .as_array()
            .into_iter()
            .flatten()
        {
            frames
                .entry(text(&frame["name"]).to_owned())
                .or_insert_with(|| {
                    frame["children"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(attrs)
                        .collect()
                });
        }
        let object = |key: &'static str| resources[key].as_object().into_iter().flatten();
        let assets = object("assets")
            .map(|(key, row)| {
                let image = (!row.is_null()).then(|| SourceImage {
                    id: row["id"]
                        .as_str()
                        .map(|id| SourceImageId::Name(id.to_owned()))
                        .or_else(|| row["id"].as_number().cloned().map(SourceImageId::Number)),
                    size: ImageSize([
                        row["width"].as_number().cloned(),
                        row["height"].as_number().cloned(),
                    ]),
                });
                (key.clone(), image)
            })
            .collect();
        let fonts = object("fonts")
            .filter(|(_, row)| !row.is_null())
            .map(|(key, row)| (key.clone(), number(&row["id"]) as u32))
            .collect();
        let skin = &resources["skin"];
        let string_map = |key: &str| {
            skin[key]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
                .collect()
        };
        Self {
            frames,
            assets,
            fonts,
            skin: SourceSkin {
                frame_aliases: string_map("frameAliases"),
                widget_frames: string_map("widgetFrames"),
                missing_frame_fallback: skin["missingFrameFallback"].as_str().map(str::to_owned),
                font_style_fallback: skin["fontStyleFallback"] == true,
                combo_respects_show_flag: skin["comboRespectsShowFlag"] == true,
            },
        }
    }

    fn font(&self, name: &str) -> u32 {
        self.fonts.get(name).copied().unwrap_or(0)
    }

    pub(crate) fn image_count(&self) -> usize {
        self.assets.len()
    }
}

fn frame(
    resources: &SourceResources,
    name: Option<&str>,
    state: usize,
) -> Result<Option<FrameSource>> {
    let Some(name) = name else {
        return Ok(None);
    };
    if ["static", "null", "none", "NoFrame"].contains(&name) {
        return Ok(Some(compile_frame(&BTreeMap::new())?));
    }
    let skin = &resources.skin;
    let definition = resources
        .frames
        .get(name)
        .or_else(|| resources.frames.get(skin.frame_aliases.get(name)?))
        .or_else(|| resources.frames.get(skin.missing_frame_fallback.as_ref()?));
    let Some(children) = definition else {
        return Err(format!("Missing UI source frame {name}"));
    };
    if children.is_empty() {
        return Ok(None);
    }
    Ok(Some(compile_frame(
        &children[state.min(children.len() - 1)],
    )?))
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
enum FrameClient {
    None,
    Fill,
    TransFill,
}

impl SourceFieldValue for FrameClient {
    fn encode(&self, out: &mut SourceFieldWriter) {
        let name = match self {
            Self::None => "none",
            Self::Fill => "fill",
            Self::TransFill => "transFill",
        };
        name.encode(out);
    }
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FrameSource {
    pub(crate) texture: String,
    client_type: FrameClient,
    pub(crate) caption: Rect,
    pub(crate) left: Rect,
    pub(crate) right: Rect,
    pub(crate) client: Rect,
    pub(crate) bottom: Rect,
    pub(crate) caption_left_margin: f64,
    pub(crate) caption_right_margin: f64,
    pub(crate) bottom_left_margin: f64,
    pub(crate) bottom_right_margin: f64,
    #[serde(skip)]
    border: [f64; 4],
    #[serde(skip)]
    pub(crate) client_extent: [f64; 2],
}

impl SourceFieldValue for Rect {
    fn encode(&self, out: &mut SourceFieldWriter) {
        out.object(4);
        out.field("height", &self.h);
        out.field("width", &self.w);
        out.field("x", &self.x);
        out.field("y", &self.y);
    }
}

impl SourceFieldValue for FrameSource {
    fn encode(&self, out: &mut SourceFieldWriter) {
        // Use canonical field order for comparisons with authored metadata.
        out.object(11);
        out.field("bottom", &self.bottom);
        out.field("bottomLeftMargin", &self.bottom_left_margin);
        out.field("bottomRightMargin", &self.bottom_right_margin);
        out.field("caption", &self.caption);
        out.field("captionLeftMargin", &self.caption_left_margin);
        out.field("captionRightMargin", &self.caption_right_margin);
        out.field("client", &self.client);
        out.field("clientType", &self.client_type);
        out.field("left", &self.left);
        out.field("right", &self.right);
        out.field("texture", &self.texture);
    }
}

impl FrameSource {
    pub(crate) fn from_wire(value: &Value) -> Option<Self> {
        if value.is_null() {
            return None;
        }
        let client_type = match value["clientType"].as_str() {
            Some("none") => FrameClient::None,
            Some("transFill") => FrameClient::TransFill,
            _ => FrameClient::Fill,
        };
        let field = |name| Rect::value(&value[name]);
        let number = |name| crate::tree::number(&value[name]);
        Some(Self {
            texture: value["texture"].as_str().unwrap_or("").to_owned(),
            client_type,
            caption: field("caption"),
            left: field("left"),
            right: field("right"),
            client: field("client"),
            bottom: field("bottom"),
            caption_left_margin: number("captionLeftMargin"),
            caption_right_margin: number("captionRightMargin"),
            bottom_left_margin: number("bottomLeftMargin"),
            bottom_right_margin: number("bottomRightMargin"),
            border: [
                crate::tree::at(&value["left"], "width"),
                crate::tree::at(&value["right"], "width"),
                crate::tree::at(&value["caption"], "height"),
                crate::tree::at(&value["bottom"], "height"),
            ],
            client_extent: [
                crate::tree::at(&value["client"], "width"),
                crate::tree::at(&value["client"], "height"),
            ],
        })
    }

    pub(crate) fn for_layout(mut self) -> Self {
        // The compiled representation serializes non-finite words as null, and the
        // layout reader interprets null as zero.
        for rect in [
            &mut self.caption,
            &mut self.left,
            &mut self.right,
            &mut self.client,
            &mut self.bottom,
        ] {
            let [x, y, w, h] = rect.array().map(layout_number);
            *rect = Rect { x, y, w, h };
        }
        for margin in [
            &mut self.caption_left_margin,
            &mut self.caption_right_margin,
            &mut self.bottom_left_margin,
            &mut self.bottom_right_margin,
        ] {
            *margin = layout_number(*margin);
        }
        self.border = [self.left.w, self.right.w, self.caption.h, self.bottom.h];
        self.client_extent = [self.client.w, self.client.h];
        self
    }

    pub(crate) fn scroll_extent(&self) -> [f64; 2] {
        let number = layout_number;
        [
            number(self.left.w) + number(self.right.w) + number(self.client.w),
            number(self.caption.h) + number(self.bottom.h) + number(self.client.h),
        ]
    }

    pub(crate) fn border(&self) -> [f64; 4] {
        self.border
    }

    pub(crate) fn paints_client(&self) -> bool {
        !matches!(self.client_type, FrameClient::None)
    }
}

fn layout_number(value: f64) -> f64 {
    if value.is_finite() {
        value
    } else {
        0.
    }
}

fn compile_frame(a: &BTreeMap<String, String>) -> Result<FrameSource> {
    let client_type = match a.get("clientType").map(String::as_str) {
        None | Some("none") => FrameClient::None,
        Some("fill") => FrameClient::Fill,
        // Both spellings map to the transparent fill client type.
        Some("trans" | "transFill") => FrameClient::TransFill,
        _ => return Err("Invalid UI frame clientType".into()),
    };
    let margin = |key: &str| -> Result<f64> {
        Ok(a.get(key)
            .map(|s| s.parse::<f64>())
            .transpose()
            .map_err(|_| "Invalid UI frame margin")?
            .unwrap_or(0.))
    };
    let caption = uv(a, "captionUV")?;
    let left = uv(a, "leftUV")?;
    let right = uv(a, "rightUV")?;
    let client = uv(a, "clientUV")?;
    let bottom = uv(a, "bottomUV")?;
    Ok(FrameSource {
        texture: a.get("texture").cloned().unwrap_or_default(),
        client_type,
        caption,
        left,
        right,
        client,
        bottom,
        border: [left.w, right.w, caption.h, bottom.h],
        client_extent: [client.w, client.h],
        caption_left_margin: margin("captionLeftMargin")?,
        caption_right_margin: margin("captionRightMargin")?,
        bottom_left_margin: margin("bottomLeftMargin")?,
        bottom_right_margin: margin("bottomRightMargin")?,
    })
}

fn extent(a: &BTreeMap<String, String>, image: [f64; 2]) -> Result<(f64, f64)> {
    let f = |n: f64| n as f32 as f64;
    for key in [
        "windowRect",
        "clientRect",
        "leftTopTex",
        "leftTopWH",
        "windowSize",
        "clientSize",
    ] {
        if a.contains_key(key) {
            return match key {
                "windowRect" => {
                    let p = nums(a, key, "", 4, true)?;
                    Ok((f(p[2] - p[0]), f(p[3] - p[1])))
                }
                "leftTopWH" => {
                    let p = nums(a, key, "", 4, true)?;
                    Ok((p[2], p[3]))
                }
                "leftTopTex" => {
                    nums(a, key, "", 2, true)?;
                    Ok((image[0], image[1]))
                }
                "windowSize" | "clientSize" => {
                    let p = nums(a, key, "", 2, true)?;
                    Ok((p[0], p[1]))
                }
                _ => Err("Unsupported source extent".into()),
            };
        }
    }
    Ok((10., 10.))
}

fn icon(a: &BTreeMap<String, String>, state: u32) -> Option<String> {
    if let Some(raw) = a.get("icon").filter(|s| !s.is_empty()) {
        if !raw.contains('(') {
            return Some(raw.clone());
        }
        let wanted = ["Normal", "Focus", "Select", "Disable", "Normal"][state as usize];
        let mut normal = None;
        let mut selected = None;
        for item in raw.split(';') {
            let Some((key, value)) = item.split_once('(') else {
                continue;
            };
            let Some(value) = value.strip_suffix(')') else {
                continue;
            };
            if key == "Normal" {
                normal = Some(value.to_owned())
            }
            if key == wanted {
                selected = Some(value.to_owned())
            }
        }
        return selected.or(normal);
    }
    let raw = a
        .get("iconSetRecur")
        .or(a.get("iconSet"))
        .filter(|s| !s.is_empty())?;
    let at = raw
        .rfind('@')
        .filter(|at| *at + 1 < raw.len())
        .unwrap_or(raw.len());
    Some(format!(
        "{}{}{}{}",
        &raw[..at],
        a.get("iconInfix").map(String::as_str).unwrap_or("_"),
        state + 1,
        &raw[at..]
    ))
}

/// Resolve the four authored icon state tokens using the paint compiler's rule.
pub fn state_icon_tokens(row: &Value) -> [Option<String>; 4] {
    let attrs = row["attrs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|attr| Some((attr[0].as_str()?.into(), attr[1].as_str()?.into())))
        .collect();
    std::array::from_fn(|state| icon(&attrs, state as u32))
}

pub fn image_state(raw: &str, state: u32) -> String {
    let at = raw
        .rfind('@')
        .filter(|at| *at + 1 < raw.len())
        .unwrap_or(raw.len());
    format!("{}{}{}", &raw[..at], state, &raw[at..])
}

fn default_frame<'a>(
    kind: &str,
    a: &'a BTreeMap<String, String>,
    resources: &'a SourceResources,
) -> Option<&'a str> {
    a.get("frame")
        .map(String::as_str)
        .or_else(|| resources.skin.widget_frames.get(kind).map(String::as_str))
        .or(match kind {
            "CaptionWindow" => Some("DefaultCaptionWindow"),
            "TextButton" => Some("DefaultStaticButton"),
            "Edit" => Some("DefaultEdit"),
            "PlaneCheckButton" => Some("DefaultCheckButton"),
            "ToolTipWindow" => Some("BlueToolTip"),
            _ => None,
        })
}

fn resolved_font_name<'a>(
    get: impl Fn(&str) -> Option<&'a str>,
    resources: &SourceResources,
    override_key: Option<&str>,
) -> String {
    let fallback = resources.skin.font_style_fallback;
    let explicit = override_key.and_then(&get).or_else(|| get("textRender"));
    if !fallback {
        return explicit.unwrap_or("default").to_owned();
    }
    let candidate = explicit.map(str::to_owned).unwrap_or_else(|| {
        format!(
            "{}{}",
            get("fontStyle").unwrap_or("default"),
            get("fontSize").unwrap_or("")
        )
    });
    if resources.fonts.contains_key(&candidate) {
        candidate
    } else {
        "default".to_owned()
    }
}

pub fn is_tab_button(kind: &str) -> bool {
    // MenuImageButton delegates to TabButton.
    matches!(kind, "TabButton" | "MenuImageButton")
}

pub fn selected_tab(node: &Node) -> bool {
    is_tab_button(&node.kind)
        && node.a("selected").or_else(|| node.a("actived")) == Some("true")
        && node.a("enable") != Some("false")
}

fn active_frame<'a>(node: &'a Node, resources: &'a SourceResources) -> Option<&'a str> {
    let normal = default_frame(&node.kind, &node.attrs, resources);
    if !selected_tab(node) {
        return normal;
    }
    // TabButton loads altFrame separately.
    node.a("altFrame").or_else(|| {
        if node.a("isLast") != Some("true") && normal == Some("TabSelectorNoShadow") {
            Some("TabSelector")
        } else {
            normal
        }
    })
}

fn raster_text(kind: &str, native_width: Option<&str>) -> bool {
    (!crate::tree_animation::character_panel(kind) && kind != "Graduation")
        || native_width == Some("true")
}

pub const BUTTON_TEXT_STATES: [(&str, &str, &str); 4] = [
    ("textRender", "textColor", "textColor2"),
    ("overTextRender", "overTextColor", "overTextColor2"),
    ("clickedTextRender", "clickedTextColor", "clickedTextColor2"),
    (
        "disabledTextRender",
        "disabledTextColor",
        "disabledTextColor2",
    ),
];

impl SourceFieldValue for crate::compute::MeasuredFont {
    fn encode(&self, out: &mut SourceFieldWriter) {
        out.object(2);
        out.field("advances", &self.advances);
        out.field("height", &self.height);
    }
}

impl SourceFieldValue for StagedFont {
    fn encode(&self, out: &mut SourceFieldWriter) {
        out.object(2);
        out.field("metrics", &self.binding.source);
        out.field("name", &self.name);
    }
}

#[derive(Clone, Default)]
pub(crate) struct CompiledFonts {
    pub(crate) name: Option<String>,
    pub(crate) font: Option<Arc<FontBinding>>,
    pub(crate) width_font: Option<Arc<FontBinding>>,
    pub(crate) states: Option<Vec<Option<StagedFont>>>,
}

impl CompiledFonts {
    fn without_text() -> Self {
        let cleared = FontBinding::cleared();
        Self {
            font: Some(Arc::clone(&cleared)),
            width_font: Some(cleared),
            ..Self::default()
        }
    }

    pub(crate) fn with_retained_fonts(
        mut self,
        [font, width]: [Option<Arc<FontBinding>>; 2],
    ) -> Self {
        self.font = Some(self.font.or(font).unwrap_or_else(FontBinding::cleared));
        self.width_font = Some(
            self.width_font
                .or(width)
                .unwrap_or_else(FontBinding::cleared),
        );
        self
    }

    pub(crate) fn source_metadata(&self) -> SourceMetadata {
        let mut metadata = SourceMetadata::new();
        if let Some(name) = &self.name {
            metadata.insert("fontName".into(), SourceField::read(name));
        }
        for (key, font) in [("font", &self.font), ("widthFont", &self.width_font)] {
            if let Some(font) = font {
                metadata.insert(key.into(), font.source.clone());
            }
        }
        if let Some(states) = &self.states {
            metadata.insert("stateFonts".into(), SourceField::read(states));
        }
        metadata
    }

    pub(crate) fn changed(
        mut self,
        before: &SourceMetadata,
        after: &SourceMetadata,
    ) -> Option<Self> {
        let changed = |key| before.get(key) != after.get(key);
        self.name = self.name.filter(|_| changed("fontName"));
        self.font = self.font.filter(|_| changed("font"));
        self.width_font = self.width_font.filter(|_| changed("widthFont"));
        self.states = self.states.filter(|_| changed("stateFonts"));
        let any = self.name.is_some()
            || self.font.is_some()
            || self.width_font.is_some()
            || self.states.is_some();
        any.then_some(self)
    }

    pub(crate) fn paint_only(&self, text_safe: bool) -> bool {
        text_safe && self.name.is_none() && self.states.is_none()
    }
}

fn measure_source_fonts<'a>(
    world: &World,
    get: impl Fn(&str) -> Option<&'a str> + Copy,
    themed: bool,
    resources: &SourceResources,
    content: &str,
) -> Result<CompiledFonts> {
    let name = resolved_font_name(get, resources, None);
    let width_name = resolved_font_name(get, resources, Some("nativeTextWidthRender"));
    let font = |name: &str| {
        let id = resources.font(name);
        (id != 0)
            .then(|| crate::compute::measure_font(world, id, content).map(FontBinding::measured))
            .transpose()
    };
    let normal = font(&name)?;
    let width = font(&width_name)?;
    let states = if themed {
        Some(
            BUTTON_TEXT_STATES
                .iter()
                .map(|(key, _, _)| {
                    let Some(candidate) = get(key).filter(|candidate| *candidate != name) else {
                        return Ok(None);
                    };
                    let binding = font(candidate)?
                        .ok_or_else(|| format!("Missing UI button font {candidate}"))?;
                    Ok(Some(StagedFont {
                        name: candidate.to_owned(),
                        binding,
                    }))
                })
                .collect::<Result<Vec<_>>>()?,
        )
    } else {
        None
    };
    Ok(CompiledFonts {
        name: Some(name),
        font: normal,
        width_font: width,
        states,
    })
}

// Both source rows and typed edits measure the layout, translated, and
// displayed strings in that order, followed by the ellipsis glyph.
pub(crate) fn measure_text_fonts(
    world: &World,
    kind: &str,
    attrs: &BTreeMap<String, String>,
    themed: bool,
    resources: &SourceResources,
    strings: [&str; 3],
) -> Result<CompiledFonts> {
    let get = |key: &str| attrs.get(key).map(String::as_str);
    if !raster_text(kind, get("nativeTextWidth")) {
        return Ok(CompiledFonts::without_text());
    }
    let content = strings.into_iter().chain(["…"]).collect::<String>();
    measure_source_fonts(world, get, themed, resources, &content)
}

fn compile_text_fonts(
    world: &World,
    kind: &str,
    attrs: &BTreeMap<String, String>,
    themed: bool,
    resources: &SourceResources,
    meta: &mut Map<String, Value>,
) -> Result<CompiledFonts> {
    let strings =
        ["layoutText", "translatedText", "displayText"].map(|key| meta.get(key).map_or("", text));
    let mut compiled = measure_text_fonts(world, kind, attrs, themed, resources, strings)?;
    if compiled.name.is_none() {
        meta.remove("font");
        meta.remove("widthFont");
        return Ok(compiled);
    }
    meta.remove("fontName");
    for (key, output) in [
        ("font", &mut compiled.font),
        ("widthFont", &mut compiled.width_font),
    ] {
        if output.is_some() {
            meta.remove(key);
        } else if !meta.contains_key(key) {
            *output = Some(FontBinding::cleared());
        }
    }
    if compiled.states.is_some() {
        meta.remove("stateFonts");
    }
    Ok(compiled)
}

const SOURCE_FONT_KEYS: [&str; 8] = [
    "nativeTextWidth",
    "nativeTextWidthRender",
    "textRender",
    "fontStyle",
    "fontSize",
    BUTTON_TEXT_STATES[1].0,
    BUTTON_TEXT_STATES[2].0,
    BUTTON_TEXT_STATES[3].0,
];

struct SourceFontAttributes<'a>([Option<&'a str>; SOURCE_FONT_KEYS.len()]);

impl<'a> SourceFontAttributes<'a> {
    fn from_wire(row: &'a Value) -> Self {
        let mut first = [None; SOURCE_FONT_KEYS.len()];
        for attribute in row["attrs"].as_array().into_iter().flatten() {
            let Some(key) = attribute[0].as_str() else {
                continue;
            };
            if let Some(index) = SOURCE_FONT_KEYS.iter().position(|name| *name == key) {
                first[index].get_or_insert_with(|| attribute[1].as_str());
            }
        }
        Self(first.map(Option::flatten))
    }

    fn get(&self, key: &str) -> Option<&'a str> {
        let index = SOURCE_FONT_KEYS.iter().position(|name| *name == key)?;
        self.0[index]
    }
}

// The compiler's only World dependency is font_metadata below. Exact raw rows
// can be reused while defaults/resources stay fixed only when neither resolved
// font reads mutable Face metrics. Bitmap/filter metric chains must still be
// live on every packet. First matching tuples preserve Node::parse's duplicate
// precedence; malformed rows still go through compilation.
pub(crate) struct SourceFontDependencies<'a> {
    text: Option<SourceFontAttributes<'a>>,
    themed: bool,
}

impl<'a> SourceFontDependencies<'a> {
    pub(crate) fn from_wire(row: &'a Value) -> Self {
        let text = yes(&row["meta"]["sourceBindings"])
            .then(|| SourceFontAttributes::from_wire(row))
            .filter(|attributes| {
                raster_text(text(&row["kind"]), attributes.get("nativeTextWidth"))
            });
        Self {
            text,
            themed: yes(&row["dialect"]["themedTextButton"]),
        }
    }

    pub(crate) fn reusable(&self, world: &World, resources: &SourceResources) -> bool {
        let Some(attributes) = &self.text else {
            return true;
        };
        let get = |key: &str| attributes.get(key);
        let state_fonts = BUTTON_TEXT_STATES
            .into_iter()
            .skip(1)
            .filter(|_| self.themed)
            .map(|(key, _, _)| key);
        [None, Some("nativeTextWidthRender")]
            .into_iter()
            .map(|key| resolved_font_name(get, resources, key))
            .chain(state_fonts.map(|key| get(key).unwrap_or("default").to_owned()))
            .all(|name| {
                let id = resources.font(&name);
                id == 0 || crate::compute::font_metadata_immutable(world, id)
            })
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FrameBindings {
    pub(crate) frame: Option<FrameSource>,
    pub(crate) frames: Vec<Option<FrameSource>>,
    pub(crate) backing: Option<FrameSource>,
    pub(crate) caption_bg: Option<FrameSource>,
    pub(crate) leg: Option<FrameSource>,
    pub(crate) combo_frames: Vec<Option<FrameSource>>,
    pub(crate) scroll_frames: Option<ScrollFrameBindings>,
}

#[derive(serde::Serialize)]
pub(crate) struct ScrollFrameBindings {
    pub(crate) previous: Option<FrameSource>,
    pub(crate) next: Option<FrameSource>,
    pub(crate) thumb: Option<FrameSource>,
}

impl SourceFieldValue for ScrollFrameBindings {
    fn encode(&self, out: &mut SourceFieldWriter) {
        out.object(3);
        out.field("next", &self.next);
        out.field("previous", &self.previous);
        out.field("thumb", &self.thumb);
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImageBindings {
    images: BTreeMap<String, Option<SourceImageId>>,
    pub(crate) image_sizes: BTreeMap<String, ImageSize>,
    // No compiled value means the authored layout override is in metadata.
    // A compiled null clears the selected image when the asset is missing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) image: Option<Option<ImageSize>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) button_image_size: Option<ImageSize>,
}

impl ImageBindings {
    pub(crate) fn layout_images(&self) -> BTreeMap<String, String> {
        self.images
            .iter()
            .filter_map(|(token, id)| {
                let Some(SourceImageId::Name(id)) = id else {
                    return None;
                };
                Some((token.clone(), id.clone()))
            })
            .collect()
    }
}

#[derive(serde::Serialize)]
pub(crate) struct PresentationBindings {
    #[serde(flatten)]
    pub(crate) frames: FrameBindings,
    #[serde(flatten)]
    pub(crate) images: ImageBindings,
}

impl PresentationBindings {
    pub(crate) fn source_metadata(&self) -> SourceMetadata {
        PresentationField::ALL
            .into_iter()
            .filter(|field| field.produced(self))
            .map(|field| {
                use PresentationField::*;
                let value = match field {
                    Normal => SourceField::read(&self.frames.frame),
                    States => SourceField::read(&self.frames.frames),
                    Backing => SourceField::read(&self.frames.backing),
                    Caption => SourceField::read(&self.frames.caption_bg),
                    Leg => SourceField::read(&self.frames.leg),
                    Combo => SourceField::read(&self.frames.combo_frames),
                    Scroll => SourceField::read(&self.frames.scroll_frames),
                    Images => SourceField::read(&self.images.images),
                    ImageSizes => SourceField::read(&self.images.image_sizes),
                    Image => SourceField::read(&self.images.image),
                    ButtonImage => SourceField::read(&self.images.button_image_size),
                };
                (field.key().to_owned(), value)
            })
            .collect()
    }
}

#[derive(Clone, Copy)]
pub(crate) enum PresentationField {
    Normal,
    States,
    Backing,
    Caption,
    Leg,
    Combo,
    Scroll,
    Images,
    ImageSizes,
    Image,
    ButtonImage,
}

impl PresentationField {
    pub(crate) const ALL: [Self; 11] = [
        Self::Normal,
        Self::States,
        Self::Backing,
        Self::Caption,
        Self::Leg,
        Self::Combo,
        Self::Scroll,
        Self::Images,
        Self::ImageSizes,
        Self::Image,
        Self::ButtonImage,
    ];

    pub(crate) fn produced(self, bindings: &PresentationBindings) -> bool {
        match self {
            Self::Image => bindings.images.image.is_some(),
            Self::ButtonImage => bindings.images.button_image_size.is_some(),
            _ => true,
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Normal => "frame",
            Self::States => "frames",
            Self::Backing => "backing",
            Self::Caption => "captionBg",
            Self::Leg => "leg",
            Self::Combo => "comboFrames",
            Self::Scroll => "scrollFrames",
            Self::Images => "images",
            Self::ImageSizes => "imageSizes",
            Self::Image => "image",
            Self::ButtonImage => "buttonImageSize",
        }
    }
}

struct ImageSources {
    aliases: BTreeMap<String, Option<String>>,
    slot_tokens: Vec<String>,
}

impl ImageSources {
    fn take(metadata: &mut Map<String, Value>) -> Self {
        let slot_tokens = metadata["slotBinding"]["tokens"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let aliases = match metadata
            .remove("imageAliases")
            .expect("no entry found for key")
        {
            Value::Object(aliases) => aliases
                .into_iter()
                .map(|(token, target)| {
                    let target = match target {
                        Value::String(name) => Some(name),
                        _ => None,
                    };
                    (token, target)
                })
                .collect(),
            _ => BTreeMap::new(),
        };
        Self {
            aliases,
            slot_tokens,
        }
    }
}

struct LayoutImageOverride {
    size: [f64; 2],
    character_texture: Option<[SourceField; 2]>,
}

impl LayoutImageOverride {
    fn take(metadata: &mut Map<String, Value>, character: bool) -> Option<Self> {
        let image = metadata
            .remove("layoutImage")
            .filter(|value| !value.is_null())?;
        let size = [number(&image[0]), number(&image[1])];
        let character_texture =
            character.then(|| std::array::from_fn(|axis| SourceField::read(&image[axis])));
        metadata.insert("image".into(), image);
        Some(Self {
            size,
            character_texture,
        })
    }
}

struct SourceControls {
    choice: bool,
    owner: Option<bool>,
    action: Option<bool>,
    page_actions: Option<bool>,
}

impl SourceControls {
    fn from_wire(metadata: &Map<String, Value>) -> Self {
        Self {
            choice: yes(&metadata["choice"]),
            owner: metadata.get("controlOwner").map(yes),
            action: metadata.get("action").map(yes),
            page_actions: metadata.get("pageActions").map(yes),
        }
    }

    fn hit_mask(&self, kind: &str, button: bool, enabled: bool, scroll_type: Option<&str>) -> u32 {
        let action = || self.action.expect("no entry found for key");
        (self.owner.expect("no entry found for key")
            || ((button || kind == "RiderCard" || self.choice || kind == "Edit")
                && action()
                && enabled)) as u32
            | if self.page_actions.expect("no entry found for key") {
                2
            } else {
                0
            }
            | if ["TabControl", "List"].contains(&kind)
                || kind == "ViewportPanel" && matches!(scroll_type, Some("horizontal" | "vertical"))
            {
                4
            } else {
                0
            }
            | if kind == "ScrollBar" && enabled && action() {
                8
            } else {
                0
            }
    }
}

pub(crate) struct CompiledSource {
    pub(crate) node: Node,
    pub(crate) attrs: Vec<[String; 2]>,
    pub(crate) metadata: Map<String, Value>,
    pub(crate) presentation: Arc<PresentationBindings>,
    pub(crate) panel: Option<Arc<PanelScale>>,
    pub(crate) fonts: CompiledFonts,
    pub(crate) widgets: CompiledWidgets,
}

pub(crate) enum SourceInput {
    RawJson(Value),
    Compiled(Box<CompiledSource>),
}

pub(crate) fn compile(
    world: &World,
    mut row: Value,
    resources: &SourceResources,
    defaults: &LayoutDefaults,
) -> Result<SourceInput> {
    if !yes(&row["meta"]["sourceBindings"]) {
        return Ok(SourceInput::RawJson(row));
    }
    let parsed = Node::parse(&row)?;
    let attrs = Node::authored_attrs(&row);
    let a = &parsed.attrs;
    let kind = parsed.kind.as_str();
    let get = |key: &str| a.get(key).map(String::as_str);
    let Value::Object(mut metadata) = std::mem::take(&mut row["meta"]) else {
        return Err("Invalid UI source bindings".into());
    };
    let m = &mut metadata;
    let panel =
        if let Some(panel_animation) = m.get("panelAnimation").filter(|value| !value.is_null()) {
            if !matches!(kind, "TonPanel" | "TonCharPanel") || get("panelAnimPack").is_none() {
                return Err("Unexpected UI panel scale animation".into());
            }
            let panel = Arc::new(PanelScale::from_pack(panel_animation)?);
            m.remove("panelPhase");
            Some(panel)
        } else {
            None
        };
    let name = active_frame(&parsed, resources);
    let frames = (0..4)
        .map(|state| frame(resources, name, state))
        .collect::<Result<Vec<_>>>()?;
    let backing = match m.remove("backingName") {
        Some(Value::String(name)) => frame(resources, Some(&name), 0)?,
        _ => None,
    };
    let caption = frame(
        resources,
        if get("useCaptionLabel") == Some("true") {
            Some("CaptionBg")
        } else {
            None
        },
        0,
    )?;
    let leg_name = if kind == "ToolTipWindow"
        && get("regStyle").is_some()
        && frames[0]
            .as_ref()
            .is_some_and(|frame| !frame.texture.is_empty())
    {
        let style = get("regStyle").unwrap();
        let mut chars = style.chars();
        Some(format!(
            "{}Leg{}{}",
            name.unwrap_or(""),
            chars.next().unwrap_or_default().to_uppercase(),
            chars.as_str()
        ))
    } else {
        None
    };
    let leg = frame(resources, leg_name.as_deref(), 0)?;
    let skin = &resources.skin;
    let controls = SourceControls::from_wire(m);
    let combo = if !controls.choice {
        None
    } else if kind == "ComboBox" {
        if skin.combo_respects_show_flag && get("showDropDownButton") == Some("false") {
            Some("NoFrame")
        } else {
            Some(
                get("dropDownButtonFrame")
                    .or_else(|| {
                        skin.widget_frames
                            .get("comboDropDownButton")
                            .map(String::as_str)
                    })
                    .unwrap_or("ComboInnerDropDownButton"),
            )
        }
    } else if kind != "MacComboBox" {
        Some(get("dropDownButtonFrame").unwrap_or("DropDownBulletButtonScale"))
    } else if get("useDropDownButton") == Some("true") {
        Some(get("dropDownButtonFrame").unwrap_or(&defaults.combo_box.frame))
    } else {
        None
    };
    let combo_frames = if combo.is_some() {
        (0..4)
            .map(|state| frame(resources, combo, state))
            .collect::<Result<Vec<_>>>()?
    } else {
        vec![]
    };
    let scroll_frames = if kind == "ScrollBar" {
        let vertical = get("scrollType") == Some("vertical");
        let prefix = if vertical {
            "DefaultVertical"
        } else {
            "DefaultHorizon"
        };
        let scroll_frame = |attr, vertical_key, horizontal_key, suffix| {
            let skin_key = if vertical {
                vertical_key
            } else {
                horizontal_key
            };
            let fallback = skin
                .widget_frames
                .get(skin_key)
                .cloned()
                .unwrap_or_else(|| format!("{prefix}{suffix}"));
            frame(resources, Some(get(attr).unwrap_or(&fallback)), 0)
        };
        Some(ScrollFrameBindings {
            previous: scroll_frame(
                "upButton",
                "scrollVerticalUp",
                "scrollHorizontalUp",
                "ScrollUpButton",
            )?,
            next: scroll_frame(
                "downButton",
                "scrollVerticalDown",
                "scrollHorizontalDown",
                "ScrollDownButton",
            )?,
            thumb: scroll_frame(
                "scrollButton",
                "scrollVerticalThumb",
                "scrollHorizontalThumb",
                "ScrollButton",
            )?,
        })
    } else {
        None
    };
    let mut tokens = BTreeSet::new();
    for key in [
        "texture",
        "selectedTexture",
        "focusedTexture",
        "activeButtonImage",
    ] {
        if let Some(value) = get(key) {
            tokens.insert(value.to_owned());
        }
    }
    let board_image = (kind == "ImageBoard")
        .then(|| get("image").filter(|image| !image.is_empty()))
        .flatten();
    let board_states = (kind == "ImageBoardButton")
        .then(|| get("autoLoadImageBoard").filter(|name| !name.is_empty()))
        .flatten();
    let adapt_board = if matches!(kind, "ImageBoard" | "ImageBoardButton") {
        if (board_image.is_some() || board_states.is_some())
            && !matches!(get("textureOp"), None | Some("modulate"))
        {
            return Err("Unsupported ImageBoard texture operation".into());
        }
        if let Some(image) = board_image {
            tokens.insert(image.into());
        }
        m.remove("adaptBoard");
        Some(boolean(a, "adaptWindowSize")?)
    } else {
        None
    };
    for frame in frames
        .iter()
        .chain([&backing, &caption, &leg])
        .chain(combo_frames.iter())
        .flatten()
    {
        tokens.insert(frame.texture.clone());
    }
    let ImageSources {
        aliases,
        slot_tokens,
    } = ImageSources::take(m);
    tokens.extend(slot_tokens);
    for state in 0..5 {
        if let Some(token) = icon(a, state) {
            tokens.insert(token);
        }
    }
    let button_images = get("autoLoadImage").or(get("autoLoadNoDisable"));
    for auto in [button_images, board_states].into_iter().flatten() {
        let last_state = if kind == "BlinkButton" { 5 } else { 4 };
        for state in 1..=last_state {
            tokens.insert(image_state(auto, state));
        }
    }
    if kind == "ImageButton" {
        if let Some(dir) = get("arrowDir").filter(|dir| !dir.is_empty()) {
            tokens.insert(format!("common_icon_{dir}"));
        }
    }
    if let Some(stem) = get("autoMultiTexture").filter(|_| kind == "RiderCard") {
        for state in 1..=5 {
            tokens.insert(image_state(stem, state));
        }
    }
    if let Some(stem) = parsed.dialect.image_check.as_deref() {
        for state in 3..=5 {
            tokens.insert(image_state(stem, state));
        }
    }
    tokens.extend(aliases.keys().cloned());
    let mut images = BTreeMap::new();
    let mut sizes = BTreeMap::new();
    for token in tokens {
        let key = aliases
            .get(&token)
            .and_then(Option::as_deref)
            .unwrap_or(&token);
        if let Some(asset) = resources.assets.get(key).and_then(Option::as_ref) {
            images.insert(token.clone(), asset.id.clone());
            sizes.insert(token, asset.size.clone());
        }
    }
    // leftTopTex without a static texture uses the normal state bitmap.
    // Hover and press change the paint source while preserving the hit box.
    let normal = button_images
        .or(board_states)
        .map(|stem| image_state(stem, 1));
    // Some native callers keep the ImageButton::read extent. Custom widgets
    // such as TrackThumb set their own extent after loading the same states.
    let button_image_size = if kind == "ImageButton" && get("nativeImageButtonSize") == Some("true")
    {
        normal
            .as_deref()
            .and_then(|token| sizes.get(token))
            .cloned()
    } else {
        None
    };
    let texture = board_image
        .or_else(|| get("texture"))
        .or_else(|| normal.as_deref().filter(|_| get("leftTopTex").is_some()))
        .and_then(|token| sizes.get(token))
        .cloned();
    let is_character = crate::tree_animation::character_panel(kind);
    let override_image = LayoutImageOverride::take(m, is_character);
    let dimensions = override_image
        .as_ref()
        .map(|image| image.size)
        .or_else(|| texture.as_ref().map(ImageSize::layout));
    let fonts = compile_text_fonts(
        world,
        kind,
        a,
        parsed.dialect.themed_text_button,
        resources,
        m,
    )?;
    let overridden = override_image.is_some();
    let character = dimensions
        .filter(|_| is_character)
        .map(|dimensions| {
            let texture_fields = override_image
                .and_then(|image| image.character_texture)
                .unwrap_or_else(|| {
                    let image = texture.as_ref().expect("generated image dimensions");
                    std::array::from_fn(|axis| SourceField::read(&image.0[axis]))
                });
            widget_layout::character(a, dimensions, texture_fields)
        })
        .transpose()?
        .unwrap_or_default();
    let graduation = dimensions
        .filter(|_| kind == "Graduation")
        .map(|dimensions| widget_layout::graduation(a, dimensions))
        .transpose()?
        .unwrap_or_default();
    m.remove("character");
    m.remove("graduation");
    let button = [
        "Button",
        "TextButton",
        "ImageButton",
        "ImageBoardButton",
        "IconButton",
        "StateButton",
        "MenuButton",
        "TaskButton",
        "QuestButton",
        "StartButton",
        "BlinkButton",
        "TabButton",
        "MenuImageButton",
        "PlaneCheckButton",
        "GarageCard",
    ]
    .contains(&kind);
    m.remove("button");
    let enabled = get("enable") != Some("false");
    let hit = controls.hit_mask(kind, button, enabled, get("scrollType"));
    m.remove("hit");
    let widgets = CompiledWidgets {
        character: Some(character),
        graduation: Some(graduation),
        adapt_board,
        button: Some(button),
        hit: Some(hit),
    };
    for key in [
        "sourceBindings",
        "sourceHidden",
        "controlOwner",
        "pageActions",
    ] {
        m.remove(key);
    }
    let presentation = PresentationBindings {
        frames: FrameBindings {
            frame: frames[0].clone(),
            frames,
            backing,
            caption_bg: caption,
            leg,
            combo_frames,
            scroll_frames,
        },
        images: ImageBindings {
            images,
            image_sizes: sizes,
            image: (!overridden).then_some(texture),
            button_image_size,
        },
    };
    for field in PresentationField::ALL {
        if field.produced(&presentation) {
            m.remove(field.key());
        }
    }
    Ok(SourceInput::Compiled(Box::new(CompiledSource {
        node: parsed,
        attrs,
        metadata,
        presentation: Arc::new(presentation),
        panel,
        fonts,
        widgets,
    })))
}

#[cfg(test)]
mod tests;
