use crate::assets::{AuthoredSource, ImageAsset, Requirement};
use crate::pause_menu;
use crate::presentation::HudPresentationNodes;
use crate::{HudStyle, OverlayNodes, PackNodes, Rect, SlotDefinitions, SlotIconNodes, SlotSpec, SlotStyle};
use openkart_native_ui::host_tree::{
    collect_asset_tokens, expand_dialect_includes, find_xml_mut, hide_named,
    rename_dashboard_panels, reparent_minimap_into_screen, set_xml_attr, xml_attr, FlatTreeBuilder,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub struct ScreenGroupMeta {
    pub node: u32,
    pub bounds_node: Option<(u32, Vec<u32>)>,
    pub name: String,
    pub requirement: Requirement,
    pub ancestors: Vec<u32>,
    pub anchor: Option<&'static str>,
}

const RANK_TEMPLATE: &str = "stage_/speedIndiGame/rankBoard.bml";

fn has_frame(table: &Value, name: &str) -> bool {
    table["children"].as_array().is_some_and(|rows| {
        rows.iter().any(|frame| frame["name"] == name)
    })
}

pub const FINISH_COUNT_ACTION: &str = "finish\u{ce74}\u{c6b4}\u{d2b8}";
pub const LAP_ACTIONS: [&str; 5] = ["finallap", "2lap", "3lap", "4lap", "5lap"];

pub struct HudUiDocument {
    pub stage_path: String,
    pub solo_boost_template: Option<&'static str>,
    pub images: Vec<ImageAsset>,
    pub required_sources: BTreeMap<String, AuthoredSource>,
    pub optional_sources: BTreeSet<String>,
    pub slots: SlotDefinitions,
    pub slot_style: SlotStyle,
    pub source: Value,
    pub roots: Vec<String>,
    pub logical_size: [f64; 2],
    pub combined_lap: bool,
    pub minimap_node: Option<u32>,
    pub minimap_ancestors: Vec<u32>,
    pub classic_row_gap: f64,
    pub has_rank_rows: bool,
    pub classic_rank_list: Option<(u32, Vec<u32>)>,
    pub classic_rank_digit_ancestors: Vec<u32>,
    pub asset_tokens: Vec<String>,
    pub pack_nodes: PackNodes,
    pub overlay_nodes: OverlayNodes,
    pub lap_action_nodes: BTreeMap<&'static str, u32>,
    pub screen_groups: Vec<ScreenGroupMeta>,
    pub presentation_nodes: HudPresentationNodes,
    pub pause_buttons: crate::presentation::PauseButtons,
    modern_layout: bool,
}

#[derive(Clone, Copy, Default)]
pub struct VehicleHudArt {
    item_mode: bool,
    race_roster: bool,
    story_actions: bool,
    room_stage: Option<RoomHudStage>,
    slot_frame: Option<&'static str>,
    solo_boost_template: Option<&'static str>,
}

#[derive(Clone, Copy)]
pub enum RoomHudStage {
    Observer,
    SpeedSolo,
    SpeedTeam,
    ItemSolo,
    ItemTeam,
}

impl RoomHudStage {
    fn path(self) -> &'static str {
        match self {
            Self::Observer => "stage_/observerGame/stage_window@zz.bml",
            Self::SpeedSolo => "stage_/speedIndiGame/mq_window@zz.bml",
            Self::SpeedTeam => "stage_/speedTeamGame/mq_window@zz.bml",
            Self::ItemSolo => "stage_/itemIndiGame/mq_window@zz.bml",
            Self::ItemTeam => "stage_/itemTeamGame/mq_window@zz.bml",
        }
    }
}

impl VehicleHudArt {
    pub fn with_item_mode(mut self, enabled: bool) -> Self {
        self.item_mode = enabled;
        self
    }

    pub fn with_story_actions(mut self, enabled: bool) -> Self {
        self.story_actions = enabled;
        self
    }

    pub fn with_race_roster(mut self, enabled: bool) -> Self {
        self.race_roster = enabled;
        self
    }

    pub fn with_room_stage(mut self, stage: Option<RoomHudStage>) -> Self {
        self.room_stage = stage;
        self
    }

    pub fn p2626(tachometer: Option<&str>) -> Self {
        use crate::retained_boost::{BASE_SOLO_TEMPLATE, NINE_SOLO_TEMPLATE};
        let template = tachometer.unwrap_or_default().to_ascii_lowercase();
        let folder = template
            .strip_prefix("gui_/tachometer/")
            .and_then(|path| path.strip_suffix("/tacho.bml"));
        Self {
            item_mode: false,
            race_roster: false,
            story_actions: false,
            room_stage: None,
            slot_frame: None,
            solo_boost_template: Some(if matches!(folder, Some("nine" | "nine_lodi")) {
                NINE_SOLO_TEMPLATE
            } else {
                BASE_SOLO_TEMPLATE
            }),
        }
    }

    pub fn modern(tachometer: Option<&str>, item_slot: &str, _boost_gauge: &str) -> Self {
        use crate::retained_boost::{
            BASE_SOLO_TEMPLATE, NINE_SOLO_TEMPLATE, TRANSFORMER_SOLO_TEMPLATE,
        };
        let template = tachometer.unwrap_or_default().to_ascii_lowercase();
        let folder = template
            .strip_prefix("gui_/tachometer/")
            .and_then(|path| path.strip_suffix("/tacho.bml"));
        let themed_mq = matches!(
            template.as_str(),
            "stage_/speedindigame/tachometer\u{b514}\u{c149}\u{d2f0}\u{cf58}.bml"
                | "stage_/speedindigame/tachometer\u{c624}\u{d1a0}\u{bd07}.bml"
        );
        let slot_frame = match folder {
            Some("nine") => "nine",
            Some("nine_lodi") => "nine_lodi",
            Some("dual") => "dual",
            Some("v1" | "v1_exceed") => "v1",
            Some("xun") => "v2",
            _ if themed_mq || item_slot == "transformer" => "transformer",
            _ => "normal",
        };
        let solo_boost_template = match folder {
            Some("dual" | "v1" | "v1_exceed" | "xun") => None, // Integrated into the tachometer.
            Some("nine" | "nine_lodi") => Some(NINE_SOLO_TEMPLATE),
            _ if themed_mq => Some(TRANSFORMER_SOLO_TEMPLATE),
            _ => Some(BASE_SOLO_TEMPLATE),
        };
        Self {
            item_mode: false,
            race_roster: false,
            story_actions: false,
            room_stage: None,
            slot_frame: Some(slot_frame),
            solo_boost_template,
        }
    }
}

impl HudUiDocument {
    /// Resolve authored HUD labels before compiling the retained NativeUI tree.
    pub fn bind_pause_text(
        &mut self,
        region: &str,
        pack_region: &str,
        mut load: impl FnMut(&[String]) -> Result<Option<(String, Value)>, String>,
    ) -> Result<BTreeMap<String, String>, String> {
        let rows = self.source["nodes"].as_array_mut().ok_or("Missing HUD rows")?;
        let bindings = rows.iter().enumerate().filter_map(|(row_index, row)| {
            let name = row_attr(row, "name")?;
            let visual = authored_text_field(name, self.modern_layout);
            if visual.is_none() && name != pause_menu::CLOSE_NAME {
                return None;
            }
            let attrs = row["attrs"].as_array()?;
            let fields = attrs.iter().enumerate().filter_map(|(index, attr)| {
                let field = attr[0].as_str()?;
                let is_visual = Some(field) == visual;
                if !is_visual && field != "ariaLabel" { return None; }
                let reference = attr[1].as_str()?;
                reference.starts_with("#sb(").then_some((index, is_visual, reference.to_owned()))
            }).collect::<Vec<_>>();
            Some((row_index, name.to_owned(), fields))
        }).collect::<Vec<_>>();
        let locale = pause_menu::locale(region, pack_region);
        let base = if self.modern_layout { "etc_" } else { "etc" };
        let stage = self.stage_path.rsplit_once('/').map(|(stage, _)| stage);
        let stage_paths = stage.map(|stage| vec![format!("{stage}/stage_stringBag@zz.bml")]);
        let base_paths = [
            format!("{base}/baseStringBag@zz.xml"),
            format!("{base}/baseStringBag@zz.bml"),
        ];
        let mut translations = BTreeMap::new();
        let mut sources = BTreeMap::new();
        let count: usize = bindings.iter().map(|(_, _, fields)| fields.len()).sum();
        for paths in stage_paths.as_deref().into_iter().chain([base_paths.as_slice()]) {
            if translations.len() == count { break; }
            if let Some((path, bag)) = load(paths)? {
                for (row, name, fields) in &bindings {
                    for (attr, _, reference) in fields {
                        if let Some(text) = pause_menu::string_bag_text(&bag, reference, locale) {
                            translations.entry((*row, *attr)).or_insert_with(|| text.to_owned());
                            sources.entry(name.clone()).or_insert_with(|| path.clone());
                        }
                    }
                }
            }
        }
        for (row, _, fields) in bindings {
            for (attr, is_visual, _) in fields {
                let text = translations.remove(&(row, attr));
                if is_visual {
                    let text = text.unwrap_or_default();
                    rows[row]["attrs"][attr][1] = text.clone().into();
                    rows[row]["meta"]["displayText"] = text.into();
                } else if let Some(text) = text {
                    rows[row]["attrs"][attr][1] = text.into();
                }
            }
        }
        Ok(sources)
    }

    /// Compatibility entry point for hosts that only supply bitmaps.
    pub fn bind_pause_text_bitmap_fonts(
        &mut self,
        fonts: &openkart_native_ui::raster::FontBank,
    ) -> Result<(), String> {
        self.bind_pause_text_fonts(fonts)
    }

    pub fn bind_pause_text_fonts(
        &mut self,
        fonts: &openkart_native_ui::raster::FontBank,
    ) -> Result<(), String> {
        let rows = self.source["nodes"].as_array_mut().ok_or("Missing HUD rows")?;
        let mut missing = BTreeSet::new();
        for row in rows.iter_mut().filter(|row| row_attr(row, "name").and_then(|name| authored_text_field(name, self.modern_layout)).is_some()) {
            let text = row["meta"]["displayText"].as_str().unwrap_or("");
            if !text.is_empty() {
                let font = row_attr(row, "textRender").unwrap_or("default");
                if let Some(metrics) = fonts.text_metrics(font, text) {
                    row["meta"]["font"] = metrics;
                } else {
                    missing.insert(font.to_owned());
                    row["meta"]["displayText"] = "".into();
                }
            }
        }
        if missing.is_empty() { Ok(()) } else { Err(format!("Missing pause fonts or glyphs {missing:?}")) }
    }
}

fn authored_text_field(name: &str, modern: bool) -> Option<&'static str> {
    if name == "minimapTab" {
        Some("text")
    } else {
        pause_menu::text_field(name, modern)
    }
}

fn bind_minimap_tab(node: &mut Value) {
    if node["name"] == "Label" && xml_attr(node, "text") == Some("#sb(tab)") {
        set_xml_attr(node, "name", "minimapTab");
    }
    for child in node["children"].as_array_mut().into_iter().flatten() {
        bind_minimap_tab(child);
    }
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HudImageAlias {
    pub token: String,
    pub source_key: String,
    pub id: String,
    pub filter: u32,
    pub address_mode: u32,
}

/// Mark the selected dashboard's native panels and the six authored X gauge
/// masks. The host uploads aliases with the requested sampler and dimensions.
pub fn dashboard_paint_metadata(source: &mut Value, template: &str) -> Result<Vec<HudImageAlias>, String> {
    const X_MASKS: [&str; 6] = [
        "indiBoostMask1", "indiBoostMask2", "indiBoostMask3",
        "teamBoostMask1", "teamBoostMask2", "teamBoostMask3",
    ];
    let rows = source["nodes"].as_array_mut().ok_or("Missing dashboard rows")?;
    let mut aliases = BTreeMap::new();
    let mut found = false;
    for row in rows.iter_mut().filter(|row| row_attr(row, "hudSourceTemplate") == Some(template)) {
        found = true;
        let paint = matches!(row["kind"].as_str(),
            Some("Panel" | "CharPanel" | "DashboardPanel" | "Graduation" | "BlinkButton" | "Play1SPanel"));
        row["meta"]["skipPaint"] = (!paint).into();
        row["meta"]["owner"] = (row["kind"] == "Play1SPanel").into();
        if row_attr(row, "hudRetainedPaint").is_none() {
            row["attrs"].as_array_mut().ok_or("Invalid dashboard attributes")?
                .push(json!(["hudRetainedPaint", "true"]));
        }
        let mask = row["kind"] == "Graduation"
            && row_attr(row, "name").is_some_and(|name| X_MASKS.contains(&name));
        if mask && row_attr(row, "hudDepthMask").is_none() {
            row["attrs"].as_array_mut().ok_or("Invalid dashboard attributes")?
                .push(json!(["hudDepthMask", "true"]));
        }
        let token = row_attr(row, "texture");
        if mask && token.is_none() {
            return Err("Dashboard mask has no texture".into());
        }
        if let Some(token) = token.filter(|_| paint && row["kind"] != "Play1SPanel") {
            let token = token.to_owned();
            let source_key = token.trim().replace('\\', "/").to_ascii_lowercase();
            // Generation overlays used nearest/repeat. X's six mask draws
            // sampled a clamp alias of those textures.
            let (prefix, address_mode) = if mask { ("hud-nearest", 1001) } else { ("hud-repeat", 1000) };
            let id = format!("{prefix}:{source_key}");
            row["meta"]["imageAliases"][&token] = id.clone().into();
            aliases.entry(id.clone()).or_insert(HudImageAlias { token, source_key, id, filter: 1003, address_mode });
        }
    }
    if !found {
        return Err("No retained nodes for the selected dashboard template".into());
    }
    Ok(aliases.into_values().collect())
}

fn hud_xml_node(kind: &str, attrs: &[(&str, &str)], children: Vec<Value>) -> Value {
    let attributes: Vec<Value> = attrs
        .iter()
        .map(|(name, value)| json!({"name": name, "value": value}))
        .collect();
    json!({
        "name": kind,
        "attributes": attributes,
        "children": children,
        "text": "",
    })
}

fn hud_rect_string(rect: Rect) -> String {
    format!(
        "{} {} {} {}",
        rect.x,
        rect.y,
        rect.x + rect.width,
        rect.y + rect.height
    )
}

fn append_overlay_hud_nodes(
    root: &mut Value,
    slot_style: SlotStyle,
    slot_item_ids: &[u32],
    participants: usize,
) {
    let Some(screen) = find_xml_mut(root, "ScreenUI") else {
        return;
    };
    let Some(children) = screen["children"].as_array_mut() else {
        return;
    };
    let layouts = crate::slot_layouts(slot_style, 3, None);
    let mut slot_nodes = Vec::new();
    for (index, layout) in layouts.iter().enumerate() {
        let mut slot_children = vec![hud_xml_node(
            "Panel",
            &[
                ("name", &format!("openkartSlot{index}Frame")),
                ("windowRect", &hud_rect_string(layout.frame)),
                ("uvRect", &hud_rect_string(layout.uv_pixels)),
                ("texture", "openkart_slot_frame"),
                ("alphaBlend", "true"),
            ],
            Vec::new(),
        )];
        for (suffix, texture) in [
            ("Item6", "openkart_item6"),
            ("Item14", "openkart_item14"),
            ("Itemd6", "openkart_itemd6"),
            ("Itemd14", "openkart_itemd14"),
        ] {
            slot_children.push(hud_xml_node(
                "Panel",
                &[
                    ("name", &format!("openkartSlot{index}{suffix}")),
                    ("windowRect", &hud_rect_string(layout.icon)),
                    ("hudSlotIcon", "true"),
                    ("texture", texture),
                    ("visible", "false"),
                    ("alphaBlend", "true"),
                ],
                Vec::new(),
            ));
        }
        let mut item_ids = BTreeSet::from([6, 14]);
        item_ids.extend(slot_item_ids.iter().copied());
        for id in item_ids.into_iter().filter(|id| !matches!(id, 6 | 14)) {
            for (disabled, prefix) in [(false, "Item"), (true, "Itemd")] {
                let texture = format!("openkart_item{}{id}", if disabled { "d" } else { "" });
                slot_children.push(hud_xml_node(
                    "Panel",
                    &[
                        ("name", &format!("openkartSlot{index}{prefix}{id}")),
                        ("windowRect", &hud_rect_string(layout.icon)),
                        ("hudSlotIcon", "true"),
                        ("texture", &texture),
                        ("visible", "false"),
                        ("alphaBlend", "true"),
                    ],
                    Vec::new(),
                ));
            }
        }
        // P3563 F8A956/F8AA02 uses the full slot, independent of the item
        // inset, reordering motion and custom frame texture.
        let lock_uv = crate::SlotDefinitions::modern();
        let uv = if index == 0 {
            lock_uv.current
        } else {
            lock_uv.reserve
        }
        .uv_pixels;
        for art in crate::slots::LockArt::ALL {
            slot_children.push(hud_xml_node(
                "Panel",
                &[
                    ("name", &format!("openkartSlot{index}_{}", art.asset())),
                    ("windowRect", &hud_rect_string(layout.frame)),
                    ("uvRect", &hud_rect_string(uv)),
                    ("texture", &format!("openkart_{}", art.asset())),
                    ("visible", "false"),
                    ("alphaBlend", "true"),
                ],
                Vec::new(),
            ));
        }
        slot_nodes.extend(slot_children);
    }
    children.push(hud_xml_node(
        "Container",
        &[
            ("name", "openkartSlotsGroup"),
            ("windowRect", "0 0 300 170"),
        ],
        slot_nodes,
    ));
    // The scanner shows current places. Reuse the actual slot textures
    // rather than building a separate copy per racer and possible prize.
    if participants > 1 && slot_item_ids.contains(&109) {
        let rows = (1..=participants.min(8))
            .map(|place| {
                let mut cells = vec![hud_xml_node(
                    "Label",
                    &[
                        ("windowRect", "0 4 22 28"),
                        ("text", &place.to_string()),
                        ("textColor", "white"),
                        ("textRender", "outline"),
                    ],
                    vec![],
                )];
                for index in 0..3 {
                    let x = 24 + index * 32;
                    cells.push(hud_xml_node(
                        "Panel",
                        &[
                            ("name", &format!("openkartScan{place}Item{index}")),
                            ("windowRect", &format!("{x} 0 {} 30", x + 30)),
                            ("texture", "openkart_item109"),
                            ("visible", "false"),
                            ("hudSlotIcon", "true"),
                            ("alphaBlend", "true"),
                        ],
                        vec![],
                    ));
                }
                let y = (place - 1) * 34;
                hud_xml_node(
                    "Container",
                    &[
                        ("name", &format!("openkartScan{place}")),
                        ("windowRect", &format!("0 {y} 124 {}", y + 32)),
                        ("visible", "false"),
                    ],
                    cells,
                )
            })
            .collect();
        children.push(hud_xml_node(
            "Container",
            &[
                ("name", "openkartScanGroup"),
                ("windowRect", "22 204 146 476"),
            ],
            rows,
        ));
    }
}

// Classic boards that include a denominator draw the slash in the same panel.
fn bind_classic_count(root: &mut Value, ghost_count: usize) {
    if let Some(count) = find_xml_mut(root, "rankboard")
        .and_then(|board| find_xml_mut(board, "riderCount"))
    {
        set_xml_attr(count, "text", &format!("/{}", ghost_count + 1));
    }
}

// Keep the pack's own rank art, glyphs and label renderers. Network
// indicators and equipment overlays are separate from a local race roster.
fn pack_rider_row(slot: usize, numbered: bool, template: Option<&Value>) -> Option<Value> {
    let mut row = template?.clone();
    for key in ["observerSelect", "observerSelect_line", "observerSelect2"] {
        if let Some(marker) = find_xml_mut(&mut row, key) {
            set_xml_attr(marker, "observerSeat", &slot.to_string());
            set_xml_attr(marker, "visible", if slot == 0 { "true" } else { "false" });
        }
    }
    row["children"].as_array_mut()?.retain(|child| {
        !matches!(
            xml_attr(child, "name"),
            Some("ping" | "logout" | "exceedCon")
        ) && (xml_attr(child, "visible") != Some("false") || xml_attr(child, "observerSeat").is_some())
            && (numbered || slot != 0 || xml_attr(child, "name") != Some("spot"))
            && child["name"] != "RiderPanel"
    });
    for name in ["spot", "riderBG_0"] {
        if let Some(panel) = find_xml_mut(&mut row, name) {
            // The rank slot's color is a texture modulation, not a solid
            // rectangle behind the alpha mask.
            panel["attributes"]
                .as_array_mut()?
                .retain(|a| a["name"] != "color");
            set_xml_attr(panel, "rankTintSlot", &slot.to_string());
        }
    }
    if numbered || slot != 0 {
        let label = find_xml_mut(&mut row, "rid")?;
        set_xml_attr(label, "name", &format!("openkartRiderName{slot}"));
        set_xml_attr(label, "text", " ");
    }
    if numbered {
        let rank = find_xml_mut(&mut row, "rankStr")?;
        set_xml_attr(rank, "name", &format!("openkartRiderRank{slot}"));
        set_xml_attr(rank, "text", "1");
        row["name"] = "Container".into();
        set_xml_attr(&mut row, "name", &format!("openkartRiderRow{slot}"));
        Some(row)
    } else {
        // The portrait itself is drawn by the 3D rider pass.
        let height = if slot == 0 { 62 } else { 18 };
        Some(hud_xml_node(
            "Container",
            &[
                ("name", &format!("openkartRiderRow{slot}")),
                ("windowRect", &format!("0 0 204 {height}")),
            ],
            vec![hud_xml_node(
                "Container",
                &[("windowRect", &format!("4 0 204 {height}"))],
                vec![row],
            )],
        ))
    }
}

fn rider_row(slot: usize, numbered: bool) -> Value {
    // The classic local entry is the existing 3D rider panel.
    let portrait = !numbered && slot == 0;
    let mut children = Vec::new();
    if numbered {
        children.push(hud_xml_node(
            "Label",
            &[
                ("name", &format!("openkartRiderRank{slot}")),
                ("windowRect", "4 0 24 18"),
                ("text", "1"),
                ("textColor", "white"),
            ],
            Vec::new(),
        ));
    }
    if !numbered && !portrait {
        children.push(hud_xml_node(
            "Panel",
            &[
                ("rankTintSlot", &slot.to_string()),
                ("texture", "aw_01@cn"),
                ("windowRect", "4 1 19 16"),
                ("uvRect", "0 200 15 215"),
                ("alphaBlend", "true"),
            ],
            Vec::new(),
        ));
    }
    if !portrait {
        children.push(hud_xml_node(
            "Label",
            &[
                ("name", &format!("openkartRiderName{slot}")),
                (
                    "windowRect",
                    if numbered {
                        "28 0 204 18"
                    } else {
                        "31 1 204 18"
                    },
                ),
                ("text", " "),
                ("textColor", "white"),
            ],
            Vec::new(),
        ));
    }
    hud_xml_node(
        "Container",
        &[
            ("name", &format!("openkartRiderRow{slot}")),
            (
                "windowRect",
                if portrait { "0 0 204 67" } else { "0 0 204 18" },
            ),
        ],
        children,
    )
}

fn modern_rank_board(
    ghost_count: usize,
    load: impl FnOnce() -> Result<Option<(String, Value)>, String>,
) -> Result<Option<Value>, String> {
    // Time attack attaches the separate rank widget only for a race roster.
    if ghost_count == 0 {
        return Ok(None);
    }
    let (_, mut board) = load()?.ok_or("Missing rankBoard template")?;
    let count = find_xml_mut(&mut board, "riderCount").ok_or("Missing rider count")?;
    set_xml_attr(count, "text", &(ghost_count + 1).to_string());
    Ok(Some(board))
}

fn slot_spec(template: &Value, kind: &str) -> Result<SlotSpec, String> {
    let node = template["children"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["name"] == "Slot" && xml_attr(c, "type") == Some(kind))
        .ok_or_else(|| format!("Missing slot template {kind}"))?;
    let rect = |key| -> Result<[f64; 4], String> {
        let text = xml_attr(node, key).ok_or_else(|| format!("Missing slot {key}"))?;
        let numbers: Vec<f64> = text
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .map(|n| n.parse::<f64>())
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        numbers
            .try_into()
            .map_err(|_| format!("Invalid slot {key}"))
    };
    let [x, y, w, h] = rect("rc")?;
    let [l, t, r, b] = rect("uvRc")?;
    let adjust = xml_attr(node, "adjustValue")
        .and_then(|v| v.parse().ok())
        .ok_or("Invalid slot adjustment")?;
    Ok(SlotSpec {
        rect: Rect::new(x, y, w, h),
        uv_pixels: Rect::from_edges(l, t, r, b),
        adjust,
    })
}
fn classic_finish_overlays(root: &mut Value, width: f64) -> Result<(), String> {
    let mut timing_rows = Vec::new();
    for (index, (name, result_name)) in [
        ("bestinfo", "openkartResultBest"),
        ("timeinfo", "openkartResultTime"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut row = find_xml_mut(root, name)
            .ok_or_else(|| format!("required timing row {name} missing"))?
            .clone();
        let authored_rect = xml_attr(&row, "windowRect").unwrap_or("");
        let edges: Vec<f64> = authored_rect
            .split_whitespace()
            .filter_map(|v| v.parse().ok())
            .collect();
        let [left, top, right, bottom] = edges.as_slice() else {
            return Err(format!("invalid {name} windowRect {authored_rect:?}"));
        };
        let row_width = right - left;
        let height = bottom - top;
        let x = (width - row_width) * 0.5;
        let y = 170. + index as f64 * (height + 6.);
        set_xml_attr(&mut row, "name", result_name);
        set_xml_attr(
            &mut row,
            "windowRect",
            &hud_rect_string(Rect::new(x, y, row_width, height)),
        );
        set_xml_attr(&mut row, "visible", "true");
        timing_rows.push(row);
    }
    let record = find_xml_mut(root, "newRecord").map(|node| {
        let mut record = node.clone();
        set_xml_attr(&mut record, "name", "openkartRecordWindow");
        record
    });
    let children = root["children"]
        .as_array_mut()
        .ok_or("invalid HUD root children")?;
    children.extend(record);
    children.push(hud_xml_node(
        "Container",
        &[
            ("name", "openkartClassicResult"),
            ("windowRect", &format!("0 0 {width} 300")),
            ("visible", "false"),
        ],
        timing_rows,
    ));
    Ok(())
}

fn time_digits(
    builder: &FlatTreeBuilder,
    root: Option<u32>,
    classic_prefix: &str,
) -> [Option<u32>; 3] {
    let Some(root) = root else { return [None; 3] };
    ["Min", "Sec", "Mil"].map(|part| {
        builder
            .find_under(root, &part.to_ascii_lowercase())
            .or_else(|| builder.find_under(root, &format!("{classic_prefix}{part}")))
    })
}

fn label_template(node: &mut Value, path: &str) {
    if node["name"] != "XmlFile" {
        set_xml_attr(node, "hudSourceTemplate", path);
    }
    for child in node["children"].as_array_mut().into_iter().flatten() {
        label_template(child, path);
    }
}

pub fn row_attr<'a>(row: &'a Value, name: &str) -> Option<&'a str> {
    row["attrs"]
        .as_array()?
        .iter()
        .find(|pair| pair[0] == name)
        .and_then(|pair| pair[1].as_str())
}

fn pause_popup_mut(root: &mut Value) -> Option<&mut Value> {
    root["children"].as_array_mut()?.iter_mut().find(|node| {
        node["children"].as_array().is_some_and(|children| {
            children.iter().any(|child| {
                child["name"] == "CaptionWindow" && xml_attr(child, "caption") == Some("#sb(menu)")
            })
        })
    })
}

#[cfg(test)]
fn pause_button_mut<'a>(node: &'a mut Value, field: &str, key: &str) -> Option<&'a mut Value> {
    if node["name"] == "StateButton" && xml_attr(node, field) == Some(key) {
        return Some(node);
    }
    node["children"]
        .as_array_mut()?
        .iter_mut()
        .find_map(|child| pause_button_mut(child, field, key))
}

fn p2626_slot_frame_index(tachometer: &str) -> Option<usize> {
    let path = tachometer.to_ascii_lowercase();
    // These legacy resource directory names are stored in Korean.
    if path.contains("tachometer\u{b514}\u{c149}\u{d2f0}\u{cf58}") || path.contains("tachometer\u{c624}\u{d1a0}\u{bd07}") {
        return Some(7);
    }
    match path.as_str() {
        "gui_/tachometer/nine/tacho.bml" => Some(8),
        "gui_/tachometer/nine_lodi/tacho.bml" => Some(9),
        "gui_/tachometer/dual/tacho.bml" => Some(10),
        _ => None,
    }
}

pub fn build_hud_ui_document(
    pack: &str,
    load: impl FnMut(&[String]) -> Result<Option<(String, Value)>, String>,
    modern_layout: bool,
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
    build_hud_ui_document_with_pause_labels(pack, load, modern_layout, false)
}

pub fn build_hud_ui_document_with_pause_labels(
    pack: &str,
    load: impl FnMut(&[String]) -> Result<Option<(String, Value)>, String>,
    modern_layout: bool,
    bitmap_baked_labels: bool,
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
    build_solo_hud_document(pack, load, modern_layout, bitmap_baked_labels, false)
}

pub fn build_solo_hud_document(
    pack: &str,
    load: impl FnMut(&[String]) -> Result<Option<(String, Value)>, String>,
    modern_layout: bool,
    bitmap_baked_labels: bool,
    ghost_roster: bool,
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
    build_solo_hud_document_with_tachometer(
        pack, load, modern_layout, bitmap_baked_labels, ghost_roster, None,
    )
}

pub fn build_solo_hud_document_with_tachometer(
    pack: &str,
    load: impl FnMut(&[String]) -> Result<Option<(String, Value)>, String>,
    modern_layout: bool,
    bitmap_baked_labels: bool,
    ghost_roster: bool,
    tachometer: Option<&str>,
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
    build_solo_hud_document_with_vehicle_art(
        pack, load, modern_layout, bitmap_baked_labels, ghost_roster, tachometer, VehicleHudArt::default(),
    )
}

pub fn build_solo_hud_document_with_vehicle_art(
    pack: &str,
    load: impl FnMut(&[String]) -> Result<Option<(String, Value)>, String>,
    modern_layout: bool,
    bitmap_baked_labels: bool,
    ghost_roster: bool,
    tachometer: Option<&str>,
    art: VehicleHudArt,
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
    build_solo_hud_document_with_vehicle_art_and_items(
        pack,
        load,
        modern_layout,
        bitmap_baked_labels,
        ghost_roster,
        tachometer,
        art,
        &[],
    )
}

pub fn build_solo_hud_document_with_vehicle_art_and_items(
    pack: &str,
    load: impl FnMut(&[String]) -> Result<Option<(String, Value)>, String>,
    modern_layout: bool,
    bitmap_baked_labels: bool,
    ghost_roster: bool,
    tachometer: Option<&str>,
    art: VehicleHudArt,
    slot_item_ids: &[u32],
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
    build_solo_hud_document_with_ghost_count(
        pack,
        load,
        modern_layout,
        bitmap_baked_labels,
        usize::from(ghost_roster),
        tachometer,
        art,
        slot_item_ids,
    )
}

pub fn build_solo_hud_document_with_ghost_count(
    pack: &str,
    mut load: impl FnMut(&[String]) -> Result<Option<(String, Value)>, String>,
    modern_layout: bool,
    bitmap_baked_labels: bool,
    ghost_count: usize,
    tachometer: Option<&str>,
    art: VehicleHudArt,
    slot_item_ids: &[u32],
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
    let early_monocoque = modern_layout && pack == "p2626";
    // The caller has already identified the archive. P3563 reports the
    // shared p3553 layout family, not the archive revision.
    let room_stage = art.room_stage.filter(|_| modern_layout);
    let mut load = |paths: &[String]| {
        load(paths).map(|asset| {
            asset.map(|(path, mut tree)| {
                label_template(&mut tree, &path);
                (path, tree)
            })
        })
    };
    let (mut slot_frame, slots) = if modern_layout && !early_monocoque {
        let (_, template) = load(&["item/slot/slot_template.bml".into()])?
            .ok_or("required slot template item/slot/slot_template.bml missing")?;
        let (_, mut frames) = load(&["item/slot/slot_frameResource.bml".into()])?
            .ok_or("required slot template item/slot/slot_frameResource.bml missing")?;
        let frame_name = art.slot_frame.unwrap_or("normal");
        let texture = find_xml_mut(&mut frames, frame_name)
            .and_then(|n| xml_attr(n, "texture"))
            .ok_or_else(|| format!("item/slot/slot_frameResource.bml: missing item slot frame {frame_name}"))?;
        (
            format!("item/slot/{texture}.png"),
            SlotDefinitions {
                current: slot_spec(&template, "2")?,
                reserve: slot_spec(&template, "1")?,
            },
        )
    } else {
        ("item/slot/slot.png".into(), SlotDefinitions::classic())
    };
    let observer = matches!(room_stage, Some(RoomHudStage::Observer));
    let candidates: Vec<String> = if let Some(stage) = room_stage {
        vec![stage.path().into()]
    } else if modern_layout {
        vec![
            "stage_/timeAttack/mq_window@zz.bml".into(),
            "stage_/timeAttack/stage_window.bml".into(),
        ]
    } else {
        vec![
            "stage_/timeAttack/stage_window.bml".into(),
            "stage/timeAttack/stage_window.bml".into(),
            "stage_/timeAttack/stage_window@zz.bml".into(),
            "stage/timeAttack/stage_window@zz.bml".into(),
        ]
    };
    let (stage_path, mut root) = load(&candidates)?
        .ok_or_else(|| format!("required stage UI missing: {}", candidates.join(" | ")))?;
    let stage_folder = stage_path
        .rsplit_once('/')
        .map(|(d, _)| d.to_owned())
        .unwrap_or_default();
    let localized_legacy = !modern_layout && stage_path
        .rsplit('/')
        .next()
        .is_some_and(|name| name.starts_with("stage_window@"));

    let mut roots = vec![stage_folder];
    let frame_candidates: Vec<String> = if modern_layout {
        vec![
            "gui_/monocoque/frame.bml".into(),
            "gui_/frame/frame.bml".into(),
            "gui_/revolution/frame.bml".into(),
            "gui/frame/frame.bml".into(),
        ]
    } else {
        let mut paths = vec![
            "gui_/frame/frame.bml".into(),
            "gui/frame/frame.bml".into(),
            "gui_/frame.bml".into(),
            "gui/frame.bml".into(),
        ];
        if localized_legacy {
            paths.insert(0, "gui_/revolution/frame.bml".into());
        }
        paths
    };
    let frames = load(&frame_candidates)?;
    let themed_legacy = localized_legacy && frames.as_ref().is_some_and(|(path, _)| {
        path.starts_with("gui_/revolution/")
    });
    let unified_legacy = localized_legacy && !themed_legacy && frames.as_ref().is_some_and(|(_, xml)| {
        has_frame(xml, "CaptionWindow")
    });
    let layout = if modern_layout {
        "Monocoque"
    } else if themed_legacy || unified_legacy {
        "Revolution2012"
    } else {
        "Classic2009"
    };
    let frames_xml = frames.map(|(path, xml)| {
        if let Some((dir, _)) = path.rsplit_once('/') {
            roots.push(dir.to_owned());
        }
        xml
    });
    let mut gauge_template = stage_path.clone();
    let mut solo_boost_template = None;
    let mut timing_template = None;
    if modern_layout {
        roots.push("stage_/speedIndiGame".into());
        roots.push("stage_/common".into());
        roots.push("gui_/tachometer".into());
        roots.push("gui_/monocoque".into());
        roots.push("gui_/frame".into());
        let screen = find_xml_mut(&mut root, "ScreenUI")
            .ok_or_else(|| format!("{stage_path}: required ScreenUI missing"))?;
        let children = screen["children"]
            .as_array_mut()
            .ok_or_else(|| format!("{stage_path}: invalid ScreenUI children"))?;
        if !observer {
            let mut tacho_paths = vec![
                "stage_/speedIndiGame/tachometer.bml".into(),
                "stage_/speedIndiGame/tachometer@zz.bml".into(),
            ];
            if let Some(path) = tachometer {
                tacho_paths = vec![path.to_owned()];
            }
            let (tacho_path, mut tacho) = load(&tacho_paths)?.ok_or_else(|| {
                format!(
                    "required tachometer UI missing: {}",
                    tacho_paths.join(" | ")
                )
            })?;
            if let Some(dir) = tacho_path.strip_suffix("/tacho.bml") {
                roots.insert(0, dir.to_owned());
            }
            if early_monocoque {
                if let Some(index) = p2626_slot_frame_index(&tacho_path) {
                    let path = "item/slot/slot_frameResource.bml";
                    let (_, frames) = load(&[path.into()])?
                        .ok_or_else(|| format!("required slot frames {path} missing"))?;
                    let texture = frames["children"].get(index)
                        .and_then(|frame| xml_attr(frame, "texture"))
                        .ok_or_else(|| format!("{path}: frame {index} has no texture"))?;
                    slot_frame = format!("item/slot/{texture}.png");
                }
            }
            gauge_template = tacho_path;
            rename_dashboard_panels(&mut tacho);
            let retained_nine = early_monocoque && find_xml_mut(&mut tacho, "sideEffect").is_some();
            children.push(tacho);
            solo_boost_template = if art.item_mode {
                None
            } else if retained_nine {
                Some(crate::retained_boost::NINE_SOLO_TEMPLATE)
            } else {
                art.solo_boost_template
            };
            if let Some(template) = solo_boost_template {
                let (_, boost) = load(&[template.into()])?
                    .ok_or_else(|| format!("Missing authored solo boost template {template}"))?;
                children.push(boost);
            }
            let board = modern_rank_board(ghost_count, || load(&[RANK_TEMPLATE.into()]))?;
            children.extend(board);
            let timing_paths = [
                "stage_/speedIndiGame/timeInfo@zz.bml".into(),
                "stage_/speedIndiGame/timeInfo.bml".into(),
            ];
            let (path, timing) = load(&timing_paths)?
                .ok_or_else(|| format!("required timing UI missing: {}", timing_paths.join(" | ")))?;
            timing_template = Some(path);
            children.push(timing);
        } else {
            // The observation stage supplies its own timer, hidden dashboard and rank list.
            // Resolve its external minimap through the shared race templates.
            children.retain(|node| xml_attr(node, "name") != Some("dashboard"));
            let map = root["children"].as_array_mut().and_then(|nodes| nodes.iter_mut()
                .find(|n| xml_attr(n, "file") == Some("minimap_observer")))
                .ok_or("Missing observer minimap mount")?;
            *map = load(&["stage_/speedIndiGame/minimap_observer.bml".into()])?
                .ok_or("Missing observer minimap")?.1;
            set_xml_attr(map, "name", "minimap");
        }

        let action_path = "stage_/speedIndiGame/action2d@zz.bml";
        let (path, mut actions) = load(&[action_path.into()])?
            .ok_or_else(|| format!("required countdown template {action_path} missing"))?;
        let windows = actions["children"]
            .as_array_mut()
            .ok_or_else(|| format!("{path}: missing action windows"))?;
        windows.retain(|node| {
            node["name"] == "ControlWindow"
                && xml_attr(node, "name").is_some_and(|name| {
                    matches!(name, "start@zz" | "finish@zz" | "newRecord@zz")
                        || (room_stage.is_some() && matches!(name, "winner@zz" | FINISH_COUNT_ACTION))
                        || (art.story_actions && name == "retire@zz")
                        || (art.race_roster && !art.story_actions && name == "raceover@zz")
                        || LAP_ACTIONS.contains(&name.trim_end_matches("@zz"))
                })
        });
        if windows.iter().filter(|node| xml_attr(node, "name") == Some("start@zz")).count() != 1 {
            return Err(format!("{path}: expected one start action window").into());
        }
        for window in windows {
            let name = match xml_attr(window, "name") {
                Some("finish@zz") => "openkartFinishWindow",
                Some("newRecord@zz") => "openkartRecordWindow",
                Some(name)
                    if matches!(name, "retire@zz" | "raceover@zz" | "winner@zz")
                        || LAP_ACTIONS.contains(&name.trim_end_matches("@zz")) =>
                {
                    let name = name.trim_end_matches("@zz").to_owned();
                    set_xml_attr(window, "visible", "false");
                    set_xml_attr(window, "name", &name);
                    continue;
                }
                _ => continue,
            };
            set_xml_attr(window, "name", name);
        }
        root["children"]
            .as_array_mut()
            .ok_or_else(|| format!("{stage_path}: invalid stage children"))?
            .push(actions);
    } else {
        roots.push("stage_/common".into());
        roots.push("stage/common".into());
        if let Some(path) = tachometer {
            let (path, mut tacho) = load(&[path.into()])?
                .ok_or_else(|| format!("required tachometer UI missing: {path}"))?;
            let dashboard = find_xml_mut(&mut root, "dashboard")
                .ok_or_else(|| format!("{stage_path}: dashboard slot missing"))?;
            rename_dashboard_panels(&mut tacho);
            *dashboard = tacho;
            if let Some((directory, _)) = path.rsplit_once('/') {
                roots.insert(0, directory.to_owned());
            }
            gauge_template = path;
        }
    }

    let mut root = expand_dialect_includes(layout, root, |name| {
        let normalized = name.trim().replace('\\', "/");
        let trimmed = normalized.trim_start_matches('/');
        let mut include_candidates = Vec::new();
        if trimmed.contains('/') {
            include_candidates.push(trimmed.to_owned());
            if !trimmed.ends_with(".bml") && !trimmed.ends_with(".xml") {
                include_candidates.push(format!("{trimmed}.bml"));
                include_candidates.push(format!("{trimmed}.xml"));
            }
        }
        for dir in &roots {
            include_candidates.push(format!("{dir}/{trimmed}"));
            if !trimmed.ends_with(".bml") && !trimmed.ends_with(".xml") {
                include_candidates.push(format!("{dir}/{trimmed}.bml"));
                include_candidates.push(format!("{dir}/{trimmed}.xml"));
            }
        }
        load(&include_candidates)
    })?;

    let mut has_rank_rows = false;
    if ghost_count > 0 && (early_monocoque || art.race_roster) {
        if let Some(list) =
            find_xml_mut(&mut root, "rankboard").and_then(|board| find_xml_mut(board, "ranklist"))
        {
            let dir = if modern_layout {
                "stage_/speedIndiGame"
            } else {
                "gui_/windowTemplate"
            };
            if !modern_layout {
                roots.push(dir.into());
            }
            let mut template = |name: &str| -> Result<_, Box<dyn std::error::Error>> {
                let Some((_, row)) = load(&[format!("{dir}/ranklist_{name}.bml")])? else {
                    return Ok(None);
                };
                Ok(Some(expand_dialect_includes(layout, row, |path| {
                    load(&[format!("{dir}/{path}")])
                })?))
            };
            has_rank_rows = true;
            let other = template(if observer { "spot_observer" } else { "spot" })?;
            let local = if observer {
                Some(other.clone().ok_or("Missing observer rank row")?)
            } else { template("mySpot")? };
            list["children"] = Value::Array(
                (0..=ghost_count)
                    .map(|slot| {
                        let template = if slot == 0 { &local } else { &other };
                        pack_rider_row(slot, modern_layout, template.as_ref())
                            .unwrap_or_else(|| rider_row(slot, modern_layout))
                    })
                    .collect(),
            );
        } else if modern_layout {
            return Err("Missing rank list".into());
        }
    }

    if modern_layout {
        reparent_minimap_into_screen(&mut root);
        hide_named(
            &mut root,
            &[
                "resultPanel",
                "newrecord_time",
                "lefttimeinfo",
                "mission",
                "rankingResultPanel",
                "competitiveResultPanel",
                "newRecord",
            ],
        );
        if early_monocoque {
            if let Some(minimap) = find_xml_mut(&mut root, "minimap") {
                bind_minimap_tab(minimap);
            }
        } else {
            hide_named(&mut root, &["minimap"]);
        }
    } else {
        hide_named(
            &mut root,
            &[
                "resultPanel",
                "newrecord_time",
                "newRecord",
                "finishPanel",
                "minimap",
                "ready",
                "go",
            ],
        );
    }

    let pause_path = "stage_/speedIndiGame/retryPopup_2btn.bml";
    if modern_layout && room_stage.is_none() && pause_popup_mut(&mut root).is_none() {
        if let Some((_, popup)) = load(&[pause_path.into()])? {
            root["children"].as_array_mut().ok_or("Missing HUD root children")?.push(popup);
        }
    }
    if let Some(pause) = pause_popup_mut(&mut root) {
        let template = xml_attr(pause, "hudSourceTemplate").unwrap_or(&stage_path).to_owned();
        let close_candidates = pause_menu::normalize(pause, modern_layout, bitmap_baked_labels, &template);
        if !close_candidates.is_empty() {
            if let Some((_, close)) = load(&close_candidates)? {
                pause_menu::attach_close(pause, close)?;
            }
        }
        roots.push("stage_/common".into());
        roots.push("stage_/common/icon".into());
    }

    let logical_size = if modern_layout || unified_legacy {
        [1024.0, 768.0]
    } else {
        [800.0, 600.0]
    };
    let slot_style = if early_monocoque {
        SlotStyle::Classic
    } else {
        HudStyle::from_modern_layout(modern_layout).slot_style()
    };
    if !observer { append_overlay_hud_nodes(&mut root, slot_style, slot_item_ids, ghost_count + 1); }
    if !modern_layout {
        bind_classic_count(&mut root, ghost_count);
        classic_finish_overlays(&mut root, logical_size[0])
            .map_err(|err| format!("{stage_path}: classic result: {err}"))?;
    }
    if let Some(children) = root["children"].as_array_mut() {
        if let Some(position) = children.iter().position(|node| xml_attr(node, "name") == Some("pause")) {
            let pause = children.remove(position);
            children.push(pause);
        }
    }
    let mut builder = FlatTreeBuilder::new();
    let root_id = builder.emit(&root, None);
    let minimap_node = builder.first_named("minimap");
    let minimap_ancestors = minimap_node
        .map(|id| builder.ancestors(id))
        .unwrap_or_default();
    let classic_rank_list = (!modern_layout).then(|| builder.first_named("ranklist")).flatten()
        .map(|node| (node, builder.ancestors(node)));

    let speed_text = builder
        .first_named("kmh")
        .or_else(|| builder.first_named("speed"))
        .or_else(|| builder.first_named("speedText"));
    let speed_hand = builder
        .first_named("hand")
        .or_else(|| builder.first_named("speedHand"))
        .or_else(|| builder.first_named("needle"));
    let mq_gauge = builder.first_named("speedGauge");
    let classic_rank = (!modern_layout).then(|| builder.first_named("myrank")).flatten();
    let classic_rank_digit_ancestors = classic_rank.map(|node| builder.ancestors(node)).unwrap_or_default();
    let (gauge, gauge_name) = if modern_layout && gauge_template.ends_with("/tacho.bml") {
        (speed_text, "kmh")
    } else if modern_layout {
        (mq_gauge, "speedGauge")
    } else {
        (speed_hand, "speed hand")
    };
    if !observer {
        AuthoredSource {
            layout,
            widget: gauge_name.into(),
            template: gauge_template,
            token: if gauge_name == "kmh" {
                "kmh"
            } else if modern_layout {
                "speedGauge"
            } else {
                "hand | speedHand | needle"
            }
            .into(),
        }
        .resolve(pack, Ok(gauge))?;
    }

    let lap_node = builder
        .first_named("myLap")
        .or_else(|| builder.first_named("LapNum"))
        .or_else(|| builder.first_named("MyPos"));
    let total_lap_node = builder
        .first_named("totalLap")
        .or_else(|| builder.first_named("TotalNum"));
    let combined_lap = layout == "Revolution2012" && total_lap_node.is_none()
        && lap_node.is_some_and(|id| {
            builder.nodes.iter().find(|row| row["id"] == id)
                .and_then(|row| row_attr(row, "text"))
                .is_some_and(|text| text.contains('/'))
        });
    let screen = builder
        .first_named("ScreenUI")
        .ok_or_else(|| format!("{stage_path}: required ScreenUI missing"))?;
    let timing_owner = timing_template
        .as_deref()
        .and_then(|path| {
            builder
                .nodes
                .iter()
                .rev()
                .find(|row| row_attr(row, "hudSourceTemplate") == Some(path))
                .and_then(|row| row["id"].as_u64())
                .map(|id| id as u32)
        })
        .unwrap_or(screen);
    let hud_time = |name, alternate| {
        builder
            .find_under(timing_owner, name)
            .or_else(|| builder.find_under(timing_owner, alternate))
    };
    let timer = hud_time("timeinfo", "Time");
    let best_timer = hud_time("bestinfo", "BestTime");
    let time_nodes = time_digits(&builder, timer, "Time");
    let best_nodes = time_digits(&builder, best_timer, "Best");

    let (finish_panel, result_panel, result_time, result_best) = if modern_layout {
        let result = builder.first_named("resultPanel");
        let (result_panel, result_times) = match result {
            Some(panel) => (
                Some(panel),
                builder.find_under(panel, "trainingResultPanel")
                    .and_then(|training| builder.find_under(training, "newrecord_time"))
                    .or_else(|| builder.find_under(panel, "newrecord_time"))
                    .or(Some(panel)),
            ),
            None => {
                let early = builder.first_named("newrecord_time");
                (early, early)
            }
        };
        let time = result_times.and_then(|root| builder.find_under(root, "timeinfo"));
        let best = result_times.and_then(|root| builder.find_under(root, "bestinfo"));
        (
            builder.first_named("openkartFinishWindow"),
            result_panel,
            time_digits(&builder, time, "Time"),
            time_digits(&builder, best, "Best"),
        )
    } else {
        (
            None,
            builder.first_named("openkartClassicResult"),
            time_digits(&builder, builder.first_named("openkartResultTime"), "Time"),
            time_digits(&builder, builder.first_named("openkartResultBest"), "Best"),
        )
    };
    let result_times = result_panel.and_then(|panel| {
        builder.find_under(panel, "trainingResultPanel")
            .and_then(|training| builder.find_under(training, "newrecord_time"))
            .or_else(|| builder.find_under(panel, "newrecord_time"))
    });
    let new_record = builder.first_named("openkartRecordWindow")
        .or_else(|| modern_layout.then(|| builder.first_named("newRecord")).flatten());

    let mut screen_groups = builder
        .first_named("ScreenUI")
        .map(|screen_id| {
            let children = builder
                .nodes
                .iter()
                .find(|node| node["id"] == screen_id)
                .and_then(|node| node["children"].as_array())
                .cloned()
                .unwrap_or_default();
            children
                .into_iter()
                .filter_map(|child| {
                    let node = child.as_u64()? as u32;
                    let name = builder
                        .nodes
                        .iter()
                        .find(|row| row["id"] == node)
                        .and_then(|row| row["attrs"].as_array())
                        .and_then(|attrs| {
                            attrs.iter().find_map(|pair| {
                                (pair[0].as_str() == Some("name"))
                                    .then(|| pair[1].as_str().unwrap_or("").to_owned())
                            })
                        })
                        .unwrap_or_default();
                    let anchor = match name.as_str() {
                        "minimap" => Some("minimap"),
                        "lefttimeinfo" | "mqBoost" => Some("center"),
                        "openkartSlotsGroup" | "openkartScanGroup" => Some("left"),
                        "rankboard" if modern_layout && !early_monocoque => Some("left"),
                        _ => None,
                    };
                    let bounds_node = if name == "lefttimeinfo" {
                        builder.nodes.iter().find_map(|row| {
                            let id = row["id"].as_u64()? as u32;
                            let texture = row_attr(row, "texture")?;
                            (matches!(texture, "timeback" | "scenarioBox")
                                && builder.ancestors(id).contains(&node))
                                .then(|| (id, builder.ancestors(id)))
                        })
                    } else {
                        None
                    };
                    Some(ScreenGroupMeta {
                        node,
                        bounds_node,
                        requirement: if anchor == Some("left") || matches!(
                            name.as_str(),
                            "minimap"
                                | "timeinfo"
                                | "Time"
                                | "bestinfo"
                                | "BestTime"
                                | "tachometer"
                                | "mqBoost"
                                | "resultPanel"
                        ) {
                            Requirement::Required
                        } else {
                            Requirement::Optional
                        },
                        name,
                        ancestors: builder.ancestors(node),
                        anchor,
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    if room_stage.is_none() && result_panel.is_none() {
        return Err(format!("{stage_path}: required result panel missing").into());
    }
    for (node, name, requirement) in [
        (result_panel, "time-attack results", Requirement::Required),
        (finish_panel, "finish action", Requirement::Optional),
        (new_record, "record action", Requirement::Optional),
    ] {
        if let Some(node) = node.filter(|node| !screen_groups.iter().any(|meta| meta.node == *node)) {
            screen_groups.push(ScreenGroupMeta {
                node,
                bounds_node: None,
                name: name.into(),
                ancestors: builder.ancestors(node),
                anchor: Some("center"),
                requirement,
            });
        }
    }
    let lap_action_nodes: BTreeMap<_, _> = LAP_ACTIONS
        .into_iter()
        .chain(art.story_actions.then_some("retire"))
        .chain((art.race_roster && !art.story_actions).then_some("raceover"))
        .chain(room_stage.is_some().then_some("winner"))
        .chain(room_stage.is_some().then_some(FINISH_COUNT_ACTION))
        .filter_map(|name| builder.first_named(name).map(|node| (name, node)))
        .filter(|_| modern_layout)
        .collect();
    for (&name, &node) in &lap_action_nodes {
        screen_groups.push(ScreenGroupMeta {
            node,
            bounds_node: None,
            name: name.into(),
            ancestors: builder.ancestors(node),
            anchor: Some("center"),
            requirement: Requirement::Optional,
        });
    }
    let countdown = builder.first_named("start@zz");
    let pause = builder.first_named("pause");
    let presentation_nodes = HudPresentationNodes {
        screen: Some(screen),
        pause,
        cancel: pause.and_then(|parent| builder.find_under(parent, "cancelButton")),
        countdown,
    };
    let pause_buttons = crate::presentation::PauseButtons {
        retry: pause.and_then(|parent| builder.find_under(parent, "pauseRetry")),
        leave: pause.and_then(|parent| builder.find_under(parent, "pauseLeave")),
        resume: presentation_nodes.cancel,
    };
    for row in &mut builder.nodes {
        if row["id"].as_u64().is_some_and(|id| pause_buttons.contains(id as u32)) {
            row["meta"]["action"] = true.into();
        }
    }
    if let Some(node) = countdown {
        screen_groups.push(ScreenGroupMeta {
            node,
            bounds_node: None,
            name: "countdown".into(),
            ancestors: builder.ancestors(node),
            anchor: Some("center"),
            requirement: Requirement::Required,
        });
    }

    let slot_frames: Vec<u32> = (0..3)
        .filter_map(|i| builder.first_named(&format!("openkartSlot{i}Frame")))
        .collect();
    let slot_icons: Vec<SlotIconNodes> = (0..3)
        .map(|i| SlotIconNodes {
            locks: crate::slots::LockArt::ALL
                .map(|art| builder.first_named(&format!("openkartSlot{i}_{}", art.asset()))),
            item6: builder.first_named(&format!("openkartSlot{i}Item6")),
            item14: builder.first_named(&format!("openkartSlot{i}Item14")),
            item_disabled6: builder.first_named(&format!("openkartSlot{i}Itemd6")),
            item_disabled14: builder.first_named(&format!("openkartSlot{i}Itemd14")),
            extra_items: slot_item_ids
                .iter()
                .copied()
                .filter(|id| *id <= i32::MAX as u32 && !matches!(*id, 6 | 14))
                .flat_map(|id| {
                    [
                        (
                            id as i32,
                            builder.first_named(&format!("openkartSlot{i}Item{id}")),
                        ),
                        (
                            crate::slots::disabled_key(id as i32),
                            builder.first_named(&format!("openkartSlot{i}Itemd{id}")),
                        ),
                    ]
                })
                .filter_map(|(item, node)| node.map(|node| (item, node)))
                .collect(),
        })
        .collect();
    let rank_board = (modern_layout && !observer).then(|| builder.first_named("rankboard")).flatten();
    let overlay_nodes = OverlayNodes {
        slot_frames,
        slot_icons,
        slot_background: None,
        countdown,
        rank_number: rank_board.and_then(|board| builder.find_under(board, "myrank")),
        rank_suffix: rank_board.and_then(|board| builder.find_under(board, "st")),
    };
    let pack_nodes = PackNodes {
        lap: lap_node,
        total_lap: total_lap_node,
        time: time_nodes,
        best: best_nodes,
        speed_text,
        speed_hand,
        mq_gauge,
        classic_rank,
        finish_panel,
        result_panel,
        result_times,
        new_record,
        result_time,
        result_best,
    };

    let mut images =
        crate::assets::overlay_images_with_items(&slot_frame, modern_layout, slot_item_ids);
    if modern_layout && ghost_count == 0 {
        images.retain(|image| !matches!(image.token.as_str(), "big_num" | "st"));
    }
    let core_nodes = [
        pack_nodes.lap,
        pack_nodes.total_lap,
        pack_nodes.speed_text,
        pack_nodes.time[0],
        pack_nodes.time[1],
        pack_nodes.time[2],
    ];
    for (node, component) in core_nodes.into_iter().zip([
        "lap",
        "total lap",
        "speed",
        "minutes",
        "seconds",
        "milliseconds",
    ]) {
        if observer && component == "speed" {
            continue;
        }
        if node.is_none() && (component != "total lap" || !combined_lap) {
            return Err(format!("{stage_path}: required HUD {component} node missing").into());
        }
    }
    if room_stage.is_none() && result_time.iter().chain(&result_best).any(Option::is_none) {
        return Err(format!("{stage_path}: required result timing digits missing").into());
    }
    let required_nodes: Vec<_> = core_nodes
        .into_iter()
        .chain(pack_nodes.best)
        .chain(result_time)
        .chain(result_best)
        .chain([
            pack_nodes.speed_hand,
            pack_nodes.mq_gauge,
            pack_nodes.classic_rank,
        ])
        .flatten()
        .collect();
    let rows: BTreeMap<_, _> = builder
        .nodes
        .iter()
        .map(|row| (row["id"].as_u64().unwrap() as u32, row))
        .collect();
    let toggled = [
        minimap_node,
        finish_panel,
        result_panel,
        result_times,
        overlay_nodes.countdown,
    ];
    let required_groups: BTreeSet<_> = screen_groups
        .iter()
        .filter(|group| group.requirement == Requirement::Required)
        .map(|group| group.node)
        .chain(toggled.into_iter().flatten())
        .chain([gauge, timer, best_timer].into_iter().flatten())
        .collect();
    let mut required_sources = BTreeMap::new();
    for (&id, &row) in &rows {
        let visible_subtree = builder
            .ancestors(id)
            .iter()
            .rev()
            .take_while(|&&ancestor| {
                row_attr(rows[&ancestor], "visible") != Some("false")
                    || toggled.contains(&Some(ancestor))
            })
            .any(|ancestor| required_groups.contains(ancestor));
        let template = row_attr(row, "hudSourceTemplate").unwrap_or(&stage_path);
        if !visible_subtree && !required_nodes.contains(&id) && art.solo_boost_template != Some(template) {
            continue;
        }
        let widget = row_attr(row, "name")
            .or_else(|| row["kind"].as_str())
            .unwrap_or("widget");
        let frame = row_attr(row, "frame").and_then(|name| {
            frames_xml.as_ref()?["children"]
                .as_array()?
                .iter()
                .find(|frame| frame["name"] == name)
        });
        let frame_document = frame.map(|frame| json!({"children": [frame]}));
        let own = collect_asset_tokens(std::slice::from_ref(row), None);
        let frame_parts = collect_asset_tokens(&[], frame_document.as_ref());
        let frame_template = frame
            .and_then(|frame| xml_attr(frame, "hudSourceTemplate"))
            .unwrap_or(template);
        for (token, template) in own
            .into_iter()
            .map(|token| (token, template))
            .chain(frame_parts.into_iter().map(|token| (token, frame_template)))
        {
            if images
                .iter()
                .any(|image| image.token.eq_ignore_ascii_case(&token))
            {
                continue;
            }
            required_sources
                .entry(token.to_ascii_lowercase())
                .or_insert_with(|| AuthoredSource {
                    layout,
                    widget: widget.into(),
                    template: template.into(),
                    token,
                });
        }
    }
    let mut asset_tokens = collect_asset_tokens(&builder.nodes, frames_xml.as_ref());
    for row in builder.nodes.iter().filter(|row| {
        row["id"]
            .as_u64()
            .is_some_and(|id| pause_buttons.contains(id as u32))
    }) {
        for token in openkart_native_ui::tree_source::state_icon_tokens(row)
            .into_iter()
            .flatten()
        {
            if !asset_tokens.contains(&token) {
                asset_tokens.push(token);
            }
        }
    }
    if early_monocoque {
        if let Some(close) = presentation_nodes.cancel.and_then(|id| rows.get(&id)) {
            if let Some(stem) = row_attr(close, "autoLoadImage").filter(|stem| !stem.is_empty()) {
                let template = row_attr(close, "hudSourceTemplate").unwrap_or(&stage_path);
                for state in 1..=4 {
                    let token = openkart_native_ui::tree_source::image_state(stem, state);
                    required_sources.insert(token.to_ascii_lowercase(), AuthoredSource {
                        layout,
                        widget: pause_menu::CLOSE_NAME.into(),
                        template: template.into(),
                        token: token.clone(),
                    });
                    if !asset_tokens.contains(&token) {
                        asset_tokens.push(token);
                    }
                }
            }
        }
    }
    let optional_sources = asset_tokens
        .iter()
        .map(|token| token.to_ascii_lowercase())
        .filter(|token| !required_sources.contains_key(token))
        .filter(|token| {
            !images
                .iter()
                .any(|image| image.token.as_str() == token.as_str() && image.requirement == Requirement::Required)
        })
        .collect();
    let skin = if unified_legacy {
        json!({
            "widgetFrames": {
                "CaptionWindow": "CaptionWindow", "TextButton": "TextButton",
                "Edit": "Edit", "PlaneCheckButton": "PlaneCheckButton", "ToolTipWindow": "Tooltip"
            },
            "frameAliases": {"BlueToolTip":"Tooltip", "GrayBorderToolTip":"Tooltip"},
            "missingFrameFallback": "NoFrameWarn",
            "fontStyleFallback": true,
            "comboRespectsShowFlag": true,
        })
    } else if themed_legacy && frames_xml.as_ref().is_some_and(|xml| has_frame(xml, "NoFrameWarn")) {
        json!({"missingFrameFallback": "NoFrameWarn"})
    } else {
        Value::Null
    };
    let source = json!({
        "root": root_id,
        "sourceRows": true,
        "coordinateSpace": {"width": logical_size[0] as u32, "height": logical_size[1] as u32},
        "resources": {
            "frames": frames_xml.unwrap_or(Value::Null),
            "skin": skin,
            "assets": {},
        },
        "defaults": {},
        "nodes": builder.nodes,
    });
    Ok(HudUiDocument {
        slots,
        slot_style,
        stage_path,
        solo_boost_template,
        images,
        required_sources,
        optional_sources,
        source,
        roots,
        logical_size,
        combined_lap,
        minimap_node,
        minimap_ancestors,
        classic_row_gap: if unified_legacy { 6. } else { 10. },
        has_rank_rows,
        classic_rank_list,
        classic_rank_digit_ancestors,
        asset_tokens,
        pack_nodes,
        overlay_nodes,
        lap_action_nodes,
        screen_groups,
        presentation_nodes,
        pause_buttons,
        modern_layout,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::AuthoredAssetError;

    #[test]
    fn rank_counts_follow_the_roster_and_authored_slash() {
        let panel = |name| hud_xml_node("CharPanel", &[("name", name)], vec![]);
        for ghosts in [0, 1, 4] {
            let mut early = hud_xml_node("Container", &[("name", "rankboard")], vec![panel("myrank")]);
            let original = early.clone();
            bind_classic_count(&mut early, ghosts);
            assert_eq!(early, original);

            let mut wide = early;
            wide["children"].as_array_mut().unwrap().push(panel("riderCount"));
            bind_classic_count(&mut wide, ghosts);
            let count = find_xml_mut(&mut wide, "riderCount").unwrap();
            assert_eq!(xml_attr(count, "text"), Some(format!("/{}", ghosts + 1).as_str()));

            let board = modern_rank_board(ghosts, || {
                assert_ne!(ghosts, 0);
                let slash = hud_xml_node("Panel", &[("texture", "diagonal")], vec![]);
                let children = vec![panel("myrank"), panel("st"), slash, panel("riderCount")];
                Ok(Some((RANK_TEMPLATE.into(), hud_xml_node("Container", &[], children))))
            }).unwrap();
            assert_eq!(board.is_some(), ghosts > 0);
            if let Some(board) = board {
                let nodes = board["children"].as_array().unwrap();
                assert_eq!(xml_attr(&nodes[0], "name"), Some("myrank"));
                assert_eq!(xml_attr(&nodes[1], "name"), Some("st"));
                assert_eq!(xml_attr(&nodes[2], "texture"), Some("diagonal"));
                assert_eq!(xml_attr(&nodes[3], "text"), Some((ghosts + 1).to_string().as_str()));
            }
        }
    }

    #[test]
    fn p3563_vehicle_art_selects_the_authored_slot_and_boost_families() {
        use crate::retained_boost::{
            BASE_SOLO_TEMPLATE, NINE_SOLO_TEMPLATE, TRANSFORMER_SOLO_TEMPLATE,
        };

        for (tachometer, item_slot, boost_gauge, slot, boost) in [
            (None, "", "", "normal", Some(BASE_SOLO_TEMPLATE)),
            (Some("gui_/tachometer/bike/tacho.bml"), "", "", "normal", Some(BASE_SOLO_TEMPLATE)),
            (Some("gui_/tachometer/ht/tacho.bml"), "ht", "ht", "normal", Some(BASE_SOLO_TEMPLATE)),
            (Some("gui_/tachometer/nine/tacho.bml"), "", "", "nine", Some(NINE_SOLO_TEMPLATE)),
            (Some("gui_/tachometer/nine_lodi/tacho.bml"), "", "", "nine_lodi", Some(NINE_SOLO_TEMPLATE)),
            (Some("gui_/tachometer/dual/tacho.bml"), "", "", "dual", None),
            (Some("gui_/tachometer/v1/tacho.bml"), "", "", "v1", None),
            (Some("gui_/tachometer/v1_exceed/tacho.bml"), "", "", "v1", None),
            (Some("gui_/tachometer/Xun/tacho.bml"), "", "", "v2", None),
            (None, "transformer", "", "transformer", Some(BASE_SOLO_TEMPLATE)),
        ] {
            let art = VehicleHudArt::modern(tachometer, item_slot, boost_gauge);
            assert_eq!(art.slot_frame, Some(slot), "{tachometer:?}");
            assert_eq!(art.solo_boost_template, boost, "{tachometer:?}");
        }

        for folder in ["\u{b514}\u{c149}\u{d2f0}\u{cf58}", "\u{c624}\u{d1a0}\u{bd07}"] {
            let template = crate::tachometer::template("MqTacho", folder, 5).unwrap();
            let art = VehicleHudArt::modern(Some(&template), "", "");
            assert_eq!(art.slot_frame, Some("transformer"));
            assert_eq!(art.solo_boost_template, Some(TRANSFORMER_SOLO_TEMPLATE));
        }
    }

    #[test]
    fn p2626_vehicle_art_keeps_a_separate_solo_boost_and_selects_transformer_frame() {
        use crate::retained_boost::{BASE_SOLO_TEMPLATE, NINE_SOLO_TEMPLATE};
        assert_eq!(
            VehicleHudArt::p2626(Some("gui_/tachometer/nine/tacho.bml")).solo_boost_template,
            Some(NINE_SOLO_TEMPLATE)
        );
        assert_eq!(
            VehicleHudArt::p2626(Some("stage_/speedIndiGame/tachometer.bml"))
                .solo_boost_template,
            Some(BASE_SOLO_TEMPLATE)
        );
        assert_eq!(
            p2626_slot_frame_index("stage_/speedIndiGame/tachometer디셉티콘.bml"),
            Some(7)
        );
        assert_eq!(
            p2626_slot_frame_index("stage_/speedIndiGame/tachometer오토봇.bml"),
            Some(7)
        );
    }

    #[test]
    fn x_dashboard_nearest_aliases_cover_six_masks_in_the_selected_template() {
        let row = |name, template| json!({"kind":"Graduation", "attrs":[
            ["name",name], ["hudSourceTemplate", template], ["texture","ui/X.webp"],
        ]});
        let mut source = json!({"nodes":[
            row("indiBoostMask1", "selected"), row("indiBoostMask2", "selected"),
            row("indiBoostMask3", "selected"), row("teamBoostMask1", "selected"),
            row("teamBoostMask2", "selected"), row("teamBoostMask3", "selected"),
            row("teamBoostMask4", "selected"), row("indiBoostMask2", "foreign"),
        ]});
        let aliases = dashboard_paint_metadata(&mut source, "selected").unwrap();
        assert_eq!(aliases.len(), 2);
        assert_eq!(aliases[0].source_key, "ui/x.webp");
        assert_eq!(aliases[0].filter, 1003);
        assert_eq!(aliases[0].address_mode, 1001);
        assert_eq!((aliases[1].filter, aliases[1].address_mode), (1003, 1000));
        let rows = source["nodes"].as_array().unwrap();
        for row in &rows[..6] {
            assert_eq!(row["meta"]["imageAliases"]["ui/X.webp"], "hud-nearest:ui/x.webp");
            assert_eq!(row_attr(row, "hudDepthMask"), Some("true"));
        }
        assert_eq!(rows[6]["meta"]["skipPaint"], false);
        assert_eq!(rows[6]["meta"]["imageAliases"]["ui/X.webp"], "hud-repeat:ui/x.webp");
        assert_eq!(row_attr(&rows[6], "hudDepthMask"), None);
        assert!(rows[7]["meta"].is_null());
    }

    fn fixture_document(
        pack: &str,
        modern: bool,
        gauge: bool,
    ) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
        fixture_document_with_legacy_frames(pack, modern, gauge, None)
    }

    fn fixture_document_with_legacy_frames(
        pack: &str,
        modern: bool,
        gauge: bool,
        localized_frames: Option<(&str, bool)>,
    ) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
        let panel = |name| hud_xml_node("Panel", &[("name", name)], vec![]);
        let time = |name| {
            hud_xml_node(
                "Container",
                &[
                    ("name", name),
                    ("windowRect", "0 0 180 25"),
                    ("texture", "clock_bg"),
                ],
                vec![
                    panel("min"),
                    panel("sec"),
                    panel("mil"),
                    hud_xml_node(
                        "Panel",
                        &[("name", "clock_trim"), ("texture", "trim")],
                        vec![],
                    ),
                    hud_xml_node(
                        "Panel",
                        &[
                            ("name", "hidden_trim"),
                            ("texture", "unused"),
                            ("visible", "false"),
                        ],
                        vec![],
                    ),
                ],
            )
        };
        let dial = || {
            hud_xml_node("Container", &[("name", "tachometer")], {
                let mut children = vec![panel("kmh")];
                if gauge {
                    children.push(hud_xml_node(
                        "Panel",
                        &[
                            ("name", if modern { "speedGauge" } else { "hand" }),
                            ("texture", "dial"),
                        ],
                        vec![],
                    ));
                }
                children
            })
        };
        build_hud_ui_document(
            pack,
            |paths| {
                let path = &paths[0];
                let tree = if let Some((frame_path, _)) =
                    localized_frames.filter(|(frame_path, _)| paths.iter().any(|path| path == frame_path))
                {
                    let frame = if frame_path.starts_with("gui_/revolution/") {
                        "DefaultCaptionWindow"
                    } else {
                        "CaptionWindow"
                    };
                    return Ok(Some((
                        frame_path.to_owned(),
                        hud_xml_node("Frames", &[], vec![hud_xml_node(frame, &[], vec![])]),
                    )));
                } else if path.ends_with("slot_template.bml") {
                    let slot = |kind| {
                        hud_xml_node(
                            "Slot",
                            &[
                                ("type", kind),
                                ("rc", "0 0 40 40"),
                                ("uvRc", "0 0 40 40"),
                                ("adjustValue", "0"),
                            ],
                            vec![],
                        )
                    };
                    hud_xml_node("Slots", &[], vec![slot("1"), slot("2")])
                } else if path.ends_with("slot_frameResource.bml") {
                    hud_xml_node(
                        "Frames",
                        &[],
                        vec![hud_xml_node(
                            "Panel",
                            &[("name", "normal"), ("texture", "slot")],
                            vec![],
                        )],
                    )
                } else if path.ends_with("tachometer.bml") {
                    dial()
                } else if path.ends_with("speedIndiGame/timeInfo@zz.bml") {
                    hud_xml_node("Container", &[], vec![time("timeinfo"), time("bestinfo")])
                } else if path.ends_with("speedIndiGame/action2d@zz.bml") {
                    hud_xml_node(
                        "Container",
                        &[],
                        vec![hud_xml_node(
                            "ControlWindow",
                            &[("name", "start@zz"), ("visible", "false")],
                            vec![hud_xml_node(
                                "TonCharPanel",
                                &[("texture", "s_03@zz")],
                                vec![],
                            )],
                        )],
                    )
                } else if path.contains("timeAttack/") {
                    let mut children = if localized_frames.is_some_and(|(_, combined)| combined) {
                        vec![hud_xml_node("CharPanel", &[("name", "myLap"), ("text", "0/0")], vec![])]
                    } else {
                        vec![panel("myLap"), panel("totalLap")]
                    };
                    if modern {
                        children.push(hud_xml_node(
                            "Container",
                            &[("name", "resultPanel")],
                            vec![time("timeinfo"), time("bestinfo")],
                        ));
                    } else {
                        children.extend([dial(), time("timeinfo"), time("bestinfo")]);
                    }
                    let mut stage = vec![hud_xml_node("Container", &[("name", "ScreenUI")], children)];
                    if pack == "p2626" {
                        stage.push(hud_xml_node("Panel", &[], vec![hud_xml_node(
                            "CaptionWindow", &[("caption", "#sb(menu)")], vec![hud_xml_node(
                                "ImageButton", &[("name", "cancelButton"), ("autoLoadImage", "close_")], vec![],
                            )],
                        )]));
                    }
                    hud_xml_node("Window", &[], stage)
                } else {
                    return Ok(None);
                };
                let path = if localized_frames.is_some() && path.ends_with("/stage_window.bml") {
                    paths.iter().find(|path| path.ends_with("/stage_window@zz.bml")).unwrap()
                } else {
                    path
                };
                Ok(Some((path.clone(), tree)))
            },
            modern,
        )
    }

    #[test]
    fn localized_legacy_hud_reads_window_and_frame_layout_from_the_pack() {
        for (frame_path, combined, size) in [
            ("gui_/revolution/frame.bml", false, [800., 600.]),
            ("gui_/revolution/frame.bml", true, [800., 600.]),
            ("gui_/frame/frame.bml", true, [1024., 768.]),
        ] {
            let doc = fixture_document_with_legacy_frames(
                "fixture", false, true, Some((frame_path, combined)),
            )
            .unwrap();
            assert_eq!(doc.stage_path, "stage_/timeAttack/stage_window@zz.bml");
            assert_eq!(doc.logical_size, size);
            assert_eq!(doc.combined_lap, combined);
            assert_eq!(doc.pack_nodes.total_lap.is_none(), combined);
        }
    }

    #[test]
    fn pause_text_resolves_the_authored_locale_and_falls_back_per_key() {
        let mut doc = fixture_document("fixture", false, true).unwrap();
        let rows = doc.source["nodes"].as_array_mut().unwrap();
        let first = rows.len();
        let labels = [
            ("pauseCaption", "caption", "#sb(menu)"),
            ("pauseRetry", "stateText", "#sb(retry)"),
            ("pauseLeave", "stateText", "#sb(goToMenu)"),
        ];
        for (name, field, key) in labels {
            rows.push(json!({"attrs": [["name", name], [field, key]], "meta": {}}));
        }
        let entry = |key, text| hud_xml_node("k", &[("n", key)], vec![
            hud_xml_node("m", &[("c", "us"), ("v", text)], vec![]),
        ]);
        let mut load = |paths: &[String]| {
            let path = &paths[0];
            let entries = if path.starts_with("etc/") {
                vec![entry("menu", "Menu"), entry("retry", "Base retry")]
            } else {
                vec![entry("retry", "Stage retry")]
            };
            Ok(Some((path.clone(), hud_xml_node("StringBag", &[], entries))))
        };
        let sources = doc.bind_pause_text("en", "cn", &mut load).unwrap();
        assert!(sources["pauseCaption"].starts_with("etc/"));
        assert!(sources["pauseRetry"].ends_with("stage_stringBag@zz.bml"));
        assert!(!sources.contains_key("pauseLeave"));
        assert_eq!(doc.source["nodes"][first]["meta"]["displayText"], "Menu");
        assert_eq!(doc.source["nodes"][first + 1]["attrs"][1][1], "Stage retry");
        assert_eq!(doc.source["nodes"][first + 1]["meta"]["displayText"], "Stage retry");
        assert_eq!(doc.source["nodes"][first + 2]["meta"]["displayText"], "");
    }

    #[test]
    fn pause_uses_string_bag_roles_and_the_authored_icon_variants() {
        for label in ["stateText", "text"] {
            let popup = |caption, button| {
                hud_xml_node(
                    "Container",
                    &[],
                    vec![
                        hud_xml_node("CaptionWindow", &[("caption", caption)], vec![]),
                        hud_xml_node(
                            "StateButton",
                            &[(label, "#sb(retry)"), ("iconSet", button)],
                            vec![],
                        ),
                    ],
                )
            };
            let mut root = hud_xml_node(
                "Window",
                &[],
                vec![popup("#sb(other)", "other@zz"), popup("#sb(menu)", "again@zz")],
            );
            let pause = pause_popup_mut(&mut root).unwrap();
            let retry = pause_button_mut(pause, label, "#sb(retry)").unwrap();
            let mut builder = FlatTreeBuilder::new();
            builder.emit(retry, None);
            assert_eq!(
                openkart_native_ui::tree_source::state_icon_tokens(&builder.nodes[0])
                    .map(|token| token.unwrap()),
                ["again_1@zz", "again_2@zz", "again_3@zz", "again_4@zz"]
            );
            assert!(pause_button_mut(pause, label, "#sb(goToMenu)").is_none());
        }
    }

    #[test]
    fn p2626_uses_monocoque_race_canvas_and_classic_slot_geometry() {
        let early = fixture_document("p2626", true, true).unwrap();
        let later = fixture_document("p3553", true, true).unwrap();
        assert_eq!(early.logical_size, [1024.0, 768.0]);
        assert_eq!(early.slots, SlotDefinitions::classic());
        assert_eq!(early.slot_style, SlotStyle::Classic);
        assert!(early.pause_buttons.resume.is_some());
        for state in 1..=4 {
            let token = format!("close_{state}");
            assert!(early.asset_tokens.contains(&token));
            assert_eq!(early.required_sources[&token].widget, "cancelButton");
        }
        assert_eq!(later.logical_size, [1024.0, 768.0]);
        assert_eq!(later.slot_style, SlotStyle::Modern);
        assert_eq!(p2626_slot_frame_index("gui_/tachometer/nine/tacho.bml"), Some(8));
        assert_eq!(p2626_slot_frame_index("gui_/tachometer/nine_lodi/tacho.bml"), Some(9));
        assert_eq!(p2626_slot_frame_index("gui_/tachometer/dual/tacho.bml"), Some(10));
    }

    #[test]
    fn gauge_and_visible_panel_subtree_are_required_in_both_layouts() {
        for (pack, modern, layout, gauge, template) in [
            (
                "P3563",
                true,
                "Monocoque",
                "speedGauge",
                "stage_/speedIndiGame/tachometer.bml",
            ),
            (
                "P872",
                false,
                "Classic2009",
                "speed hand",
                "stage_/timeAttack/stage_window.bml",
            ),
        ] {
            let error = fixture_document(pack, modern, false).err().unwrap();
            let error = error
                .downcast_ref::<AuthoredAssetError>()
                .unwrap_or_else(|| panic!("{error}"));
            assert_eq!(error.pack, pack);
            assert_eq!(error.source.layout, layout);
            assert_eq!(error.source.widget, gauge);
            assert_eq!(error.source.template, template);

            let doc = fixture_document(pack, modern, true).unwrap();
            assert!(doc.required_sources.contains_key("dial"));
            assert!(doc.required_sources.contains_key("clock_bg"));
            assert_eq!(doc.required_sources.contains_key("s_03@zz"), modern);
            assert!(doc.optional_sources.contains("unused"));
            let trim = &doc.required_sources["trim"];
            let error = trim.resolve::<u32>(pack, Ok(None)).unwrap_err();
            assert_eq!(error.pack, pack);
            assert_eq!(error.source.layout, layout);
            assert_eq!(error.source.widget, "clock_trim");
            assert_eq!(error.source.token, "trim");
            assert_eq!(error.source.template, doc.stage_path);
        }
    }

    #[test]
    fn missing_and_malformed_required_templates_report_authored_paths() {
        for (modern, expected) in [
            (true, "item/slot/slot_template.bml"),
            (false, "stage_/timeAttack/stage_window.bml"),
        ] {
            let missing = build_hud_ui_document("fixture", |_| Ok(None), modern)
                .err()
                .unwrap();
            assert!(missing.to_string().contains(expected), "{missing}");
            let malformed = build_hud_ui_document(
                "fixture",
                |candidates| Err(format!("{}: truncated BML", candidates[0])),
                modern,
            )
            .err()
            .unwrap()
            .to_string();
            assert!(
                malformed.contains(expected) && malformed.contains("truncated BML"),
                "{malformed}"
            );
        }
    }

    #[test]
    fn malformed_required_classic_result_geometry_does_not_disappear() {
        let mut root = hud_xml_node(
            "Window",
            &[],
            vec![
                hud_xml_node(
                    "Container",
                    &[("name", "bestinfo"), ("windowRect", "0 0 180 25")],
                    Vec::new(),
                ),
                hud_xml_node(
                    "Container",
                    &[("name", "timeinfo"), ("windowRect", "incomplete")],
                    Vec::new(),
                ),
            ],
        );
        let err = classic_finish_overlays(&mut root, 800.).unwrap_err();
        assert!(err.contains("timeinfo windowRect"), "{err}");
    }
}
