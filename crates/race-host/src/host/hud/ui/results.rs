//! Direct races mount the pack's mqGameFinal pages in the existing HUD tree.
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
const MAX_SCORE_STEP_MS: u32 = 50;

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
    // The speed-team template puts the rider's points inside timeCon1.
    children(&mut line)?.retain(|n| match xml_attr(n, "name") {
        Some("titleCont") => false,
        Some("timeCon2") => !speed_team,
        _ => true,
    });
    set(node(&mut line, "timeCon1")?, "visible", "true");
    if !speed_team {
        let kart = node(node(&mut line, "timeCon2")?, "kartOn")?;
        set(kart, "text", "");
    }
    for i in 0..count {
        let mut row = line.clone();
        let bg = node(&mut row, "bg")?;
        set(bg, "visible", "true");
        set(bg, "image", &background(i, 1));
        // The default row's team Panel is narrower than the score row.
        // Reuse its full-size image board for team item races.
        let background = if speed_team { "team" } else { "bg" };
        set(
            node(&mut row, background)?,
            "name",
            &format!("final.{i}.team"),
        );
        for field in ["rank", "id", "timeCon1", "time", "meLine", "tp"] {
            if field == "tp" && !speed_team {
                continue;
            }
            set(
                node(&mut row, field)?,
                "name",
                &format!("final.{i}.{field}"),
            );
        }
        if !speed_team {
            let kart_time = node(&mut row, "timeCon2")?;
            set(kart_time, "name", &format!("final.{i}.timeCon2"));
            for (name, key) in [("time", "kartTime"), ("kartOn", "kartName")] {
                set(node(kart_time, name)?, "name", &format!("final.{i}.{key}"));
            }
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
    details(
        client,
        &mut stage,
        speed_team || mode == RaceMode::ItemTeam,
        count,
    )?;
    Ok(stage)
}

fn background(index: usize, page: u8) -> String {
    let part = match index {
        0 => "Top",
        8 => "Bottom",
        _ => "Mid",
    };
    format!("bg{part}_{page}")
}

/// Keep the pack's name, rank and local marker. A direct receipt has no
/// guild, GP, RP or Lucci fields. Leave their examples out of the live tree.
fn detail_row(line: &Value, key: &str, rank: Option<usize>) -> Result<Value, String> {
    let mut row = line.clone();
    children(&mut row)?.retain_mut(|child| {
        if xml_attr(child, "name").is_some() {
            return true;
        }
        find_xml_mut(child, "id").is_some()
    });
    if let Some(parent) = children(&mut row)?.iter_mut().find(|c| {
        c["children"]
            .as_array()
            .is_some_and(|nodes| nodes.iter().any(|n| xml_attr(n, "name") == Some("id")))
    }) {
        children(parent)?.retain(|n| xml_attr(n, "name") == Some("id"));
    }
    set(&mut row, "name", key);
    for name in ["id", "meLine"] {
        set(
            node(&mut row, name)?,
            "name",
            &format!("final.{key}.{name}"),
        );
    }
    if let Some(i) = rank {
        set(node(&mut row, "bg")?, "image", &background(i, 2));
        set(node(&mut row, "rank")?, "name", &format!("{key}.rank"));
    }
    Ok(row)
}

fn details(
    client: &mut Client<'_>,
    stage: &mut Value,
    team: bool,
    count: usize,
) -> Result<(), String> {
    // The admitted teams arrive after the HUD is mounted. Keep the individual
    // list for grids which do not fit the pack's two four-seat team boxes.
    let mut solo = load(client, "default_page2")?;
    let line = load(client, "default_page2_line")?;
    set(&mut solo, "name", "final.personal");
    for i in 0..count {
        children(&mut solo)?.push(detail_row(&line, &format!("detail.{i}"), Some(i))?);
    }
    children(stage)?.push(solo);
    if team {
        let mut page = load(client, "team_page2")?;
        let group = node(&mut page, "template")?.clone();
        children(&mut page)?.clear();
        set(&mut page, "name", "final.teams");
        let line = load(client, "team_page2_line")?;
        for (i, color) in ["red", "blue"].iter().enumerate() {
            let mut group = group.clone();
            set(
                node(&mut group, "backPanel")?,
                "image",
                &format!("{color}Box@zz"),
            );
            let list = node(&mut group, "list")?;
            for slot in 0..4 {
                children(list)?.push(detail_row(&line, &format!("team.{i}.{slot}"), None)?);
            }
            children(&mut page)?.push(group);
        }
        children(stage)?.push(page);
        let mut right = load(client, "team_RightPage2")?;
        set(&mut right, "name", "final.winner");
        // The perfect flag is an independent server field, absent in direct rooms.
        set(node(&mut right, "resultPerfect")?, "visible", "false");
        children(stage)?.push(right);
    }
    Ok(())
}

struct Detail {
    root: u32,
    name: u32,
    me: u32,
    rank: Option<u32>,
}

type Attributes = HashMap<(u32, &'static str), String>;
fn text(attrs: &mut Attributes, id: u32, value: String) {
    attrs.insert((id, "displayText"), value.clone());
    attrs.insert((id, "text"), value);
}

impl Detail {
    fn patch(
        &self,
        attrs: &mut Attributes,
        row: Option<&crate::desktop::room::Row>,
        local: Option<usize>,
    ) {
        attrs.insert((self.root, "visible"), row.is_some().to_string());
        if let Some(row) = row {
            text(attrs, self.name, row.name.clone());
            attrs.insert((self.me, "visible"), (local == Some(row.slot)).to_string());
            if let Some(id) = self.rank {
                text(
                    attrs,
                    id,
                    row.rank.map_or_else(|| "x".into(), |r| r.to_string()),
                );
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Column {
    id: u32,
    width: f64,
}

impl Column {
    fn bind(node: &Value, id: u32) -> Result<Self, String> {
        let width = row_attr(node, "leftTopWH")
            .and_then(|rect| rect.split_whitespace().nth(2))
            .or_else(|| row_attr(node, "windowSize")?.split_whitespace().next())
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|w| *w > 0)
            .ok_or_else(|| format!("Missing result panel width for {id}"))?;
        Ok(Self {
            id,
            width: f64::from(width),
        })
    }
}

struct TeamDetails {
    list: Column,
    groups: [Vec<Detail>; 2],
    right: Column,
    winner: u32,
}

struct Line {
    rank: u32,
    name: u32,
    time_panel: u32,
    time: u32,
    kart: Option<KartTime>,
    me: u32,
    team: u32,
    points: Option<u32>,
}

struct KartTime {
    panel: u32,
    time: u32,
    name: u32,
}

#[derive(Clone, Copy)]
struct SpinConfig {
    glyph_count: u8,
    height: f32,
    max_speed: f32,
    brake: f32,
    min_stop_speed: f32,
    min_speed: f32,
    final_speed: f32,
    final_brake: f32,
}

impl SpinConfig {
    fn bind(row: &Value) -> Result<Self, String> {
        let number = |attr| {
            row_attr(row, attr)
                .and_then(|raw| raw.parse::<u16>().ok())
                .filter(|&value| value > 0)
                .map(f32::from)
                .ok_or_else(|| format!("Invalid TpBoard {attr}"))
        };
        let height = row_attr(row, "fontSize")
            .and_then(|raw| raw.split_whitespace().nth(1))
            .and_then(|raw| raw.parse().ok())
            .filter(|height: &f32| height.is_finite() && *height > 0.)
            .ok_or("Invalid TpBoard glyph height")?;
        let glyphs = row_attr(row, "fontStr")
            .filter(|glyphs| glyphs.starts_with("0123456789"))
            .ok_or("Invalid TpBoard glyphs")?;
        let glyph_count =
            u8::try_from(glyphs.chars().count()).map_err(|_| "Too many TpBoard glyphs")?;
        if row_attr(row, "charNum") != Some("3") {
            return Err("Invalid TpBoard column count".into());
        }
        Ok(Self {
            glyph_count,
            height,
            max_speed: number("maxSpinSpeed")?,
            brake: number("breakVal")?,
            min_stop_speed: number("minStopSpeed")?,
            min_speed: number("minSpinSpeed")?,
            final_speed: number("slowestSpinSpeed")?,
            final_brake: number("slowestBreakVal")?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub(super) struct ScoreGlyph {
    previous: u8,
    current: u8,
    offset: f32,
}

pub(super) type ScoreRoll = [(u32, [ScoreGlyph; 3]); 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReelMotion {
    Spinning,
    Braking,
    Settling,
    Stopped,
}

#[derive(Clone, Copy)]
struct Reel {
    glyph: ScoreGlyph,
    speed: f32,
    target: u8,
    motion: ReelMotion,
}

impl Reel {
    fn new(config: SpinConfig, current: u8, target: u8) -> Self {
        Self {
            glyph: ScoreGlyph {
                previous: current.checked_sub(1).unwrap_or(config.glyph_count - 1),
                current,
                offset: 0.,
            },
            speed: config.max_speed,
            target,
            motion: ReelMotion::Spinning,
        }
    }

    fn update(&mut self, config: SpinConfig, elapsed_ms: f32) {
        let seconds = elapsed_ms * 0.001;
        match self.motion {
            ReelMotion::Spinning | ReelMotion::Braking => {
                self.glyph.offset -= seconds * self.speed;
                if self.glyph.offset < 0. {
                    self.glyph.previous = self.glyph.current;
                    self.glyph.current = (self.glyph.current + 1) % config.glyph_count;
                    self.glyph.offset += config.height;
                }
                if self.motion == ReelMotion::Braking {
                    self.speed -= (config.brake * 0.001) * elapsed_ms;
                    if self.glyph.current == self.target && self.speed < config.min_stop_speed {
                        self.motion = ReelMotion::Settling;
                    }
                    self.speed = self.speed.max(config.min_speed);
                }
            }
            ReelMotion::Settling => {
                self.speed = (self.speed - config.final_brake).max(config.final_speed);
                self.glyph.offset -= seconds * self.speed;
                if self.glyph.offset <= 0. {
                    self.glyph.offset = 0.;
                    self.speed = 0.;
                    self.motion = ReelMotion::Stopped;
                }
            }
            ReelMotion::Stopped => {}
        }
    }
}

struct ScoreMotion {
    reels: [[Reel; 3]; 2],
    started_at: u32,
    last_frame: u32,
    last_stop: Option<u32>,
    next_stop: usize,
}

impl ScoreMotion {
    fn new(config: SpinConfig, points: [u8; 2], now: u32) -> Self {
        Self {
            reels: points.map(|points| {
                let [hundreds, tens, units] = [points / 100, points / 10 % 10, points % 10];
                [
                    Reel::new(config, hundreds, hundreds),
                    Reel::new(config, tens, tens),
                    Reel::new(config, (units + 5) % 10, units),
                ]
            }),
            started_at: now,
            last_frame: now,
            last_stop: None,
            next_stop: 0,
        }
    }

    fn update(&mut self, config: SpinConfig, now: u32) {
        // A native update can advance at most one glyph. Keep ordinary
        // frames intact and subdivide long gaps so they cannot leave a reel
        // with negative offset or postpone braking past the page.
        while self.last_frame < now {
            let elapsed = (now - self.last_frame).min(MAX_SCORE_STEP_MS);
            let step_time = self.last_frame + elapsed;
            if self.next_stop < 3
                && step_time - self.started_at > 300
                && self.last_stop.is_none_or(|last| step_time - last > 1000)
            {
                for reels in &mut self.reels {
                    reels[self.next_stop].motion = ReelMotion::Braking;
                }
                self.next_stop += 1;
                self.last_stop = Some(step_time);
            }
            self.last_frame = step_time;
            for reel in self.reels.iter_mut().flatten() {
                reel.update(config, elapsed as f32);
            }
        }
    }
}

struct ScoreBoards {
    column: Column,
    nodes: [u32; 2],
    config: SpinConfig,
    motion: Option<ScoreMotion>,
}

impl ScoreBoards {
    fn sample(&mut self, age: f64, points: [u8; 2]) -> ScoreRoll {
        // The right page begins rolling on its hold stage. During entry the
        // native board still has its three initial zeroes.
        let now = age as u32;
        let hold_start = (Results::RACE_OVER_MS + Results::SLIDE_MS) as u32 + 1;
        if now < hold_start {
            self.motion = None;
            return self.nodes.map(|id| {
                (
                    id,
                    [ScoreGlyph {
                        previous: 9,
                        current: 0,
                        offset: 0.,
                    }; 3],
                )
            });
        }
        let motion = self.motion.get_or_insert_with(|| {
            // Preserve the first rendered hold update at normal cadence. If
            // rendering missed the transition by a whole slow frame, catch
            // up from the start of the hold.
            let start = if now - hold_start > MAX_SCORE_STEP_MS {
                hold_start
            } else {
                now
            };
            ScoreMotion::new(self.config, points, start)
        });
        motion.update(self.config, now);
        std::array::from_fn(|i| (self.nodes[i], motion.reels[i].map(|reel| reel.glyph)))
    }
}

pub(in crate::host::hud) struct Bindings {
    pub(super) retire: String,
    pub(super) kart_names: Vec<Option<String>>,
    pub(super) root: u32,
    list: Column,
    rank: u32,
    rank_group: u32,
    hide: Vec<u32>,
    lines: Vec<Line>,
    scores: Option<ScoreBoards>,
    personal: Column,
    details: Vec<Detail>,
    teams: Option<TeamDetails>,
}

impl Bindings {
    pub(super) fn bind(
        client: &mut Client<'_>,
        doc: &mut HudUiDocument,
        mode: RaceMode,
        kart_items_by_seat: &[Option<u16>],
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
        let kart_names = if speed_team || kart_items_by_seat.iter().all(Option::is_none) {
            Vec::new()
        } else {
            let locales =
                crate::discovery::region_order(client.region(), client.region_override().is_some());
            let names = crate::discovery::load_item_names(client, &locales);
            kart_items_by_seat
                .iter()
                .map(|&item| names.get(&("3".into(), item?.to_string())).cloned())
                .collect()
        };
        if speed_team || mode == RaceMode::ItemTeam {
            let winners = TEAMS.map(|t| format!("{t}Win@zz"));
            let images = TEAMS.map(|t| format!("{t}Bg"));
            for n in doc.source["nodes"]
                .as_array_mut()
                .ok_or("Missing result nodes")?
            {
                if row_attr(n, "name") == Some("resultWinteam") {
                    for token in &winners {
                        n["meta"]["imageAliases"][token] = json!(token);
                    }
                }
                if row_attr(n, "name")
                    .is_some_and(|k| k.starts_with("final.") && k.ends_with(".team"))
                {
                    for token in &images {
                        n["meta"]["imageAliases"][token] = json!(token);
                    }
                }
            }
            doc.asset_tokens.extend(images);
            doc.asset_tokens.extend(winners);
        }
        let nodes = doc.source["nodes"]
            .as_array()
            .ok_or("Missing result nodes")?;
        let find = |key: &str| {
            nodes
                .iter()
                .find(|n| row_attr(n, "name") == Some(key))
                .ok_or_else(|| format!("Missing result node {key}"))
        };
        let id = |key: &str| {
            find(key)?["id"]
                .as_u64()
                .map(|id| id as u32)
                .ok_or_else(|| format!("Missing result node {key}"))
        };
        let column = |key: &str| Column::bind(find(key)?, id(key)?);
        let list = column("final.list")?;
        let count = nodes
            .iter()
            .filter_map(|n| row_attr(n, "name"))
            .filter(|k| k.starts_with("final.") && k.ends_with(".time"))
            .count();
        let mut lines = Vec::new();
        for i in 0..count {
            let field = |name: &str| id(&format!("final.{i}.{name}"));
            lines.push(Line {
                rank: field("rank")?,
                name: field("id")?,
                time_panel: field("timeCon1")?,
                time: field("time")?,
                kart: if speed_team {
                    None
                } else {
                    Some(KartTime {
                        panel: field("timeCon2")?,
                        time: field("kartTime")?,
                        name: field("kartName")?,
                    })
                },
                me: field("meLine")?,
                team: field("team")?,
                points: speed_team.then(|| field("tp")).transpose()?,
            });
        }
        let detail = |key: &str, ranked: bool| -> Result<Detail, String> {
            Ok(Detail {
                root: id(key)?,
                name: id(&format!("final.{key}.id"))?,
                me: id(&format!("final.{key}.meLine"))?,
                rank: ranked.then(|| id(&format!("{key}.rank"))).transpose()?,
            })
        };
        let group = |index: usize| {
            (0..4)
                .map(|i| detail(&format!("team.{index}.{i}"), false))
                .collect::<Result<Vec<_>, _>>()
        };
        Ok(Self {
            personal: column("final.personal")?,
            details: (0..count)
                .map(|i| detail(&format!("detail.{i}"), true))
                .collect::<Result<_, _>>()?,
            teams: if speed_team || mode == RaceMode::ItemTeam {
                Some(TeamDetails {
                    list: column("final.teams")?,
                    groups: [group(0)?, group(1)?],
                    right: column("final.winner")?,
                    winner: id("resultWinteam")?,
                })
            } else {
                None
            },
            retire,
            kart_names,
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
                Some(ScoreBoards {
                    column: column("final.scores")?,
                    nodes: [id("final.score0")?, id("final.score1")?],
                    config: SpinConfig::bind(find("final.score0")?)?,
                    motion: None,
                })
            } else {
                None
            },
        })
    }

    pub(super) fn patch(
        &mut self,
        room: &Results,
        attrs: &mut HashMap<(u32, &'static str), String>,
        offsets: &mut BTreeMap<u32, f64>,
    ) -> Option<ScoreRoll> {
        let page = room.page();
        let visible = page.is_some();
        attrs.insert((self.root, "visible"), visible.to_string());
        if !room.rows.is_empty() {
            for &id in &self.hide {
                attrs.insert((id, "visible"), "false".into());
            }
        }
        let Some((second, slide)) = page else {
            if let Some(boards) = &mut self.scores {
                boards.motion = None;
            }
            return None;
        };
        let local = room
            .rows
            .iter()
            .find(|r| Some(r.slot) == room.slot)
            .and_then(|r| r.rank);
        attrs.insert((self.rank_group, "visible"), local.is_some().to_string());
        if let Some(rank) = local {
            text(attrs, self.rank, rank.to_string());
        }
        attrs.insert((self.list.id, "visible"), (!second).to_string());
        let grouped = self.teams.is_some()
            && [1, 2].iter().all(|&team| {
                (1..=4).contains(&room.rows.iter().filter(|r| r.team == Some(team)).count())
            })
            && room.rows.iter().all(|r| matches!(r.team, Some(1 | 2)));
        attrs.insert(
            (self.personal.id, "visible"),
            (second && !grouped).to_string(),
        );
        if let Some(teams) = &self.teams {
            attrs.insert((teams.list.id, "visible"), (second && grouped).to_string());
            let color = crate::TeamScore::winner(&room.scores)
                .and_then(|id| id.checked_sub(1))
                .and_then(|i| TEAMS.get(i as usize));
            attrs.insert(
                (teams.right.id, "visible"),
                (second && color.is_some()).to_string(),
            );
            if second {
                if let Some(color) = color {
                    attrs.insert((teams.winner, "texture"), format!("{color}Win@zz"));
                    offsets.insert(teams.right.id, teams.right.width * slide);
                }
                if grouped {
                    offsets.insert(teams.list.id, -teams.list.width * slide);
                    for (group, team) in teams.groups.iter().zip([1, 2]) {
                        let mut rows = room.rows.iter().filter(|r| r.team == Some(team));
                        for d in group {
                            d.patch(attrs, rows.next(), room.slot);
                        }
                    }
                }
            }
        }
        if second {
            if let Some(boards) = &mut self.scores {
                attrs.insert((boards.column.id, "visible"), "false".into());
                boards.motion = None;
            }
            if !grouped {
                offsets.insert(self.personal.id, -self.personal.width * slide);
                for (d, r) in self.details.iter().zip(&room.rows) {
                    d.patch(attrs, Some(r), room.slot);
                }
            }
            return None;
        }
        offsets.insert(self.list.id, -self.list.width * slide);
        for (line, row) in self.lines.iter().zip(&room.rows) {
            text(
                attrs,
                line.rank,
                row.rank.map_or_else(|| "x".into(), |rank| rank.to_string()),
            );
            text(attrs, line.name, row.name.clone());
            let elapsed = row.finish.filter(|_| row.rank.is_some()).map_or_else(
                || self.retire.clone(),
                |ms| format_classic_time(ms).join(":"),
            );
            let kart_name = self.kart_names.get(row.slot).and_then(Option::as_ref);
            let time = if let Some(kart) = &line.kart {
                attrs.insert((kart.panel, "visible"), kart_name.is_some().to_string());
                attrs.insert(
                    (line.time_panel, "visible"),
                    kart_name.is_none().to_string(),
                );
                if let Some(name) = kart_name {
                    text(attrs, kart.name, name.clone());
                    kart.time
                } else {
                    line.time
                }
            } else {
                line.time
            };
            text(attrs, time, elapsed);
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
        if let Some(boards) = &mut self.scores {
            let right = boards.column;
            offsets.insert(right.id, right.width * slide);
            // scoreBox labels the left half blue and the right half red.
            // Other team sets have no matching two-column score art.
            let pair =
                room.scores.len() == 2 && room.scores.iter().all(|s| matches!(s.team_id, 1 | 2));
            attrs.insert((right.id, "visible"), pair.to_string());
            if pair {
                let points = [2, 1].map(|team| {
                    room.scores
                        .iter()
                        .find(|s| s.team_id == team)
                        .map_or(0, |s| s.points)
                });
                for (id, score) in boards.nodes.into_iter().zip(points) {
                    text(attrs, id, score.to_string());
                }
                return Some(boards.sample(room.age_ms, points));
            }
        }
        None
    }
}

#[cfg(test)]
fn test_spin_config() -> SpinConfig {
    SpinConfig {
        glyph_count: 11,
        height: 40.,
        max_speed: 200.,
        brake: 300.,
        min_stop_speed: 100.,
        min_speed: 80.,
        final_speed: 40.,
        final_brake: 40.,
    }
}

#[test]
fn tp_board_uses_ordered_stop_requests_and_reaches_the_receipt_score() {
    let config = test_spin_config();
    let mut motion = ScoreMotion::new(config, [18, 0], 3251);
    let digits = |motion: &ScoreMotion| motion.reels.map(|reels| reels.map(|r| r.glyph.current));
    assert_eq!(digits(&motion), [[0, 1, 3], [0, 0, 5]]);
    let mut hyphen = Reel::new(config, 9, 0);
    hyphen.update(config, 10.);
    assert_eq!((hyphen.glyph.previous, hyphen.glyph.current), (9, 10));
    for t in 1..=2303 {
        motion.update(config, 3251 + t);
        let requested = match t {
            300 => 0,
            301 | 1301 => 1,
            1302 | 2302 => 2,
            2303 => 3,
            _ => continue,
        };
        assert_eq!(motion.next_stop, requested, "at +{t} ms");
    }
    for t in (2313..=7000).step_by(10) {
        motion.update(config, 3251 + t);
    }
    assert_eq!(digits(&motion), [[0, 1, 8], [0, 0, 0]]);
    for reel in motion.reels.iter().flatten() {
        assert_eq!(reel.motion, ReelMotion::Stopped);
        assert_eq!(reel.glyph.offset, 0.);
    }
}

#[test]
fn tp_board_catches_up_after_a_late_first_draw_and_long_frames() {
    let mut boards = ScoreBoards {
        column: Column { id: 1, width: 674. },
        nodes: [2, 3],
        config: test_spin_config(),
        motion: None,
    };
    let mut roll = boards.sample(4300., [6, 18]);
    assert_eq!(boards.motion.as_ref().unwrap().started_at, 3251);
    assert_ne!(
        roll.map(|(_, glyphs)| glyphs.map(|g| g.current)),
        [[0; 3]; 2]
    );
    for age in [4750., 6020., 7650., 9100., 9650.] {
        roll = boards.sample(age, [6, 18]);
        for (_, glyphs) in roll {
            assert!(glyphs
                .iter()
                .all(|glyph| (0. ..=40.).contains(&glyph.offset)));
        }
    }
    assert_eq!(
        roll.map(|(_, glyphs)| glyphs.map(|g| (g.current, g.offset))),
        [[(0, 0.), (0, 0.), (6, 0.)], [(0, 0.), (1, 0.), (8, 0.)]]
    );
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
        let mut b = Bindings::bind(&mut client, &mut doc, mode, &[None, Some(1170)])?;
        assert!(doc.lap_action_nodes.contains_key("raceover"));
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
        assert!(b.patch(&room, &mut attrs, &mut offsets).is_none());
        assert_eq!(attrs[&(b.root, "visible")], "false");
        room.age_ms = Results::RACE_OVER_MS;
        let roll = b.patch(&room, &mut attrs, &mut offsets);
        assert_eq!(offsets[&b.list.id], -702.);
        if let Some(boards) = &b.scores {
            assert_eq!(offsets[&boards.column.id], 674.);
            assert_eq!(boards.config.glyph_count, 11);
            assert_eq!(boards.config.height, 40.);
            assert_eq!(
                roll.unwrap().map(|(_, glyphs)| glyphs.map(|g| g.current)),
                [[0; 3]; 2]
            );
        }
        assert_eq!(roll.is_some(), teams && !items);
        room.age_ms += Results::SLIDE_MS;
        for slot in [None, Some(0), Some(1)] {
            room.slot = slot;
            let _ = b.patch(&room, &mut attrs, &mut offsets);
            assert_eq!(attrs[&(b.root, "visible")], "true");
            assert_eq!(
                attrs[&(b.rank_group, "visible")],
                (slot == Some(1)).to_string()
            );
            if let Some(kart) = &b.lines[0].kart {
                assert_eq!(attrs[&(b.lines[0].time_panel, "visible")], "false");
                assert_eq!(attrs[&(kart.panel, "visible")], "true");
                assert_eq!(attrs[&(kart.name, "text")], "尖锋 X烈焰祥龙");
                assert_eq!(attrs[&(kart.time, "text")], "1:01:23");
                let fallback = b.lines[1].kart.as_ref().unwrap();
                assert_eq!(attrs[&(b.lines[1].time_panel, "visible")], "true");
                assert_eq!(attrs[&(fallback.panel, "visible")], "false");
            } else {
                assert_eq!(attrs[&(b.lines[0].time, "text")], "1:01:23");
                assert_eq!(attrs[&(b.lines[0].points.unwrap(), "text")], "10");
            }
            if slot == Some(1) {
                assert_eq!(attrs[&(b.rank, "text")], "1");
            }
            if let Some(boards) = &b.scores {
                let [blue, red] = boards.nodes;
                assert_eq!(attrs[&(boards.column.id, "visible")], "true");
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
        if b.scores.is_some() {
            room.age_ms += 1.;
            let roll = b.patch(&room, &mut attrs, &mut offsets).unwrap();
            assert_eq!(
                roll.map(|(_, glyphs)| glyphs.map(|g| g.current)),
                [[0, 1, 5], [0, 0, 5]]
            );
            room.age_ms -= 1.;
        }
        room.age_ms += 7500. - Results::SLIDE_MS / 2.;
        assert!(b.patch(&room, &mut attrs, &mut offsets).is_none());
        let left = b.teams.as_ref().map_or(b.personal, |t| t.list);
        assert_eq!(offsets[&left.id], -450.);
        if let Some(t) = &b.teams {
            assert_eq!(offsets[&t.right.id], t.right.width / 2.);
        }
        room.age_ms += Results::SLIDE_MS / 2.;
        assert!(b.patch(&room, &mut attrs, &mut offsets).is_none());
        assert_eq!(attrs[&(b.list.id, "visible")], "false");
        assert_eq!(attrs[&(b.personal.id, "visible")], (!teams).to_string());
        assert_eq!(attrs[&(b.rank_group, "visible")], "true");
        if let Some(t) = &b.teams {
            assert_eq!(attrs[&(t.list.id, "visible")], "true");
            assert_eq!(attrs[&(t.winner, "texture")], "blueWin@zz");
            assert_eq!(attrs[&(t.groups[1][0].me, "visible")], "true");
            assert_eq!(attrs[&(t.groups[0][1].root, "visible")], "false");
            room.scores[0].best_rank = None;
            let right = t.right.id;
            assert!(b.patch(&room, &mut attrs, &mut offsets).is_none());
            assert_eq!(attrs[&(right, "visible")], "false");
        } else {
            assert_eq!(attrs[&(b.details[1].rank.unwrap(), "text")], "x");
        }
    }
    Ok(())
}
