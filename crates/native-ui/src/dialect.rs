//! Template grammar and expansion shared by stages, dialogs and embedded widgets.
use super::classes::{layout_class, LayoutClass};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const MAX_INCLUDE_DEPTH: usize = 16;
const MAX_TEMPLATES: usize = 64;
const MAX_NODES: usize = 24_000;
const MAX_SOURCE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DialectSemantics {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_rect: Option<[f64; 4]>,
    #[serde(skip_serializing_if = "is_false")]
    pub automatic_choice_extent: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub themed_text_button: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_check: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub static_child: bool,
}
fn is_false(value: &bool) -> bool {
    !value
}
impl DialectSemantics {
    pub(crate) fn read(value: &Value) -> Result<Self, String> {
        if value.is_null() {
            return Ok(Self::default());
        }
        serde_json::from_value(value.clone()).map_err(|_| "Invalid UI dialect semantics".into())
    }
    fn is_empty(&self) -> bool {
        self.client_rect.is_none()
            && !self.automatic_choice_extent
            && !self.themed_text_button
            && self.image_check.is_none()
            && !self.static_child
    }
}

#[derive(Deserialize, PartialEq, Eq, Clone, Copy)]
enum LayoutProfile {
    #[serde(alias = "Classic")]
    Classic2009,
    #[serde(alias = "Standard")]
    Revolution2012,
    #[serde(alias = "Modern")]
    Monocoque,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
struct ButtonTheme {
    hover_fill: Option<String>,
    hover_outline: Option<String>,
    state_fill: Option<String>,
    state_outline: Option<String>,
}

impl ButtonTheme {
    /// Resolves an era-style packet and an explicit button theme onto the same
    /// brush table. Explicit values always win; era defaults fill the gaps.
    fn resolve(era: Option<&str>, explicit: &ButtonTheme) -> Self {
        let (hover_fill, hover_outline, state_fill, state_outline) = match era {
            Some("p1141" | "p1616") => (
                Some("white".to_owned()),
                Some("255 178 178 178".to_owned()),
                Some("white".to_owned()),
                Some("black".to_owned()),
            ),
            Some("p1243") => (None, Some("black".to_owned()), None, None),
            _ => (None, None, None, None),
        };
        Self {
            hover_fill: explicit.hover_fill.clone().or(hover_fill),
            hover_outline: explicit.hover_outline.clone().or(hover_outline),
            state_fill: explicit.state_fill.clone().or(state_fill),
            state_outline: explicit.state_outline.clone().or(state_outline),
        }
    }
}

#[derive(Deserialize)]
struct TemplateInput {
    dialect: LayoutProfile,
    #[serde(default)]
    era: Option<String>,
    #[serde(default, rename = "buttonTheme")]
    button_theme: ButtonTheme,
    root: Value,
    #[serde(default)]
    includes: BTreeMap<String, IncludedTemplate>,
    theme: Option<Value>,
}

#[derive(Deserialize)]
struct IncludedTemplate {
    path: String,
    tree: Value,
}

struct Expansion<'a> {
    input: &'a TemplateInput,
    missing: BTreeSet<String>,
    active: Vec<String>,
    remaining: usize,
}

fn attribute<'a>(attrs: &'a [Value], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|a| a["name"].as_str() == Some(key))
        .and_then(|a| a["value"].as_str())
}

fn apply_theme(
    kind: &str,
    authored: &mut Vec<Value>,
    theme: Option<&Value>,
    semantics: &mut DialectSemantics,
) {
    let Some(theme) = theme else { return };
    let Some(group) = theme["children"]
        .as_array()
        .and_then(|groups| groups.iter().find(|group| group["name"] == kind))
    else {
        return;
    };
    let default_frame = match kind {
        "CaptionWindow" => "DefaultCaptionWindow",
        "TextButton" => "DefaultStaticButton",
        _ => "",
    };
    let group_attrs = group["attributes"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    // TextButton selects its primary frame before reading its state table.
    let focus_frame = (kind == "TextButton"
        && (matches!(attribute(authored, "text"), Some("#sb(yes)" | "#sb(ok)"))
            || attribute(authored, "name").is_some_and(|name| {
                name.eq_ignore_ascii_case("ok") || name.eq_ignore_ascii_case("okbutton")
            })))
    .then(|| attribute(group_attrs, "focusButtonFrame"))
    .flatten()
    .filter(|name| !name.is_empty());
    if let Some(frame) = focus_frame {
        authored.retain(|entry| entry["name"] != "frame");
        authored.push(json!({"name":"frame","value":frame}));
    }
    let frame = attribute(authored, "frame").unwrap_or(default_frame);
    let style = group["children"]
        .as_array()
        .and_then(|frames| frames.iter().find(|style| style["name"] == frame));
    let mut defaults = BTreeMap::new();
    if kind == "CaptionWindow" {
        defaults.insert("dialogCaptionPosOffset", "0 0");
    }
    if kind == "TextButton" {
        semantics.themed_text_button = true;
    }
    for style in [Some(group), style].into_iter().flatten() {
        for entry in style["attributes"].as_array().into_iter().flatten() {
            let Some(name) = entry["name"].as_str() else {
                continue;
            };
            let Some(value) = entry["value"].as_str() else {
                continue;
            };
            defaults.insert(
                match name {
                    "captionTextRender" => "textRender",
                    "defaultTextColor" => "textColor",
                    "defaultTextColor2" => "textColor2",
                    _ => name,
                },
                value,
            );
        }
    }
    let additions = defaults
        .into_iter()
        .filter(|(name, _)| attribute(authored, name).is_none())
        .map(|(name, value)| json!({"name":name,"value":value}))
        .collect::<Vec<_>>();
    authored.extend(additions);
}

impl Expansion<'_> {
    fn expand(&mut self, node: &Value) -> Result<Value, String> {
        self.remaining = self
            .remaining
            .checked_sub(1)
            .ok_or("UI template node budget")?;
        let kind = node["name"]
            .as_str()
            .ok_or("Missing UI template node type")?;
        let attrs = node["attributes"]
            .as_array()
            .ok_or("Missing UI template attributes")?;
        let children = node["children"]
            .as_array()
            .ok_or("Missing UI template children")?;
        if kind == "XmlFile" {
            if self.input.dialect != LayoutProfile::Monocoque
                || attrs.len() != 1
                || !children.is_empty()
            {
                return Err("Unsupported XmlFile form".into());
            }
            let file = attribute(attrs, "file")
                .filter(|file| {
                    !file.is_empty()
                        && file.len() <= 128
                        && file
                            .chars()
                            .all(|c| c.is_alphanumeric() || "_-@".contains(c))
                })
                .ok_or("Invalid XmlFile name")?;
            if self.active.len() >= MAX_INCLUDE_DEPTH {
                return Err("UI XmlFile depth limit".into());
            }
            let Some(included) = self.input.includes.get(file) else {
                self.missing.insert(file.into());
                if self.input.includes.len() + self.missing.len() > MAX_TEMPLATES {
                    return Err("UI XmlFile template budget".into());
                }
                return Ok(Value::Null);
            };
            let identity = included.path.to_lowercase();
            if self.active.contains(&identity) {
                return Err(format!("UI XmlFile cycle: {file}"));
            }
            self.active.push(identity);
            let expanded = self.expand(&included.tree);
            self.active.pop();
            return expanded;
        }
        let standard = self.input.dialect == LayoutProfile::Revolution2012;
        // CaptionWindow uses the window client rectangle with the caption
        // skin even when the template leaves the frame name implicit.
        let framed = attribute(attrs, "clientRect").is_some()
            && (attribute(attrs, "frame").is_some() || standard && kind == "CaptionWindow");
        let grid = layout_class(kind) == LayoutClass::Grid;
        // In the Standard profile, Label and Container (the template root kind)
        // inherit the Window client-rectangle behavior before reading their
        // own text and sizing fields.
        let framed_window_child = standard
            && matches!(
                kind,
                "Label" | "Container" | "ToolTipWindow" | "CaptionWindow"
            );
        if framed && !grid && kind != "Window" && !framed_window_child {
            return Err(format!("framed clientRect is not supported for {kind}"));
        }
        let mut semantics = DialectSemantics::read(&node["dialect"])?;
        if framed {
            semantics.client_rect = Some(
                crate::tree::parse_numbers(attribute(attrs, "clientRect").unwrap())?
                    .try_into()
                    .map_err(|_| "Invalid framed UI client rectangle")?,
            );
        }
        let mut attributes = attrs
            .iter()
            .filter(|entry| !framed || entry["name"] != "clientRect")
            .filter(|entry| {
                if self.input.dialect != LayoutProfile::Monocoque {
                    return true;
                }
                match entry["name"].as_str() {
                    // A grid reads its counts and margins without consuming
                    // the older alignStyle attribute.
                    Some("alignStyle") => !grid,
                    // A plain Window leaves the caption to a dedicated
                    // CaptionWindow.
                    Some("caption") => kind != "Window",
                    _ => true,
                }
            })
            .map(|entry| {
                let mut entry = entry.clone();
                let name = match entry["name"].as_str() {
                    Some("clientRect") => "windowRect",
                    Some("defaultValue") => "defaultVal",
                    Some("leftTopTex") if self.input.dialect == LayoutProfile::Monocoque => {
                        // A four-field leftTopTex value encodes the texture
                        // size in its trailing coordinates, so the authored
                        // origin resets to 0 0.
                        let fields = entry["value"]
                            .as_str()
                            .unwrap_or_default()
                            .split_whitespace()
                            .take(5)
                            .collect::<Vec<_>>();
                        if fields.len() == 4
                            && fields
                                .iter()
                                .all(|field| field.parse::<f32>().is_ok_and(f32::is_finite))
                        {
                            entry["value"] = "0 0".into();
                        }
                        return entry;
                    }
                    // A ComboBox reads its fixed drop-down extent from
                    // comboListLength.
                    Some("comboListLength") if kind == "ComboBox" => "listLength",
                    _ => return entry,
                };
                entry["name"] = name.into();
                entry
            })
            .collect::<Vec<_>>();
        // Automatic combo sizing clears the fixed extent; the drop-down then
        // grows as list rows are added.
        if self.input.dialect == LayoutProfile::Monocoque
            && kind == "ComboBox"
            && attribute(&attributes, "autoComboListSizing") == Some("true")
        {
            attributes.retain(|entry| entry["name"] != "listLength");
            semantics.automatic_choice_extent = true;
        }
        apply_theme(
            kind,
            &mut attributes,
            self.input.theme.as_ref(),
            &mut semantics,
        );
        if kind == "TextButton" {
            // Theme flags add a hover brush beneath authored attributes while
            // retaining the four-state palette.
            let render = attribute(&attributes, "altTextRender").filter(|s| !s.is_empty());
            if let (Some(outline), Some(render)) =
                (self.input.button_theme.hover_outline.as_deref(), render)
            {
                let fill = self.input.button_theme.hover_fill.as_deref();
                let hover = [
                    ("overTextRender", Some(render)),
                    (
                        "overTextColor",
                        attribute(&attributes, "altTextColor").or(fill),
                    ),
                    (
                        "overTextColor2",
                        attribute(&attributes, "altTextColor2").or(Some(outline)),
                    ),
                ];
                let additions = hover
                    .into_iter()
                    .filter(|(key, _)| attribute(&attributes, key).is_none())
                    .filter_map(|(name, value)| {
                        value.map(|value| json!({"name":name,"value":value}))
                    })
                    .collect::<Vec<_>>();
                attributes.extend(additions);
                semantics.themed_text_button = true;
            }
        }
        if kind == "StateButton"
            && attribute(&attributes, "stateText").is_some()
            && self.input.button_theme.state_fill.is_some()
            && self.input.button_theme.state_outline.is_some()
        {
            // StateButton supplies a single text brush for all icon states when
            // the active theme declares both state colors.
            for (name, value) in [
                (
                    "textColor",
                    self.input.button_theme.state_fill.as_deref().unwrap(),
                ),
                (
                    "textColor2",
                    self.input.button_theme.state_outline.as_deref().unwrap(),
                ),
            ] {
                if attribute(&attributes, name).is_none() {
                    attributes.push(json!({"name":name,"value":value}));
                }
            }
        }
        if self.input.dialect == LayoutProfile::Monocoque && kind == "ImageButton" {
            // ImageButton inherits the TextButton state reader.
            semantics.themed_text_button = true;
            // useOrgImageRect defaults to true; an explicit template attribute
            // overrides it.
            if attribute(&attributes, "useOrgImageRect").is_none() {
                attributes.push(json!({"name":"useOrgImageRect","value":"true"}));
            }
        }
        let output_kind = if kind == "ImageCheckButton" {
            // ImageCheckButton expands autoImage into ordinary and checked
            // textures; classic and explicitly image-bound variants are
            // rejected before the five-state reader resolves appearance.
            if self.input.dialect == LayoutProfile::Classic2009
                || attribute(&attributes, "imageAlign").is_some()
                || attribute(&attributes, "imagePos").is_some()
                || attribute(&attributes, "texture").is_some()
                || attribute(&attributes, "selectedTexture").is_some()
            {
                return Err("Unsupported ImageCheckButton image binding".into());
            }
            let auto = attribute(&attributes, "autoImage")
                .filter(|stem| !stem.is_empty())
                .ok_or("ImageCheckButton missing autoImage")?;
            let ordinary = super::tree_source::image_state(auto, 1);
            let checked = super::tree_source::image_state(auto, 2);
            let modern = (self.input.dialect == LayoutProfile::Monocoque).then(|| auto.to_owned());
            attributes.retain(|entry| entry["name"].as_str() != Some("autoImage"));
            attributes.push(json!({"name":"texture","value":ordinary}));
            attributes.push(json!({"name":"selectedTexture","value":checked}));
            semantics.image_check = modern;
            if attribute(&attributes, "frame").is_none() {
                attributes.push(json!({"name":"frame","value":"NoFrame"}));
            }
            if attribute(&attributes, "textRender").is_none() {
                if let Some(render) = attribute(&attributes, "uncheckedTextRender")
                    .or_else(|| attribute(&attributes, "checkedTextRender"))
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                {
                    attributes.push(json!({"name":"textRender","value":render}));
                }
            }
            "PlaneCheckButton"
        } else {
            kind
        };
        let mut expanded_children = Vec::with_capacity(children.len());
        for child in children {
            let mut expanded = self.expand(child)?;
            // Grid and tab controls materialize the children of Skip as static
            // children rather than as arranged items.
            if (grid || kind == "TabControl") && expanded["name"] == "Skip" {
                let static_children = expanded["children"].as_array_mut().unwrap();
                for mut child in static_children.drain(..).filter(|child| !child.is_null()) {
                    let mut child_semantics = DialectSemantics::read(&child["dialect"])?;
                    child_semantics.static_child = true;
                    child["dialect"] =
                        serde_json::to_value(child_semantics).map_err(|error| error.to_string())?;
                    expanded_children.push(child);
                }
            } else {
                expanded_children.push(expanded);
            }
        }
        let mut out = node
            .as_object()
            .ok_or("Invalid UI template node")?
            .iter()
            .filter(|(key, _)| !matches!(key.as_str(), "attributes" | "children" | "dialect"))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect::<serde_json::Map<_, _>>();
        out.insert("attributes".into(), attributes.into());
        if !semantics.is_empty() {
            out.insert(
                "dialect".into(),
                serde_json::to_value(semantics).map_err(|error| error.to_string())?,
            );
        }
        out.insert("children".into(), expanded_children.into());
        if output_kind != kind {
            out.insert("name".into(), output_kind.into());
        }
        Ok(out.into())
    }
}

pub fn template(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err("UI template source budget".into());
    }
    let mut input: TemplateInput =
        serde_json::from_slice(bytes).map_err(|_| "Invalid UI template packet")?;
    input.button_theme = ButtonTheme::resolve(input.era.as_deref(), &input.button_theme);
    if input.includes.len() > MAX_TEMPLATES {
        return Err("UI XmlFile template budget".into());
    }
    if input.theme.as_ref().is_some_and(|theme| {
        input.dialect != LayoutProfile::Monocoque
            || theme["name"] != "ThemeSwitch"
            || !theme["children"].is_array()
    }) {
        return Err("Invalid UI ThemeSwitch".into());
    }
    let mut expansion = Expansion {
        input: &input,
        missing: BTreeSet::new(),
        active: Vec::new(),
        remaining: MAX_NODES,
    };
    let tree = expansion.expand(&input.root)?;
    Ok(if expansion.missing.is_empty() {
        json!({"tree":tree})
    } else {
        json!({"missing":expansion.missing})
    })
}

pub fn stage_profile(bytes: &[u8]) -> Result<Value, String> {
    let width: u32 =
        serde_json::from_slice(bytes).map_err(|_| "Invalid layout profile stage width")?;
    // The configured logical width selects stage_<width>; each admitted
    // stage declares its content height.
    let height = match width {
        1400 => 1050,
        1600 => 900,
        1920 => 1080,
        _ => return Err(format!("Unsupported layout profile stage width: {width}")),
    };
    Ok(json!({"width":width,"height":height,"template":format!("stage_{width}")}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(kind: &str, attributes: &[(&str, &str)], children: Vec<Value>) -> Value {
        let attrs = attributes
            .iter()
            .map(|(name, value)| json!({"name":name,"value":value}))
            .collect::<Vec<_>>();
        json!({"name":kind,"attributes":attrs,"children":children})
    }

    fn include(name: &str) -> Value {
        node("XmlFile", &[("file", name)], vec![])
    }

    #[test]
    fn text_buttons_compile_hover_brushes_from_theme_flags() {
        let root = node(
            "Container",
            &[],
            vec![
                node(
                    "TextButton",
                    &[("text", "#sb(cancel)"), ("altTextRender", "outline")],
                    vec![],
                ),
                node(
                    "TextButton",
                    &[("altTextRender", "outline"), ("altTextColor", "red")],
                    vec![],
                ),
                node("TextButton", &[("text", "#sb(ok)")], vec![]),
            ],
        );
        for (name, theme, fill, outline) in [
            ("unstyled", None, None, None),
            (
                "light",
                Some(json!({"hoverFill":"white","hoverOutline":"255 178 178 178"})),
                Some("white"),
                Some("255 178 178 178"),
            ),
            (
                "dark",
                Some(json!({"hoverOutline":"black"})),
                None,
                Some("black"),
            ),
            (
                "light-alias",
                Some(json!({"hoverFill":"white","hoverOutline":"255 178 178 178"})),
                Some("white"),
                Some("255 178 178 178"),
            ),
            ("plain-a", None, None, None),
            ("plain-b", None, None, None),
        ] {
            let mut input = json!({"dialect":"Standard","root":root});
            if let Some(theme) = theme {
                input["buttonTheme"] = theme;
            }
            let out = compile(input).unwrap();
            let children = out["tree"]["children"].as_array().unwrap();
            let cancel = children[0]["attributes"].as_array().unwrap();
            let override_fill = children[1]["attributes"].as_array().unwrap();
            let alternate = outline.is_some();
            assert_eq!(
                children[0]["dialect"]["themedTextButton"].as_bool(),
                alternate.then_some(true)
            );
            assert_eq!(
                attribute(cancel, "overTextRender"),
                alternate.then_some("outline")
            );
            assert_eq!(attribute(cancel, "overTextColor"), fill);
            assert_eq!(attribute(cancel, "overTextColor2"), outline);
            assert_eq!(
                attribute(override_fill, "overTextColor"),
                alternate.then_some("red")
            );
            assert_eq!(attribute(cancel, "clickedTextRender"), None);
            assert!(
                children[2]["dialect"]["themedTextButton"].is_null(),
                "{name}"
            );
        }
    }

    #[test]
    fn state_button_supplies_native_text_brush_and_preserves_authored_colors() {
        let factory = [
            ("name", "factory"),
            ("iconSet", "factory_link"),
            ("stateText", "#sb(gotoFactory)"),
            ("textRender", "outline"),
        ];
        let root = node(
            "Container",
            &[],
            vec![
                node("StateButton", &factory, vec![]),
                node(
                    "StateButton",
                    &[
                        ("stateText", "#sb(gotoFactory)"),
                        ("textColor", "yellow"),
                        ("textColor2", "red"),
                    ],
                    vec![],
                ),
                node("StateButton", &[("iconSet", "factory_link")], vec![]),
            ],
        );
        for (name, theme, fill, outline) in [
            ("unstyled", None, None, None),
            (
                "white",
                Some(json!({"stateFill":"white","stateOutline":"black"})),
                Some("white"),
                Some("black"),
            ),
            ("plain", None, None, None),
            (
                "white-alias",
                Some(json!({"stateFill":"white","stateOutline":"black"})),
                Some("white"),
                Some("black"),
            ),
        ] {
            let mut input = json!({"dialect":"Standard","root":root});
            if let Some(theme) = theme {
                input["buttonTheme"] = theme;
            }
            let out = compile(input).unwrap();
            let children = out["tree"]["children"].as_array().unwrap();
            let defaults = children[0]["attributes"].as_array().unwrap();
            let authored = children[1]["attributes"].as_array().unwrap();
            let icon = children[2]["attributes"].as_array().unwrap();
            assert_eq!(attribute(defaults, "textColor"), fill, "{name}");
            assert_eq!(attribute(defaults, "textColor2"), outline, "{name}");
            assert_eq!(attribute(defaults, "textRender"), Some("outline"));
            assert_eq!(attribute(authored, "textColor"), Some("yellow"));
            assert_eq!(attribute(authored, "textColor2"), Some("red"));
            assert_eq!(attribute(icon, "textColor"), None);
            assert_eq!(attribute(icon, "textColor2"), None);
        }
    }

    #[test]
    fn arrangement_readers_keep_static_skip_children_and_choice_templates_keep_skip() {
        let label = node("Label", &[("windowRect", "10 -20 30 0")], vec![]);
        let skip = node("Skip", &[], vec![label.clone()]);
        for kind in [
            "GridSelector",
            "GridSelectorEx",
            "GridSelectorDivLoad",
            "TabControl",
            "ComboBox",
        ] {
            let root = node(kind, &[], vec![skip.clone()]);
            let out = compile(json!({"dialect":"Standard","root":root})).unwrap();
            let child = &out["tree"]["children"][0];
            if kind == "ComboBox" {
                assert_eq!(child, &skip);
            } else {
                assert_eq!(child["name"], "Label");
                assert_eq!(child["dialect"]["staticChild"], true);
            }
        }
    }

    fn compile(packet: Value) -> Result<Value, String> {
        template(&serde_json::to_vec(&packet).unwrap())
    }

    #[test]
    fn modern_image_button_keeps_authored_image_rect_override() {
        let root = node(
            "Container",
            &[],
            vec![
                node("ImageButton", &[], vec![]),
                node("ImageButton", &[("useOrgImageRect", "false")], vec![]),
            ],
        );
        let out = compile(json!({"dialect":"Modern","root":root})).unwrap();
        for (index, expected) in ["true", "false"].into_iter().enumerate() {
            let attrs = out["tree"]["children"][index]["attributes"]
                .as_array()
                .unwrap();
            assert_eq!(attribute(attrs, "useOrgImageRect"), Some(expected));
            assert_eq!(
                out["tree"]["children"][index]["dialect"]["themedTextButton"],
                true
            );
        }
    }

    #[test]
    fn modern_plain_window_does_not_consume_caption() {
        let root = node(
            "Window",
            &[("caption", "#sb(unused)"), ("text", "Explicit text")],
            vec![
                node("CaptionWindow", &[("caption", "#sb(title)")], vec![]),
                node("Label", &[("text", "#sb(label)")], vec![]),
            ],
        );
        let out = compile(json!({"dialect":"Modern","root":root})).unwrap();
        let tree = &out["tree"];
        let attrs = tree["attributes"].as_array().unwrap();
        assert_eq!(attribute(attrs, "caption"), None);
        assert_eq!(attribute(attrs, "text"), Some("Explicit text"));
        assert_eq!(tree["children"], root["children"]);
    }

    #[test]
    fn modern_texture_extent_with_trailing_coordinates_resets_the_origin() {
        for (input, expected) in [
            ("4 5", "4 5"),
            ("4 5 289 77", "0 0"),
            ("4 5 289", "4 5 289"),
        ] {
            let root = node("Panel", &[("leftTopTex", input)], vec![]);
            let modern = compile(json!({"dialect":"Modern","root":root})).unwrap();
            let attrs = modern["tree"]["attributes"].as_array().unwrap();
            assert_eq!(attribute(attrs, "leftTopTex"), Some(expected));
            let classic = compile(json!({"dialect":"Classic","root":root})).unwrap();
            assert_eq!(classic["tree"], root);
        }
    }

    #[test]
    fn modern_stage_profile_uses_the_configured_width() {
        assert_eq!(
            stage_profile(b"1400").unwrap(),
            json!({"width":1400,"height":1050,"template":"stage_1400"})
        );
        assert_eq!(stage_profile(b"1600").unwrap()["template"], "stage_1600");
        assert_eq!(stage_profile(b"1920").unwrap()["height"], 1080);
        assert!(stage_profile(b"1601").is_err());
    }

    #[test]
    fn all_profiles_keep_the_authored_client_rectangle_behavior() {
        let root = node(
            "Window",
            &[
                ("frame", "CaptionDialog"),
                ("clientRect", "2 3 44 55"),
                ("defaultValue", "1"),
            ],
            vec![],
        );
        for dialect in ["Classic", "Standard", "Modern"] {
            let out = compile(json!({"dialect":dialect,"root":root})).unwrap();
            assert_eq!(
                out["tree"]["dialect"]["clientRect"],
                json!([2., 3., 44., 55.])
            );
            let attrs = out["tree"]["attributes"].as_array().unwrap();
            assert_eq!(attribute(attrs, "nativeClientRect"), None);
            assert_eq!(attribute(attrs, "defaultVal"), Some("1"));
        }
    }

    #[test]
    fn standard_framed_label_uses_the_window_client_rectangle() {
        let root = node(
            "Label",
            &[("clientRect", "5 -19 130 1"), ("frame", "TabSelectorVert")],
            vec![],
        );
        let out = compile(json!({"dialect":"Standard","root":root})).unwrap();
        let attrs = out["tree"]["attributes"].as_array().unwrap();
        assert_eq!(
            out["tree"]["dialect"]["clientRect"],
            json!([5.0, -19.0, 130.0, 1.0])
        );
        assert_eq!(attribute(attrs, "windowRect"), None);
    }

    #[test]
    fn standard_framed_container_keeps_the_authored_client_rectangle() {
        let root = node(
            "Container",
            &[("clientRect", "0 0 201 28"), ("frame", "Plane")],
            vec![],
        );
        let out = compile(json!({"dialect":"Standard","root":root})).unwrap();
        assert_eq!(
            out["tree"]["dialect"]["clientRect"],
            json!([0.0, 0.0, 201.0, 28.0])
        );
    }

    #[test]
    fn standard_caption_keeps_client_rectangle_with_implicit_skin() {
        let root = node("CaptionWindow", &[("clientRect", "0 0 510 260")], vec![]);
        let out = compile(json!({"dialect":"Standard","root":root})).unwrap();
        let attrs = out["tree"]["attributes"].as_array().unwrap();
        assert_eq!(
            out["tree"]["dialect"]["clientRect"],
            json!([0.0, 0.0, 510.0, 260.0])
        );
        assert_eq!(attribute(attrs, "windowRect"), None);
    }

    #[test]
    fn standard_image_check_uses_the_authored_binary_state_textures() {
        let root = node(
            "ImageCheckButton",
            &[
                ("name", "S2"),
                ("autoImage", "S2_@zz"),
                ("windowSize", "146 28"),
            ],
            vec![],
        );
        let result = compile(json!({"dialect":"Standard","root":root})).unwrap();
        let result_node = &result["tree"];
        let attrs = result_node["attributes"].as_array().unwrap();
        assert_eq!(result_node["name"], "PlaneCheckButton");
        assert_eq!(attribute(attrs, "windowSize"), Some("146 28"));
        assert_eq!(attribute(attrs, "texture"), Some("S2_1@zz"));
        assert_eq!(attribute(attrs, "selectedTexture"), Some("S2_2@zz"));
        assert_eq!(attribute(attrs, "frame"), Some("NoFrame"));
        assert_eq!(attribute(attrs, "autoImage"), None);
        let modern = compile(json!({"dialect":"Modern","root":root})).unwrap();
        let attrs = modern["tree"]["attributes"].as_array().unwrap();
        assert_eq!(modern["tree"]["name"], "PlaneCheckButton");
        assert_eq!(modern["tree"]["dialect"]["imageCheck"], "S2_@zz");
        assert_eq!(attribute(attrs, "texture"), Some("S2_1@zz"));
        assert_eq!(attribute(attrs, "selectedTexture"), Some("S2_2@zz"));
        let styled = node(
            "ImageCheckButton",
            &[
                ("name", "slot_0"),
                ("autoImage", "btn_radio_"),
                ("windowRect", "0 0 96 26"),
                ("textPos", "25 -3"),
                ("checkedTextRender", "bold14"),
                ("uncheckedTextRender", "bold14"),
            ],
            vec![],
        );
        let compiled_styled = compile(json!({"dialect":"Modern","root":styled})).unwrap();
        let styled_attrs = compiled_styled["tree"]["attributes"].as_array().unwrap();
        assert_eq!(attribute(styled_attrs, "textRender"), Some("bold14"));
        assert!(compile(json!({"dialect":"Classic","root":root})).is_err());
    }

    #[test]
    fn standard_combo_box_preserves_the_authored_list_options() {
        let root = node(
            "ComboBox",
            &[
                ("comboListLength", "145"),
                ("comboListUp", "true"),
                ("autoComboListSizing", "false"),
            ],
            vec![],
        );
        let out = compile(json!({"dialect":"Standard","root":root})).unwrap();
        let control = &out["tree"];
        let attrs = control["attributes"].as_array().unwrap();
        assert_eq!(control["name"], "ComboBox");
        assert_eq!(attribute(attrs, "listLength"), Some("145"));
        assert_eq!(attribute(attrs, "comboListUp"), Some("true"));
        assert_eq!(attribute(attrs, "autoComboListSizing"), Some("false"));
    }

    #[test]
    fn modern_auto_combo_clears_the_fixed_extent() {
        let root = node(
            "ComboBox",
            &[("comboListLength", "10"), ("autoComboListSizing", "true")],
            vec![],
        );
        let out = compile(json!({"dialect":"Modern","root":root})).unwrap();
        let attrs = out["tree"]["attributes"].as_array().unwrap();
        assert_eq!(attribute(attrs, "listLength"), None);
        assert_eq!(out["tree"]["dialect"]["automaticChoiceExtent"], true);
    }

    #[test]
    fn paged_selector_keeps_the_authored_grid_fields() {
        let root = node(
            "GridSelectorDivLoad",
            &[
                ("alignSize", "9"),
                ("maxLine", "1"),
                ("alignMargin", "7 0"),
                ("clientMargin", "6 2 6 0"),
                ("linePaging", "true"),
            ],
            vec![],
        );
        for dialect in ["Standard", "Modern"] {
            let out = compile(json!({"dialect":dialect,"root":root})).unwrap();
            assert_eq!(out["tree"]["name"], "GridSelectorDivLoad");
            assert_eq!(out["tree"]["attributes"], root["attributes"]);
        }
    }

    #[test]
    fn modern_grid_columns_follow_align_size_with_older_style_present() {
        let root = node(
            "GridSelector",
            &[
                ("alignStyle", "vertical"),
                ("alignSize", "4"),
                ("maxLine", "3"),
            ],
            vec![],
        );
        let modern = compile(json!({"dialect":"Modern","root":root})).unwrap();
        let attrs = modern["tree"]["attributes"].as_array().unwrap();
        assert_eq!(attribute(attrs, "alignStyle"), None);
        assert_eq!(attribute(attrs, "alignSize"), Some("4"));
        assert_eq!(attribute(attrs, "maxLine"), Some("3"));
        let classic = compile(json!({"dialect":"Standard","root":root})).unwrap();
        assert_eq!(classic["tree"], root);
    }

    #[test]
    fn modern_includes_request_only_missing_files_and_clone_shared_subtrees() {
        let child = node("Label", &[("name", "name")], vec![]);
        let root = node("Container", &[], vec![include("part"), include("part")]);
        let mut input = json!({"dialect":"Modern","root":root});
        assert_eq!(compile(input.clone()).unwrap(), json!({"missing":["part"]}));
        input["includes"] = json!({"part":{"path":"stage_/common/part.bml","tree":child}});
        let out = compile(input).unwrap();
        assert_eq!(out["tree"]["children"], json!([child, child]));
    }

    #[test]
    fn modern_theme_applies_group_and_frame_defaults_below_authored_attributes() {
        let theme = node(
            "ThemeSwitch",
            &[],
            vec![node(
                "CaptionWindow",
                &[
                    ("captionTextRender", "default"),
                    ("captionColor2", "255 27 60 113"),
                ],
                vec![node(
                    "FlagCaptionDialog",
                    &[
                        ("textRender", "bold20"),
                        ("dialogCaptionPosOffset", "-176 0"),
                    ],
                    vec![],
                )],
            )],
        );
        let root = node(
            "CaptionWindow",
            &[("frame", "FlagCaptionDialog"), ("captionColor2", "red")],
            vec![],
        );
        let out = compile(json!({"dialect":"Modern","root":root,"theme":theme})).unwrap();
        let attrs = out["tree"]["attributes"].as_array().unwrap();
        assert_eq!(attribute(attrs, "captionColor2"), Some("red"));
        assert_eq!(attribute(attrs, "textRender"), Some("bold20"));
        assert_eq!(attribute(attrs, "dialogCaptionPosOffset"), Some("-176 0"));
    }

    #[test]
    fn confirm_text_selects_focused_frame_before_resolving_the_four_states() {
        let theme = node(
            "ThemeSwitch",
            &[],
            vec![node(
                "TextButton",
                &[("focusButtonFrame", "DefaultFocusedButton")],
                vec![
                    node(
                        "DefaultFocusedButton",
                        &[
                            ("overTextRender", "bold"),
                            ("overTextColor2", "255 3 139 237"),
                        ],
                        vec![],
                    ),
                    node(
                        "DefaultStaticButton",
                        &[("overTextRender", "outline")],
                        vec![],
                    ),
                ],
            )],
        );
        for (label, name, frame, font) in [
            ("#sb(yes)", "accept", "DefaultFocusedButton", "bold"),
            ("#sb(cancel)", "okButton", "DefaultFocusedButton", "bold"),
            ("#sb(cancel)", "cancel", "DefaultStaticButton", "outline"),
        ] {
            let root = node(
                "TextButton",
                &[
                    ("name", name),
                    ("frame", "DefaultStaticButton"),
                    ("text", label),
                    ("overTextColor", "white"),
                ],
                vec![],
            );
            let out = compile(json!({"dialect":"Modern","root":root,"theme":theme})).unwrap();
            let attrs = out["tree"]["attributes"].as_array().unwrap();
            assert_eq!(attribute(attrs, "frame"), Some(frame));
            assert_eq!(attribute(attrs, "overTextRender"), Some(font));
            assert_eq!(attribute(attrs, "overTextColor"), Some("white"));
        }
    }

    #[test]
    fn rejects_include_escape_cycle_by_canonical_path_and_depth_overflow() {
        let mut input = json!({"dialect":"Modern","root":include("../part")});
        assert!(compile(input.clone()).unwrap_err().contains("name"));
        input["root"] = include("part");
        input["includes"] = json!({
            "part":{"path":"stage_/common/part.bml","tree":include("alias")},
            "alias":{"path":"STAGE_/COMMON/part.bml","tree":include("part")}
        });
        assert!(compile(input).unwrap_err().contains("cycle"));

        let includes = (0..MAX_INCLUDE_DEPTH).map(|i| (
            format!("f{i}"), json!({"path":format!("stage_/common/f{i}.bml"), "tree":include(&format!("f{}", i + 1))})
        )).collect::<BTreeMap<_, _>>();
        assert!(
            compile(json!({"dialect":"Modern","root":include("f0"),"includes":includes}))
                .unwrap_err()
                .contains("depth")
        );
    }

    #[test]
    fn accepts_era_dialect_aliases() {
        let root = node("Window", &[("name", "ScreenUI")], vec![]);
        for label in ["Classic", "Classic2009", "Standard", "Revolution2012", "Modern", "Monocoque"] {
            let out = compile(json!({"dialect": label, "root": root})).unwrap();
            assert_eq!(out["tree"]["name"], "Window");
        }
    }

    #[test]
    fn era_and_button_theme_packets_produce_identical_button_paint() {
        let root = node(
            "Container",
            &[],
            vec![
                node(
                    "TextButton",
                    &[("text", "#sb(cancel)"), ("altTextRender", "outline")],
                    vec![],
                ),
                node(
                    "TextButton",
                    &[("altTextRender", "outline"), ("altTextColor", "red")],
                    vec![],
                ),
                node(
                    "StateButton",
                    &[
                        ("stateText", "#sb(gotoFactory)"),
                        ("textRender", "outline"),
                    ],
                    vec![],
                ),
            ],
        );
        for (era, theme) in [
            (
                "p1141",
                json!({"hoverFill":"white","hoverOutline":"255 178 178 178","stateFill":"white","stateOutline":"black"}),
            ),
            (
                "p1616",
                json!({"hoverFill":"white","hoverOutline":"255 178 178 178","stateFill":"white","stateOutline":"black"}),
            ),
            ("p1243", json!({"hoverOutline":"black"})),
            ("p872", json!({})),
            ("p2626", json!({})),
            ("p3563", json!({})),
        ] {
            for dialect in ["Revolution2012", "Standard"] {
                let from_era =
                    compile(json!({"dialect": dialect, "era": era, "root": root})).unwrap();
                let from_theme =
                    compile(json!({"dialect": dialect, "buttonTheme": theme, "root": root}))
                        .unwrap();
                assert_eq!(from_era, from_theme, "{dialect}/{era}");
            }
        }
    }

    #[test]
    fn canonical_era_dialect_labels_keep_legacy_aliases_and_reject_unknowns() {
        let root = node("Window", &[("name", "ScreenUI")], vec![]);
        for (canonical, alias) in [
            ("Classic2009", "Classic"),
            ("Revolution2012", "Standard"),
            ("Monocoque", "Modern"),
        ] {
            assert_eq!(
                compile(json!({"dialect": canonical, "root": root})).unwrap(),
                compile(json!({"dialect": alias, "root": root})).unwrap(),
                "{canonical}"
            );
        }
        assert!(compile(json!({"dialect": "Unknown", "root": root})).is_err());
    }
}
