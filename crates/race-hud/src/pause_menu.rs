//! Authored ordinary race pause controls, shared by native HUD and Web NativeUI.

use openkart_native_ui::host_tree::{find_xml_mut, set_xml_attr, xml_attr};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) const CLOSE_NAME: &str = "cancelButton";

pub(crate) fn text_field(name: &str, modern: bool) -> Option<&'static str> {
    match name {
        "pauseCaption" => Some("caption"),
        "pauseRetry" | "pauseLeave" => Some(if modern { "text" } else { "stateText" }),
        _ => None,
    }
}

pub(crate) fn locale<'a>(region: &'a str, pack_region: &'a str) -> &'a str {
    match region {
        "zz" => pack_region,
        "en" => "us",
        region => region,
    }
}

pub(crate) fn string_bag_text<'a>(
    bag: &'a Value,
    reference: &str,
    locale: &str,
) -> Option<&'a str> {
    let key = reference.strip_prefix("#sb(")?.strip_suffix(')')?;
    let entry = bag["children"]
        .as_array()?
        .iter()
        .find(|row| xml_attr(row, "n") == Some(key))?;
    let value = entry["children"]
        .as_array()?
        .iter()
        .find(|row| xml_attr(row, "c") == Some(locale))?;
    xml_attr(value, "v")
}

fn caption_mut(popup: &mut Value) -> Option<&mut Value> {
    popup["children"]
        .as_array_mut()?
        .iter_mut()
        .find(|node| node["name"] == "CaptionWindow")
}

fn label_control(control: &mut Value, fallback: &str) {
    if xml_attr(control, "ariaLabel").is_none() {
        let label = xml_attr(control, "altText").unwrap_or(fallback).to_owned();
        set_xml_attr(control, "ariaLabel", &label);
    }
}

fn normalize_buttons(node: &mut Value, modern: bool, bitmap_baked_labels: bool) {
    if node["name"] == "StateButton" {
        let field = if modern { "text" } else { "stateText" };
        if let Some((name, label, bitmap)) = match xml_attr(node, field) {
            Some("#sb(retry)") => Some(("pauseRetry", "#sb(retry)", "btn_singleAgain@zz")),
            Some("#sb(goToMenu)") => Some(("pauseLeave", "#sb(goToMenu)", "btn_menu@zz")),
            _ => None,
        } {
            set_xml_attr(node, "name", name);
            label_control(node, label);
            if modern && bitmap_baked_labels && xml_attr(node, "iconSet") == Some(bitmap) {
                set_xml_attr(node, field, "");
            }
        }
    }
    for child in node["children"].as_array_mut().into_iter().flatten() {
        normalize_buttons(child, modern, bitmap_baked_labels);
    }
}

/// Normalize the selected pause popup. The bitmap fact comes from the
/// selected resource edition and locale, independent of the UI dialect.
pub(crate) fn normalize(
    popup: &mut Value,
    modern: bool,
    bitmap_baked_labels: bool,
    template_path: &str,
) -> Vec<String> {
    set_xml_attr(popup, "name", "pause");
    set_xml_attr(popup, "visible", "false");
    set_xml_attr(popup, "enable", "true");
    normalize_buttons(popup, modern, bitmap_baked_labels);

    let Some(caption) = caption_mut(popup) else {
        return Vec::new();
    };
    set_xml_attr(caption, "name", "pauseCaption");
    if !modern && xml_attr(caption, "windowRect") == Some("310 210 489 344") {
        set_xml_attr(caption, "windowRect", "0 0 179 134");
        set_xml_attr(caption, "align", "center");
        set_xml_attr(caption, "adjust", "0 -23");
    }
    if let Some(close) = find_xml_mut(caption, CLOSE_NAME) {
        label_control(close, "#sb(close)");
        return Vec::new();
    }
    if xml_attr(caption, "setCloseButton") != Some(CLOSE_NAME) {
        return Vec::new();
    }
    let preset = match xml_attr(caption, "frame") {
        Some("CaptionDialog") => "dialogCloseButton",
        Some("BigCaptionDialog" | "FlagCaptionDialog") => "dialogLargeCloseButton",
        _ => "defaultCloseButton",
    };
    let common = "stage_/common";
    let folder = template_path
        .rsplit_once('/')
        .map_or(common, |(folder, _)| folder);
    let mut candidates = vec![format!("{folder}/{CLOSE_NAME}.bml")];
    if folder != common {
        candidates.push(format!("{common}/{CLOSE_NAME}.bml"));
    }
    candidates.push(format!("{common}/{preset}.bml"));
    candidates
}

pub(crate) fn attach_close(popup: &mut Value, mut close: Value) -> Result<(), String> {
    let caption = caption_mut(popup).ok_or("Missing pause caption")?;
    if find_xml_mut(caption, CLOSE_NAME).is_some() {
        return Ok(());
    }
    set_xml_attr(&mut close, "name", CLOSE_NAME);
    label_control(&mut close, "#sb(close)");
    caption["children"]
        .as_array_mut()
        .ok_or("Missing pause caption children")?
        .push(close);
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PauseMenuRequest {
    popup: Value,
    modern_layout: bool,
    template_path: String,
    #[serde(default)]
    bitmap_baked_labels: bool,
    close_button: Option<Value>,
    strings: Option<PauseStrings>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PauseStrings {
    region: String,
    pack_region: String,
    stage: Option<Value>,
    base: Option<Value>,
}

impl PauseStrings {
    fn bind(&self, node: &mut Value, modern: bool) {
        let name = xml_attr(node, "name").unwrap_or_default();
        let visual = text_field(name, modern);
        let locale = locale(&self.region, &self.pack_region);
        for field in visual.into_iter().chain(["ariaLabel"]) {
            if let Some(reference) = xml_attr(node, field).filter(|s| s.starts_with("#sb(")) {
                let text = self
                    .stage
                    .iter()
                    .chain(&self.base)
                    .find_map(|bag| string_bag_text(bag, reference, locale))
                    .map(str::to_owned);
                if let Some(text) = text {
                    set_xml_attr(node, field, &text);
                } else if Some(field) == visual {
                    set_xml_attr(node, field, "");
                }
            }
        }
        for child in node["children"].as_array_mut().into_iter().flatten() {
            self.bind(child, modern);
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PauseMenuPlan {
    popup: Value,
    close_candidates: Vec<String>,
}

/// Project parsed BinaryXml before retaining NativeUI nodes. With no strings
/// input the authored StringBag references are kept. When the caption
/// requests an external control, the host can load the first candidate and
/// resubmit the authored popup with that control.
pub fn normal_race_pause_menu_json(request: &str) -> Result<String, String> {
    let request: PauseMenuRequest = serde_json::from_str(request).map_err(|err| err.to_string())?;
    let mut popup = request.popup;
    let mut close_candidates = normalize(
        &mut popup,
        request.modern_layout,
        request.bitmap_baked_labels,
        &request.template_path,
    );
    if !close_candidates.is_empty() {
        if let Some(close) = request.close_button {
            attach_close(&mut popup, close)?;
            close_candidates.clear();
        }
    }
    if let Some(strings) = request.strings {
        strings.bind(&mut popup, request.modern_layout);
    }
    serde_json::to_string(&PauseMenuPlan {
        popup,
        close_candidates,
    })
    .map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(name: &str, attrs: &[(&str, &str)], children: Vec<Value>) -> Value {
        json!({
            "name": name,
            "attributes": attrs.iter().map(|(name, value)| json!({"name":name,"value":value})).collect::<Vec<_>>(),
            "children": children,
            "text": "",
        })
    }

    fn project(input: &Value) -> Value {
        serde_json::from_str(&normal_race_pause_menu_json(&input.to_string()).unwrap()).unwrap()
    }

    fn lookup<'a>(tree: &'a Value, name: &str, field: &str) -> Option<&'a str> {
        if xml_attr(tree, "name") == Some(name) {
            return xml_attr(tree, field);
        }
        tree["children"]
            .as_array()?
            .iter()
            .find_map(|child| lookup(child, name, field))
    }

    #[test]
    fn p2626_authored_text_and_close_are_kept_as_controls() {
        let popup = node(
            "Panel",
            &[],
            vec![node(
                "CaptionWindow",
                &[("caption", "#sb(menu)")],
                vec![
                    node(
                        "ImageButton",
                        &[("name", "cancelButton"), ("altText", "#sb(close)")],
                        vec![],
                    ),
                    node(
                        "StateButton",
                        &[("iconSet", "btn_singleAgain"), ("text", "#sb(retry)")],
                        vec![],
                    ),
                    node(
                        "StateButton",
                        &[("iconSet", "btn_menu"), ("text", "#sb(goToMenu)")],
                        vec![],
                    ),
                ],
            )],
        );
        let plan = project(&json!({
            "popup": popup, "modernLayout": true, "bitmapBakedLabels": false,
            "templatePath": "stage_/timeAttack/mq_window@cn.bml",
            "closeButton": node("ImageButton", &[("name", "unused")], vec![]),
        }));
        assert_eq!(plan["closeCandidates"], json!([]));
        let planned = &plan["popup"];
        assert_eq!(lookup(planned, "pauseRetry", "text"), Some("#sb(retry)"));
        assert_eq!(lookup(planned, "pauseLeave", "text"), Some("#sb(goToMenu)"));
        assert_eq!(
            lookup(planned, "cancelButton", "ariaLabel"),
            Some("#sb(close)")
        );
        assert_eq!(
            planned["children"][0]["children"].as_array().unwrap().len(),
            3
        );
    }

    #[test]
    fn p3563_only_matching_bitmaps_replace_visual_labels() {
        let popup = node(
            "Panel",
            &[],
            vec![node(
                "CaptionWindow",
                &[
                    ("caption", "#sb(menu)"),
                    ("frame", "CaptionDialog"),
                    ("setCloseButton", "cancelButton"),
                ],
                vec![
                    node(
                        "StateButton",
                        &[("iconSet", "btn_singleAgain@zz"), ("text", "#sb(retry)")],
                        vec![],
                    ),
                    node(
                        "StateButton",
                        &[("iconSet", "other"), ("text", "#sb(goToMenu)")],
                        vec![],
                    ),
                ],
            )],
        );
        let mut input = json!({
            "popup": popup, "modernLayout": true, "bitmapBakedLabels": true,
            "templatePath": "stage_/speedIndiGame/retryPopup_2btn.bml",
        });
        let plan = project(&input);
        assert_eq!(
            plan["closeCandidates"],
            json!([
                "stage_/speedIndiGame/cancelButton.bml",
                "stage_/common/cancelButton.bml",
                "stage_/common/dialogCloseButton.bml",
            ])
        );
        assert_eq!(lookup(&plan["popup"], "pauseRetry", "text"), Some(""));
        assert_eq!(
            lookup(&plan["popup"], "pauseRetry", "ariaLabel"),
            Some("#sb(retry)")
        );
        assert_eq!(
            lookup(&plan["popup"], "pauseLeave", "text"),
            Some("#sb(goToMenu)")
        );
        assert_eq!(lookup(&plan["popup"], "cancelButton", "ariaLabel"), None);
        input["closeButton"] = node("ImageButton", &[("autoLoadImage", "close_")], vec![]);
        assert_eq!(project(&input)["closeCandidates"], json!([]));
        assert_eq!(
            lookup(&project(&input)["popup"], "cancelButton", "ariaLabel"),
            Some("#sb(close)")
        );
        input["bitmapBakedLabels"] = false.into();
        assert_eq!(
            lookup(&project(&input)["popup"], "pauseRetry", "text"),
            Some("#sb(retry)")
        );
    }

    #[test]
    fn classic_stage_and_base_are_resolved_per_key_in_pack_locale() {
        let bag = |data: &[(&str, &str)]| {
            node(
                "StringBag",
                &[],
                data.iter()
                    .map(|(key, text)| {
                        node(
                            "k",
                            &[("n", key)],
                            vec![
                                node("m", &[("c", "us"), ("v", "Wrong locale")], vec![]),
                                node("m", &[("c", "cn"), ("v", text)], vec![]),
                            ],
                        )
                    })
                    .collect(),
            )
        };
        let popup = node(
            "Panel",
            &[],
            vec![node(
                "CaptionWindow",
                &[("caption", "#sb(menu)")],
                vec![
                    node("StateButton", &[("stateText", "#sb(retry)")], vec![]),
                    node("StateButton", &[("stateText", "#sb(goToMenu)")], vec![]),
                ],
            )],
        );
        let plan = project(&json!({
            "popup": popup, "modernLayout": false, "templatePath": "stage_/timeAttack/stage_window.bml",
            "strings": {
                "region": "zz", "packRegion": "cn",
                "stage": bag(&[("retry", "Stage retry")]),
                "base": bag(&[("menu", "Menu"), ("retry", "Base retry")]),
            },
        }));
        assert_eq!(plan["closeCandidates"], json!([]));
        let planned = &plan["popup"];
        assert_eq!(lookup(planned, "pauseCaption", "caption"), Some("Menu"));
        assert_eq!(
            lookup(planned, "pauseRetry", "stateText"),
            Some("Stage retry")
        );
        assert_eq!(
            lookup(planned, "pauseRetry", "ariaLabel"),
            Some("Stage retry")
        );
        assert_eq!(lookup(planned, "pauseLeave", "stateText"), Some(""));
        assert_eq!(
            lookup(planned, "pauseLeave", "ariaLabel"),
            Some("#sb(goToMenu)")
        );
    }
}
