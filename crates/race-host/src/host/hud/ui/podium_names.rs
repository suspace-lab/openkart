//! Screen-space name cards for the riders on the results podium.
use super::{load_bml_xml, DisplayLayout, FontBank, HashMap, Value};
use crate::{assets::Client, desktop::room::Results};
use openkart_native_ui::host_tree::{find_xml_mut, set_xml_attr as set, xml_attr};
use openkart_race_hud::{
    document::{row_attr, HudUiDocument},
    rank::team_color,
};
use serde_json::json;

const ROOT: &str = "gui_/windowTemplate";
const WINDOW: &str = "podium.names";

pub(super) fn is_window(node: &Value) -> bool {
    xml_attr(node, "name") == Some(WINDOW)
}

pub(super) fn window(client: &mut Client<'_>, count: usize) -> Result<Value, String> {
    let path = format!("{ROOT}/riderNames.bml");
    let (_, template) = load_bml_xml(client, std::slice::from_ref(&path))?
        .ok_or_else(|| format!("Missing {path}"))?;
    if xml_attr(&template, "name") != Some("ridernamecard") {
        return Err(format!("Missing ridernamecard in {path}"));
    }
    let mut cards = Vec::with_capacity(count);
    for slot in 0..count {
        let mut card = template.clone();
        set(&mut card, "name", &format!("podium.card.{slot}"));
        set(&mut card, "visible", "false");
        let rider = find_xml_mut(&mut card, "rid").ok_or("Missing podium rider name")?;
        set(rider, "name", &format!("podium.rider.{slot}"));
        set(rider, "literalText", "true");
        set(rider, "textColor", "white");
        set(rider, "textColor2", "black");
        let team = find_xml_mut(&mut card, "team").ok_or("Missing podium team badge")?;
        set(team, "name", &format!("podium.team.{slot}"));
        set(team, "visible", "false");
        let team_color = find_xml_mut(&mut card, "teamColor").ok_or("Missing podium teamColor")?;
        set(team_color, "visible", "false");
        cards.push(card);
    }
    Ok(json!({
        "name": "Container",
        "attributes": [
            {"name": "name", "value": WINDOW},
            {"name": "windowRect", "value": "fullscreen"},
            {"name": "visible", "value": "false"}
        ],
        "children": cards,
        "text": ""
    }))
}

struct Card {
    root: u32,
    rider: u32,
    team: u32,
    size: [f64; 2],
}

pub(in crate::host::hud) struct Bindings {
    root: u32,
    cards: Vec<Card>,
}

fn node_id(row: &Value) -> Result<u32, String> {
    row["id"]
        .as_u64()
        .map(|id| id as u32)
        .ok_or("Missing podium node ID".into())
}

impl Bindings {
    pub(super) fn bind(
        doc: &mut HudUiDocument,
        fonts: &FontBank,
        roster_text: &str,
    ) -> Result<Self, String> {
        doc.roots.push(ROOT.into());
        Self::bind_source(&mut doc.source, fonts, roster_text)
    }

    fn bind_source(
        source: &mut Value,
        fonts: &FontBank,
        roster_text: &str,
    ) -> Result<Self, String> {
        let rows = source["nodes"]
            .as_array_mut()
            .ok_or("Missing podium name nodes")?;
        fn is_named(row: &Value, name: &str) -> bool {
            row_attr(row, "name") == Some(name)
        }
        let root = node_id(
            rows.iter()
                .find(|row| is_named(row, WINDOW))
                .ok_or("Missing podium name window")?,
        )?;
        let mut cards = Vec::new();
        for slot in 0..8 {
            let card = format!("podium.card.{slot}");
            let Some(row) = rows.iter().find(|row| is_named(row, &card)) else {
                break;
            };
            let root = node_id(row)?;
            let rect = row_attr(row, "windowRect").ok_or("Missing podium name bounds")?;
            let bounds = rect
                .split_ascii_whitespace()
                .map(str::parse::<f64>)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            let [left, top, right, bottom] = bounds.as_slice() else {
                return Err("Invalid podium name bounds".into());
            };
            let size = [right - left, bottom - top];
            if !size
                .into_iter()
                .all(|value| value.is_finite() && value > 0.)
            {
                return Err("Invalid podium name size".into());
            }
            let name = format!("podium.rider.{slot}");
            let rider = rows
                .iter_mut()
                .find(|row| is_named(row, &name))
                .ok_or("Missing podium rider label")?;
            let font = row_attr(rider, "textRender").ok_or("Missing podium rider font")?;
            rider["meta"]["font"] = fonts
                .text_metrics(font, roster_text)
                .ok_or_else(|| format!("Missing podium rider font {font}"))?;
            let rider = node_id(rider)?;
            let name = format!("podium.team.{slot}");
            let team = node_id(
                rows.iter()
                    .find(|row| is_named(row, &name))
                    .ok_or("Missing podium team node")?,
            )?;
            cards.push(Card {
                root,
                rider,
                team,
                size,
            });
        }
        Ok(Self { root, cards })
    }

    pub(super) fn patch(
        &self,
        room: &Results,
        layout: &DisplayLayout,
        pending: &mut HashMap<(u32, &'static str), String>,
    ) {
        let mut any_visible = false;
        for (slot, card) in self.cards.iter().enumerate() {
            let mark = room.podium_positions[slot].and_then(|[x, y]| {
                let place = room.rows.iter().find(|row| row.slot == slot)?;
                let [width, height] = card.size;
                let left =
                    x * layout.physical[0] / layout.ratio - layout.origin_x - width * 0.5 - 0.5;
                let top = y * layout.physical[1] / layout.ratio - layout.origin_y - height - 0.5;
                if !(0.0..layout.canvas_width).contains(&left)
                    || !(0.0..layout.canvas_height).contains(&top)
                {
                    return None;
                }
                Some((place, [left, top, left + width, top + height]))
            });
            pending.insert((card.root, "visible"), mark.is_some().to_string());
            let Some((place, [left, top, right, bottom])) = mark else {
                continue;
            };
            any_visible = true;
            pending.insert(
                (card.root, "windowRect"),
                format!("{left} {top} {right} {bottom}"),
            );
            pending.insert((card.rider, "text"), place.name.clone());
            // The team spot is a child of the auto-sized label. It needs
            // the same text for measurement as for drawing.
            pending.insert((card.rider, "layoutText"), place.name.clone());
            pending.insert((card.rider, "displayText"), place.name.clone());
            let color = place.team.and_then(team_color);
            pending.insert((card.team, "visible"), color.is_some().to_string());
            if let Some([r, g, b]) = color {
                pending.insert((card.team, "hudTint"), format!("255 {r} {g} {b}"));
            }
        }
        pending.insert((self.root, "visible"), any_visible.to_string());
        if any_visible {
            pending.insert((self.root, "windowRect"), super::canvas_rect(layout));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::room::Row;
    use openkart_native_ui::host_tree::FlatTreeBuilder;

    #[test]
    #[ignore = "requires the original P3563 Data directory"]
    fn p3563_podium_names_follow_slots_and_hide_culled_cards() -> Result<(), String> {
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("Missing P3563 Data")?;
        let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
        let window = window(&mut client, 3)?;
        assert!(is_window(&window));
        let mut tree = FlatTreeBuilder::new();
        tree.emit(&window, None);
        let mut source = json!({"nodes": tree.nodes});
        let fonts = super::super::load_hud_fonts(&mut client, true, true)?;
        let labels = Bindings::bind_source(&mut source, &fonts, "飞鱼Nova")?;
        assert_eq!(labels.cards[0].size, [200., 30.]);
        let mut room = Results::default();
        room.rows = vec![
            Row {
                slot: 2,
                rank: Some(1),
                team: Some(2),
                name: "飞鱼".into(),
                finish: Some(1700.),
            },
            Row {
                slot: 0,
                rank: Some(2),
                team: None,
                name: "Nova".into(),
                finish: Some(1800.),
            },
        ];
        room.podium_positions[2] = Some([0.75, 0.5]);
        room.podium_positions[0] = Some([0.5, 0.25]);
        let layout = DisplayLayout::from_metrics([1024, 768], 1., [1024., 768.], true);
        let mut patches = HashMap::new();
        labels.patch(&room, &layout, &mut patches);
        let [nova, spare, fish] = labels.cards.as_slice() else {
            panic!("Expected three cards")
        };
        assert_eq!(patches[&(fish.rider, "displayText")], "飞鱼");
        assert_eq!(patches[&(fish.rider, "layoutText")], "飞鱼");
        assert_eq!(patches[&(nova.rider, "displayText")], "Nova");
        assert_eq!(
            patches[&(fish.root, "windowRect")],
            "667.5 353.5 867.5 383.5"
        );
        assert_eq!(
            patches[&(nova.root, "windowRect")],
            "411.5 161.5 611.5 191.5"
        );
        assert_eq!(patches[&(fish.team, "hudTint")], "255 84 160 255");
        assert_eq!(patches[&(nova.team, "visible")], "false");
        assert_eq!(patches[&(spare.root, "visible")], "false");

        room.podium_positions[2] = Some([0.625, 0.625]);
        room.podium_positions[0] = Some([0.01, 0.25]);
        patches.clear();
        labels.patch(&room, &layout, &mut patches);
        assert_eq!(
            patches[&(fish.root, "windowRect")],
            "539.5 449.5 739.5 479.5"
        );
        assert_eq!(patches[&(nova.root, "visible")], "false");
        room.podium_positions.fill(None);
        patches.clear();
        labels.patch(&room, &layout, &mut patches);
        assert_eq!(patches[&(labels.root, "visible")], "false");
        assert_eq!(patches[&(fish.root, "visible")], "false");
        Ok(())
    }
}
