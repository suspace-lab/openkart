//! Fold scenario controls into the retained race ScreenUI. Keep the source
//! textures, glyph metrics and localized art in the pack.
use super::{document, rows, Client, Mission};
use openkart_native_ui::{
    host_tree::{find_xml_mut, set_xml_attr, xml_attr},
    raster::FontBank,
};
use openkart_race_hud::document::row_attr;
use openkart_rules::lifecycle_rules::checkpoint::CheckpointPopup;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

// P3563 C92BB0 latches red. C9D0A0 clears it after a checkpoint bonus.
fn warning(kind: &str, remaining: u32, latched: bool) -> bool {
    match kind {
        "AiKart" => remaining <= 5000,
        "CheckpointTimeAttack" | "CheckpointMaxSpeed" => remaining <= 11000,
        _ => latched || remaining <= 11000,
    }
}

fn named<'a>(root: &'a mut Value, name: &str) -> Result<&'a mut Value, String> {
    find_xml_mut(root, name).ok_or_else(|| format!("Missing scenario HUD node {name}"))
}

const ATTACK_HINTS: [(&str, &str); 2] = [("rocket", "storyRocket"), ("booster", "storyBooster")];

// The scenario label mirrors the slot's itemDesc. Prepare each face with
// its own glyph advances, so a pickup only needs to change visibility.
fn attack_hints(
    client: &mut Client<'_>,
    root: &mut Value,
    windows: &mut Vec<Value>,
) -> Result<(), String> {
    let screen = named(root, "ScreenUI")?;
    let template = rows(screen, "Window")
        .find(|w| rows(w, "Label").any(|l| xml_attr(l, "name") == Some("itemDescScenarioDesc")))
        .ok_or("missing attack description window")?;
    let bag = document(client, "etc_/itemDescList.xml")?;
    let locale = client.region().to_ascii_lowercase();
    for (item, panel) in ATTACK_HINTS {
        let key = format!("{item}_desc");
        let Some(text) = rows(&bag, "k")
            .find(|r| xml_attr(r, "n") == Some(&key))
            .and_then(|k| rows(k, "m").find(|m| xml_attr(m, "c") == Some(&locale)))
            .and_then(|m| xml_attr(m, "v"))
            .filter(|s| !s.trim().is_empty())
        else {
            continue;
        };
        let mut window = template.clone();
        set_xml_attr(&mut window, "name", panel);
        let label = named(&mut window, "itemDescScenarioDesc")?;
        set_xml_attr(label, "name", &format!("{panel}Text"));
        set_xml_attr(label, "text", &text.replace('|', "\n"));
        windows.push(window);
    }
    Ok(())
}

pub(crate) fn windows(client: &mut Client<'_>, mission: &Mission) -> Result<Vec<Value>, String> {
    let report = &mission.report;
    let mut windows = Vec::new();
    if mission.screen_image {
        let mut stage = document(client, "stage_/snDriveGame/mq_window@zz.bml")?;
        for name in ["screenImg_1920", "screenImg_1600"] {
            windows.push(named(&mut stage, name)?.take());
        }
    }
    if report.limit_ms.is_some() {
        let mut clock = document(client, "stage_/speedIndiGame/missionTimer.bml")?;
        // Avoid solo's hidden lefttimeinfo and its elapsed-time digit bindings.
        set_xml_attr(&mut clock, "name", "storyClock");
        for name in ["lefttime", "lefttimered"] {
            let face = named(&mut clock, name)?;
            for part in ["min", "sec", "mil"] {
                set_xml_attr(named(face, part)?, "name", &format!("story{name}{part}"));
            }
            set_xml_attr(face, "name", &format!("story{name}"));
        }
        windows.push(clock);
    }
    let (stage, panels): (_, &[&str]) = match report.kind.as_str() {
        "Tracing" | "Escape" => ("snDriveGame", &["tracingPanel"]),
        "CheckpointTimeAttack" => ("snCheckPoint", &["timeCheckPanel"]),
        "CheckpointMaxSpeed" => ("snCheckPoint", &["chSpeedPanel", "okSpeedPanel"]),
        "ItemAttack" => ("snItemAttackGame", &[]),
        "ItemAttackCheckPoint" => ("snItemAttackGame", &["timeCheckPanel"]),
        _ => ("", &[]),
    };
    if !stage.is_empty() {
        let mut root = document(client, &format!("stage_/{stage}/mq_window@zz.bml"))?;
        if stage == "snItemAttackGame" {
            attack_hints(client, &mut root, &mut windows)?;
        }
        for name in panels {
            let mut panel = named(&mut root, name)?.take();
            // Localized scenario boards live in the locale archive, outside
            // the ordinary stage roots. The shared digits stay in common.
            let label = named(&mut panel, &name.replace("Panel", "Text"))?;
            let texture = xml_attr(label, "texture").ok_or("Missing scenario panel texture")?;
            if let Some(base) = texture.strip_suffix("@zz") {
                let locale = client.region().to_ascii_lowercase();
                let path = format!("zeta_/{locale}/stage/common/{base}@{locale}.png");
                if client.find_exact(&path)?.is_some() {
                    set_xml_attr(label, "texture", &path);
                }
            }
            windows.push(panel);
        }
    }
    if let Some(limit) = report.collision_limit.filter(|&n| n > 0) {
        let mut panel = document(client, "stage_/speedIndiGame/collisionMission.bml")?;
        let bag = document(client, "stage_/snDriveGame/stage_stringBag.bml")?;
        let locale = client.region().to_ascii_lowercase();
        let text = rows(&bag, "k")
            .find(|r| xml_attr(r, "n") == Some("collide"))
            .and_then(|k| rows(k, "m").find(|m| xml_attr(m, "c") == Some(&locale)))
            .and_then(|m| xml_attr(m, "v"))
            .ok_or("Missing scenario collision text")?;
        set_xml_attr(&mut panel, "name", "storyCollision");
        set_xml_attr(&mut panel, "visible", "true");
        set_xml_attr(named(&mut panel, "count")?, "name", "storyHits");
        let label = named(&mut panel, "missionText")?;
        set_xml_attr(label, "name", "storyGoal");
        set_xml_attr(label, "text", &text.replace("%d", &limit.to_string()));
        windows.push(panel);
    }
    Ok(windows)
}

#[derive(Default)]
pub(crate) struct Panels {
    red: bool,
    generation: Option<u32>,
    nodes: HashMap<String, u32>,
    values: HashMap<(u32, &'static str), String>,
}

impl Panels {
    pub(crate) fn bind(source: &mut Value, fonts: &FontBank) -> Result<Self, String> {
        let mut panels = Self::default();
        for row in source["nodes"].as_array_mut().ok_or("Missing HUD nodes")? {
            let Some(name) = row_attr(row, "name") else {
                continue;
            };
            if matches!(name, "storyGoal" | "storyRocketText" | "storyBoosterText") {
                let text = row_attr(row, "text").unwrap_or_default().to_owned();
                let face = row_attr(row, "textRender").unwrap_or("outline");
                let (font, metrics) = [face, "outline"]
                    .into_iter()
                    .find_map(|f| fonts.text_metrics(f, &text).map(|m| (f.to_owned(), m)))
                    .ok_or("Missing scenario label font")?;
                for attr in row["attrs"]
                    .as_array_mut()
                    .ok_or("Missing label attributes")?
                {
                    if attr[0] == "textRender" {
                        attr[1] = font.clone().into();
                    }
                }
                row["meta"]["font"] = metrics;
                row["meta"]["displayText"] = text.into();
            } else if name.starts_with("screenImg_")
                || name.starts_with("story")
                || matches!(
                    name,
                    "tracingPanel"
                        | "tracingLeft"
                        | "timeCheckPanel"
                        | "timeCheckLeft"
                        | "chSpeedPanel"
                        | "chSpeed"
                        | "okSpeedPanel"
                        | "okSpeed"
                )
            {
                panels.nodes.insert(
                    name.to_owned(),
                    row["id"].as_u64().ok_or("Invalid story HUD node")? as u32,
                );
            }
        }
        Ok(panels)
    }

    pub(crate) fn update(&mut self, mission: &Mission, now: u32) {
        let r = &mission.report;
        let mut set = |name: &str, attr, value| {
            if let Some(&id) = self.nodes.get(name) {
                self.values.insert((id, attr), value);
            }
        };
        if let Some(items) = &r.items {
            for (item, panel) in ATTACK_HINTS {
                let held = items.inventory.first().is_some_and(|name| name == item);
                set(panel, "visible", (held && r.passed.is_none()).to_string());
            }
        }
        if let Some(limit) = r.limit_ms {
            let left = limit.saturating_sub(r.finish_ms.unwrap_or(now));
            let generation = mission.last_tick.map(|t| t.0);
            let red = warning(&r.kind, left, self.red && self.generation == generation);
            self.generation = generation;
            self.red = red;
            set("storylefttime", "visible", (!red).to_string());
            set("storylefttimered", "visible", red.to_string());
            let face = if red {
                "storylefttimered"
            } else {
                "storylefttime"
            };
            for (part, value) in [
                ("min", left / 60000),
                ("sec", left / 1000 % 60),
                ("mil", left / 10 % 100),
            ] {
                set(&format!("{face}{part}"), "text", format!("{value:02}"));
            }
        }
        set(
            "tracingPanel",
            "visible",
            r.distance_m.is_some().to_string(),
        );
        if let Some(distance) = r.distance_m {
            set("tracingLeft", "text", (distance as u32).to_string());
        }
        if let Some(limit) = r.collision_limit {
            set(
                "storyHits",
                "text",
                limit.saturating_sub(r.collisions).to_string(),
            );
        }
        if let Some(cp) = &mission.checkpoint {
            let mut time = false;
            let mut speed = false;
            match cp.visible_popup(now.into()) {
                Some(CheckpointPopup::Time { value, .. }) => {
                    time = true;
                    set("timeCheckLeft", "text", format!("+{value}"));
                }
                Some(CheckpointPopup::Speed { value, .. }) => {
                    speed = true;
                    set("okSpeed", "text", value.to_string());
                }
                _ => {}
            }
            set("timeCheckPanel", "visible", time.to_string());
            set("okSpeedPanel", "visible", speed.to_string());
            set(
                "chSpeedPanel",
                "visible",
                (!speed && r.passed.is_none() && cp.next_speed().is_some()).to_string(),
            );
            if let Some(goal) = cp.next_speed() {
                set("chSpeed", "text", goal.to_string());
            }
        }
    }

    pub(crate) fn patch(
        &self,
        layout: &openkart_race_hud::display::DisplayLayout,
        pending: &mut HashMap<(u32, &'static str), String>,
        horizontal: &mut BTreeMap<u32, f64>,
    ) {
        let canvas_width = layout.canvas_width;
        // Both authored boards share the same central aperture. Use the
        // smaller one when it can cover the entire logical canvas.
        for (name, visible) in [
            ("screenImg_1920", canvas_width > 1600.),
            ("screenImg_1600", canvas_width <= 1600.),
        ] {
            if let Some(&id) = self.nodes.get(name) {
                pending.insert((id, "visible"), visible.to_string());
                horizontal.insert(id, (canvas_width - layout.ui_logical[0]) / 2.);
            }
        }
        pending.extend(self.values.iter().map(|(&k, v)| (k, v.clone())));
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires OPENKART_P3563_DATA pointing at the CN client"]
fn story_p3563_pack_hud() -> Result<(), String> {
    use crate::{RacePack, Region};
    use openkart_native_ui::host_tree::FlatTreeBuilder;
    let dir = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, _) = RacePack::discover(std::path::Path::new(&dir), Region::Cn, &mut |_| {})?;
    let fonts = crate::host::hud::load_pack_fonts(pack.prepared.as_mut().unwrap(), true)?;
    for id in ["chapter2:3", "chapter_NewChina2:8"] {
        let mut mission = pack.story_mission(id)?;
        assert_eq!(mission.report.limit_ms, None);
        assert!(windows(pack.prepared.as_mut().unwrap(), &mission)?.is_empty());
        mission.report.limit_ms = Some(6000);
        let mut builder = FlatTreeBuilder::new();
        for window in windows(pack.prepared.as_mut().unwrap(), &mission)? {
            builder.emit(&window, None);
        }
        let mut source = serde_json::json!({"nodes":builder.nodes});
        let mut hud = Panels::bind(&mut source, &fonts)?;
        for (now, red) in [(999, "false"), (1000, "true")] {
            hud.update(&mission, now);
            assert_eq!(hud.values[&(hud.nodes["storylefttimered"], "visible")], red);
        }
    }
    for (id, panel) in [
        ("chapter_NewChina2:18", "screenImg_1600"),
        ("chapter_maple:8", "storyClock"),
        ("chapter_NewChina2:5", "tracingPanel"),
        ("chapter1:8", "tracingPanel"),
        ("chapter1:12", "timeCheckPanel"),
        ("chapter2:2", "chSpeedPanel"),
        ("chapter_fengshen:3", "timeCheckPanel"),
        ("chapter_black1:20", "storyRocket"),
    ] {
        let mut mission = pack.story_mission(id)?;
        let mut builder = FlatTreeBuilder::new();
        for window in windows(pack.prepared.as_mut().unwrap(), &mission)? {
            builder.emit(&window, None);
        }
        let mut source = serde_json::json!({"nodes":builder.nodes});
        let mut hud = Panels::bind(&mut source, &fonts)?;
        assert!(hud.nodes.contains_key(panel), "{id}");
        if mission.report.kind.starts_with("ItemAttack") {
            for (name, rocket, booster) in [
                ("rocket", true, false),
                ("", false, false),
                ("booster", false, true),
            ] {
                let items = mission.report.items.get_or_insert_default();
                items.inventory = (!name.is_empty())
                    .then(|| name.into())
                    .into_iter()
                    .collect();
                hud.update(&mission, 100);
                for (panel, visible) in [("storyRocket", rocket), ("storyBooster", booster)] {
                    assert_eq!(
                        hud.values[&(hud.nodes[panel], "visible")],
                        visible.to_string()
                    );
                }
            }
            let row = source["nodes"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|row| row_attr(row, "name") == Some("storyRocketText"))
                .unwrap();
            assert_eq!(row_attr(row, "autoWrap"), Some("true"));
            assert_eq!(row_attr(row, "multiLine"), Some("true"));
            assert_eq!(row_attr(row, "windowSize"), Some("230 56"));
            let long = "按住道具键瞄准前方目标，松开按键发射，命中后继续前进。";
            for attr in row["attrs"].as_array_mut().unwrap() {
                if attr[0] == "text" {
                    attr[1] = long.into();
                }
            }
            let mut single = serde_json::json!({"nodes":[row]});
            Panels::bind(&mut single, &fonts)?;
            let label = &single["nodes"][0]["meta"];
            let lines = openkart_native_ui::tree_paint::wrapped_text(
                label["displayText"].as_str().unwrap(),
                230.,
                false,
                |s| label["font"]["advances"][s].as_f64().unwrap(),
            );
            assert!(lines.len() > 1);
            assert_eq!(lines.concat(), long);
            assert!(lines.len() as u64 * label["font"]["height"].as_u64().unwrap() <= 56);
        }
        assert_eq!(
            mission.hide_minimap,
            matches!(
                id,
                "chapter_NewChina2:18" | "chapter_maple:8" | "chapter_fengshen:3"
            )
        );
        assert_eq!(
            !mission.check_wrong_way,
            matches!(id, "chapter_maple:8" | "chapter_fengshen:3")
        );
        assert_eq!(
            hud.nodes.contains_key("screenImg_1920"),
            id == "chapter_NewChina2:18"
        );
        if mission.screen_image {
            for (width, small) in [(1024, true), (1800, false)] {
                let layout = openkart_race_hud::display::DisplayLayout::from_metrics(
                    [width, 768],
                    1.,
                    [1024., 768.],
                    true,
                );
                let mut pending = HashMap::new();
                let mut horizontal = BTreeMap::new();
                hud.patch(&layout, &mut pending, &mut horizontal);
                for (name, visible) in [("screenImg_1600", small), ("screenImg_1920", !small)] {
                    let node = hud.nodes[name];
                    assert_eq!(pending[&(node, "visible")], visible.to_string());
                    assert_eq!(horizontal[&node], (f64::from(width) - 1024.) / 2.);
                }
            }
        }
        if panel == "tracingPanel" {
            mission.report.distance_m = Some(9.25);
            mission.report.lead_m = Some(-0.16);
            let limit = mission.report.limit_ms.unwrap();
            hud.update(&mission, limit - 11001);
            assert_eq!(hud.values[&(hud.nodes["tracingLeft"], "text")], "9");
            assert_eq!(hud.values[&(hud.nodes["storylefttime"], "visible")], "true");
            hud.update(&mission, limit - 11000);
            assert_eq!(
                hud.values[&(hud.nodes["storylefttimered"], "visible")],
                "true"
            );
            assert_eq!(
                hud.values[&(hud.nodes["storylefttimeredsec"], "text")],
                "11"
            );
        }
    }
    Ok(())
}

#[test]
fn story_warning_boundaries() {
    for kind in [
        "TimeAttack",
        "Shadow",
        "Tracing",
        "Escape",
        "Delivery",
        "CheckpointTimeAttack",
        "CheckpointMaxSpeed",
    ] {
        let mut red = false;
        assert_eq!(
            [11001, 11000, 10999, 11001].map(|ms| {
                red = warning(kind, ms, red);
                red
            }),
            [false, true, true, !kind.starts_with("Checkpoint")]
        );
    }
    assert!(!warning("AiKart", 5001, false));
    assert!(warning("AiKart", 5000, false));
}
