//! Direct races mount the pack's mqGameFinal first page in the existing HUD tree.
//! There is no inventory/rewards transaction in a direct room.
use super::*;
use crate::{desktop::room::Results, RaceMode};
use openkart_native_ui::host_tree::{find_xml_mut, set_xml_attr as set, xml_attr};
use openkart_race_hud::{
    document::{row_attr, HudUiDocument},
    format_classic_time,
    pause_menu::{locale, string_bag_text},
};

const ROOT: &str = "stage_/mqGameFinal";
const TEAMS: [&str; 4] = ["red", "blue", "green", "yellow"];

fn load(client: &mut Client<'_>, name: &str) -> Result<Value, String> {
    let path = format!("{ROOT}/{name}@zz.bml");
    load_bml_xml(client, &[path.clone()])?
        .map(|(_, xml)| xml)
        .ok_or_else(|| format!("Missing {path}"))
}

fn node<'a>(parent: &'a mut Value, key: &str) -> Result<&'a mut Value, String> {
    find_xml_mut(parent, key).ok_or_else(|| format!("Missing mqGameFinal control {key}"))
}

fn children(n: &mut Value) -> Result<&mut Vec<Value>, String> {
    n["children"]
        .as_array_mut()
        .ok_or("Invalid mqGameFinal children".into())
}

pub(super) fn is_window(n: &Value) -> bool {
    xml_attr(n, "name") == Some("final.window")
}

pub(super) fn window(
    client: &mut Client<'_>,
    mode: RaceMode,
    count: usize,
) -> Result<Value, String> {
    let speed_team = mode == RaceMode::SpeedTeam;
    let mut stage = load(client, "stage_window")?;
    children(&mut stage)?.retain(|n| xml_attr(n, "name") == Some("resultCon"));
    set(&mut stage, "name", "final.window");
    set(&mut stage, "visible", "false");
    let page = if speed_team {
        "speedTeam_page1"
    } else {
        "default_page1"
    };
    let mut left = load(client, page)?;
    let list = node(&mut left, "resultList")?;
    let mut line = load(client, &format!("{page}_line"))?;
    // Only bind the time variant. The other variant needs a localized kart name.
    children(&mut line)?.retain(|n| !matches!(xml_attr(n, "name"), Some("timeCon2" | "titleCont")));
    set(node(&mut line, "timeCon1")?, "visible", "true");
    for i in 0..count {
        let mut row = line.clone();
        let bg = node(&mut row, "bg")?;
        // The _2 family spans the authored 664px row, including the last time.
        set(bg, "visible", "true");
        set(
            bg,
            "image",
            if i == 0 {
                "bgTop_2"
            } else if i + 1 == count {
                "bgBottom_2"
            } else {
                "bgMid_2"
            },
        );
        // The default row's team Panel is narrower than the score row.
        // Reuse its full-size image board for team item races.
        let background = if speed_team { "team" } else { "bg" };
        set(
            node(&mut row, background)?,
            "name",
            &format!("final.{i}.team"),
        );
        for field in ["rank", "id", "time", "meLine", "tp"] {
            if field == "tp" && !speed_team {
                continue;
            }
            set(
                node(&mut row, field)?,
                "name",
                &format!("final.{i}.{field}"),
            );
        }
        children(list)?.push(row);
    }
    set(list, "name", "final.list");
    children(&mut stage)?.push(left);
    if speed_team {
        let mut right = load(client, "speedTeam_RightPage1")?;
        set(&mut right, "name", "final.scores");
        set(&mut right, "align", "right");
        let template = node(&mut right, "tpBoardTemplate")?.clone();
        let boards = children(node(&mut right, "scoreBox")?)?;
        boards.clear();
        for i in 0..2 {
            let mut score = template.clone();
            set(node(&mut score, "board")?, "centerAlign", "true");
            set(
                node(&mut score, "board")?,
                "name",
                &format!("final.score{i}"),
            );
            boards.push(score);
        }
        children(&mut stage)?.push(right);
    }
    Ok(stage)
}

struct Line {
    rank: u32,
    name: u32,
    time: u32,
    me: u32,
    team: u32,
    points: Option<u32>,
}

pub(in crate::host::hud) struct Bindings {
    pub(super) retire: String,
    root: u32,
    list: u32,
    rank: u32,
    rank_group: u32,
    hide: Vec<u32>,
    lines: Vec<Line>,
    scores: Option<(u32, [u32; 2])>,
}

impl Bindings {
    pub(super) fn bind(
        client: &mut Client<'_>,
        doc: &mut HudUiDocument,
        mode: RaceMode,
    ) -> Result<Self, String> {
        let (_, bag) = load_bml_xml(client, &["etc_/baseStringBag.xml".into()])?
            .ok_or("Missing base string bag")?;
        let retire = string_bag_text(
            &bag,
            "#sb(retire)",
            locale(client.region(), client.pack_region()),
        )
        .unwrap_or("DNF")
        .to_owned();
        doc.roots.push(ROOT.into());
        let speed_team = mode == RaceMode::SpeedTeam;
        if speed_team || mode == RaceMode::ItemTeam {
            let images = TEAMS.map(|t| format!("{t}Bg"));
            for n in doc.source["nodes"]
                .as_array_mut()
                .ok_or("Missing result nodes")?
            {
                if row_attr(n, "name")
                    .is_some_and(|k| k.starts_with("final.") && k.ends_with(".team"))
                {
                    for token in &images {
                        n["meta"]["imageAliases"][token] = json!(token);
                    }
                }
            }
            doc.asset_tokens.extend(images);
        }
        let nodes = doc.source["nodes"]
            .as_array()
            .ok_or("Missing result nodes")?;
        let id = |key: &str| {
            nodes
                .iter()
                .find(|n| row_attr(n, "name") == Some(key))
                .and_then(|n| n["id"].as_u64())
                .map(|id| id as u32)
                .ok_or_else(|| format!("Missing result node {key}"))
        };
        let list = id("final.list")?;
        let count = nodes
            .iter()
            .filter_map(|n| row_attr(n, "name"))
            .filter(|k| k.starts_with("final.") && k.ends_with(".id"))
            .count();
        let mut lines = Vec::new();
        for i in 0..count {
            let field = |name: &str| id(&format!("final.{i}.{name}"));
            lines.push(Line {
                rank: field("rank")?,
                name: field("id")?,
                time: field("time")?,
                me: field("meLine")?,
                team: field("team")?,
                points: speed_team.then(|| field("tp")).transpose()?,
            });
        }
        Ok(Self {
            retire,
            root: id("final.window")?,
            list,
            rank: id("riderRank")?,
            rank_group: id("riderRankCon")?,
            hide: [
                doc.pack_nodes.result_panel,
                doc.pack_nodes.finish_panel,
                doc.pack_nodes.new_record,
                doc.presentation_nodes.screen,
            ]
            .into_iter()
            .flatten()
            .collect(),
            lines,
            scores: if speed_team {
                Some((
                    id("final.scores")?,
                    [id("final.score0")?, id("final.score1")?],
                ))
            } else {
                None
            },
        })
    }

    pub(super) fn patch(
        &self,
        room: &Results,
        attrs: &mut HashMap<(u32, &'static str), String>,
        offsets: &mut BTreeMap<u32, f64>,
    ) {
        let age = room.age_ms - f64::from(openkart_race_hud::character_motion::RESULT_MOTION_MS);
        let visible = !room.rows.is_empty() && age >= 0.;
        attrs.insert((self.root, "visible"), visible.to_string());
        if !room.rows.is_empty() {
            for &id in &self.hide {
                attrs.insert((id, "visible"), "false".into());
            }
        }
        if !visible {
            return;
        }
        let slide = 1. - (age / Results::SLIDE_MS).min(1.);
        offsets.insert(self.list, -702. * slide);
        let local = room
            .rows
            .iter()
            .find(|r| Some(r.slot) == room.slot)
            .and_then(|r| r.rank);
        attrs.insert((self.rank_group, "visible"), local.is_some().to_string());
        let text = |attrs: &mut HashMap<_, _>, id, value: String| {
            attrs.insert((id, "displayText"), value.clone());
            attrs.insert((id, "text"), value);
        };
        if let Some(rank) = local {
            text(attrs, self.rank, rank.to_string());
        }
        for (line, row) in self.lines.iter().zip(&room.rows) {
            text(
                attrs,
                line.rank,
                row.rank.map_or_else(|| "x".into(), |rank| rank.to_string()),
            );
            text(attrs, line.name, row.name.clone());
            text(
                attrs,
                line.time,
                row.finish.filter(|_| row.rank.is_some()).map_or_else(
                    || self.retire.clone(),
                    |ms| format_classic_time(ms).join(":"),
                ),
            );
            attrs.insert(
                (line.me, "visible"),
                (room.slot == Some(row.slot)).to_string(),
            );
            if let Some(color) = row
                .team
                .and_then(|id| id.checked_sub(1))
                .and_then(|i| TEAMS.get(i as usize))
            {
                attrs.insert((line.team, "visible"), "true".into());
                attrs.insert((line.team, "image"), format!("{color}Bg"));
            }
            if let Some(id) = line.points {
                text(
                    attrs,
                    id,
                    row.rank.map_or_else(
                        || "-".into(),
                        |r| crate::match_rules::TEAM_POINTS[usize::from(r) - 1].to_string(),
                    ),
                );
            }
        }
        if let Some((right, boards)) = self.scores {
            offsets.insert(right, 674. * slide);
            // scoreBox labels the left half blue and the right half red.
            // Other team sets have no matching two-column score art.
            let pair =
                room.scores.len() == 2 && room.scores.iter().all(|s| matches!(s.team_id, 1 | 2));
            attrs.insert((right, "visible"), pair.to_string());
            for (id, team) in boards.into_iter().zip([2, 1]) {
                let score = room.scores.iter().find(|s| s.team_id == team);
                text(
                    attrs,
                    id,
                    score.map_or_else(|| "-".into(), |s| s.points.to_string()),
                );
            }
        }
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_receipt_binds_original_results_in_all_four_modes() -> Result<(), String> {
    use crate::desktop::room::Row;
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open(std::path::Path::new(&data))?;
    for (items, teams) in [(false, false), (true, false), (false, true), (true, true)] {
        let mode = RaceMode::grid(items, teams);
        let pack = client.resource_version()?;
        let stage = window(&mut client, mode, 2)?;
        let mut doc = vehicle_document(
            &[stage],
            &mut client,
            pack,
            true,
            Some("gui_/tachometer/dual/tacho.bml"),
            1,
            None,
            VehicleHudArt::default()
                .with_item_mode(items)
                .with_race_roster(true),
            &[],
        )?;
        let b = Bindings::bind(&mut client, &mut doc, mode)?;
        assert_eq!(b.lines.len(), 2);
        assert_eq!(b.scores.is_some(), teams && !items);
        let mut room = Results {
            rows: vec![
                Row {
                    slot: 1,
                    name: "A".into(),
                    rank: Some(1),
                    finish: Some(61239.),
                    team: teams.then_some(2),
                },
                Row {
                    slot: 0,
                    name: "A".into(),
                    rank: None,
                    finish: None,
                    team: teams.then_some(1),
                },
            ],
            ..Default::default()
        };
        room.scores = vec![
            crate::TeamScore {
                team_id: 2,
                points: 10,
                best_rank: Some(1),
            },
            crate::TeamScore {
                team_id: 1,
                points: 0,
                best_rank: None,
            },
        ];
        let mut attrs = HashMap::new();
        let mut offsets = BTreeMap::new();
        b.patch(&room, &mut attrs, &mut offsets);
        assert_eq!(attrs[&(b.root, "visible")], "false");
        room.age_ms =
            f64::from(openkart_race_hud::character_motion::RESULT_MOTION_MS) + Results::SLIDE_MS;
        for slot in [None, Some(0), Some(1)] {
            room.slot = slot;
            b.patch(&room, &mut attrs, &mut offsets);
            assert_eq!(attrs[&(b.root, "visible")], "true");
            assert_eq!(
                attrs[&(b.rank_group, "visible")],
                (slot == Some(1)).to_string()
            );
            assert_eq!(attrs[&(b.lines[0].time, "text")], "1:01:23");
            if let Some((right, [blue, red])) = b.scores {
                assert_eq!(attrs[&(right, "visible")], "true");
                assert_eq!(attrs[&(blue, "text")], "10");
                assert_eq!(attrs[&(red, "text")], "0");
            }
            assert_eq!(attrs[&(b.lines[1].rank, "text")], "x");
            assert_eq!(attrs[&(b.lines[1].time, "text")], b.retire);
            assert_eq!(
                attrs[&(b.lines[1].me, "visible")],
                (slot == Some(0)).to_string()
            );
        }
    }
    Ok(())
}
