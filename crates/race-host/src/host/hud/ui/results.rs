//! Direct races mount the pack's mqGameFinal pages in the existing HUD tree.
//! Optional receipts supply reward labels after the authority settles.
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
const TWO_TEAMS: [&str; 2] = ["red", "blue"];
const FOUR_TEAMS: [&str; 4] = ["red", "yellow", "green", "blue"];
const PERSONAL_RANK_TINT: &str = "255 152 241 25";
const MAX_SCORE_STEP_MS: u32 = 50;

/// The two final pages share a fullscreen desktop with the podium labels.
/// Pick the pack's resolution before fitting the entire canvas to the window.
/// During the race and the race-over action the driving HUD still owns the fit.
pub(super) fn display_layout(
    metrics: ViewportMetrics,
    driving_size: [f64; 2],
    room: &Results,
) -> DisplayLayout {
    let [w, h] = metrics.physical;
    let size = if !room.native_pages || room.page().is_none() {
        driving_size
    } else if u64::from(w) * 3 <= u64::from(h) * 4 {
        [1400., 1050.]
    } else if w >= 1920 && h >= 1080 {
        [1920., 1080.]
    } else {
        [1600., 900.]
    };
    DisplayLayout::from_metrics(metrics.physical, metrics.scale_factor, size, true)
}

fn four_teams(room: &Results) -> bool {
    room.scores.len() == 4
        && (1..=4).all(|team| room.scores.iter().any(|score| score.team_id == team))
}

fn team_color(team: u8, four: bool) -> Option<&'static str> {
    let names = if four { &FOUR_TEAMS } else { &TEAMS };
    names.get(usize::from(team.checked_sub(1)?)).copied()
}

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

fn image_size(client: &mut Client<'_>, token: &str) -> Result<[u32; 2], String> {
    let candidate = format!("{ROOT}/{token}.png");
    let (path, bytes) = client
        .find_ui(std::slice::from_ref(&candidate))?
        .ok_or_else(|| format!("Missing {candidate}"))?;
    decode_image(&path, &bytes).map(|(size, _)| size)
}

fn resize_width_or_height(node: &mut Value, index: usize, size: u32) -> Result<(), String> {
    let mut rect: [u32; 4] = xml_attr(node, "leftTopWH")
        .into_iter()
        .flat_map(str::split_whitespace)
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .ok()
        .and_then(|parts| parts.try_into().ok())
        .ok_or("Invalid result panel rectangle")?;
    rect[index] = size;
    let [x, y, w, h] = rect;
    set(node, "leftTopWH", &format!("{x} {y} {w} {h}"));
    Ok(())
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
        bind_highlight_names(&mut row, &i.to_string())?;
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
        let right = load(client, "speedTeam_RightPage1")?;
        for four in [false, true] {
            children(&mut stage)?.push(score_window(client, right.clone(), four)?);
        }
    }
    details(
        client,
        &mut stage,
        speed_team || mode == RaceMode::ItemTeam,
        count,
    )?;
    Ok(stage)
}

fn score_window(client: &mut Client<'_>, mut page: Value, four: bool) -> Result<Value, String> {
    let prefix = if four {
        "final.scores4"
    } else {
        "final.scores"
    };
    set(&mut page, "name", prefix);
    set(&mut page, "align", "right");
    let template = node(&mut page, "tpBoardTemplate")?.clone();
    let mut widths = [None; 4];
    if four {
        let backgrounds = node(&mut page, "background")?;
        let panel = node(backgrounds, "bgTemplate")?.clone();
        children(backgrounds)?.clear();
        for (i, color) in FOUR_TEAMS.into_iter().enumerate() {
            let mut panel = panel.clone();
            let token = format!("scoreBox_{color}@zz");
            let [width, height] = image_size(client, &token)?;
            set(&mut panel, "texture", &token);
            set(&mut panel, "leftTopWH", &format!("0 0 {width} {height}"));
            widths[i] = Some(width);
            children(backgrounds)?.push(panel);
        }
        resize_width_or_height(backgrounds, 2, widths.iter().flatten().sum())?;
    }
    let list = node(&mut page, "scoreBox")?;
    if four {
        resize_width_or_height(list, 2, widths.iter().flatten().sum())?;
    }
    let boards = children(list)?;
    boards.clear();
    for (i, width) in widths
        .into_iter()
        .take(if four { 4 } else { 2 })
        .enumerate()
    {
        let mut score = template.clone();
        if let Some(width) = width {
            resize_width_or_height(&mut score, 2, width)?;
        }
        let board = node(&mut score, "board")?;
        set(board, "centerAlign", "true");
        set(board, "name", &format!("{prefix}.{i}"));
        boards.push(score);
    }
    Ok(page)
}

fn background(index: usize, page: u8) -> String {
    let part = match index {
        0 => "Top",
        8 => "Bottom",
        _ => "Mid",
    };
    format!("bg{part}_{page}")
}

fn bind_highlight_names(row: &mut Value, key: &str) -> Result<(), String> {
    let tint = node(row, "colorBg")?;
    set(tint, "name", &format!("final.{key}.colorBg"));
    for (i, panel) in children(tint)?.iter_mut().enumerate() {
        set(panel, "name", &format!("final.{key}.tint{i}"));
    }
    Ok(())
}

fn detail_row(line: &Value, key: &str, rank: Option<usize>) -> Result<Value, String> {
    let mut row = line.clone();
    children(&mut row)?.retain_mut(|child| {
        if xml_attr(child, "name").is_some() {
            return true;
        }
        find_xml_mut(child, "id").is_some() || find_xml_mut(child, "normalUserRp").is_some()
    });
    if let Some(parent) = children(&mut row)?.iter_mut().find(|c| {
        c["children"]
            .as_array()
            .is_some_and(|nodes| nodes.iter().any(|n| xml_attr(n, "name") == Some("id")))
    }) {
        children(parent)?.retain(|n| matches!(xml_attr(n, "name"), Some("id" | "gid")));
    }
    set(&mut row, "name", key);
    for name in ["id", "meLine", "gid"] {
        set(
            node(&mut row, name)?,
            "name",
            &format!("final.{key}.{name}"),
        );
    }
    bind_highlight_names(&mut row, key)?;
    let rewards = children(&mut row)?
        .iter_mut()
        .find(|parent| {
            parent["children"].as_array().is_some_and(|nodes| {
                nodes
                    .iter()
                    .any(|n| xml_attr(n, "name") == Some("normalUserRp"))
            })
        })
        .ok_or("Missing result reward columns")?;
    children(rewards)?.retain(|panel| xml_attr(panel, "name") != Some("rankUserRp"));
    for (value, panel) in [("rp", "normalUserRp"), ("lucci", "lucci")] {
        let group = children(rewards)?
            .iter_mut()
            .find(|child| {
                child["children"]
                    .as_array()
                    .is_some_and(|nodes| nodes.iter().any(|n| xml_attr(n, "name") == Some(value)))
            })
            .ok_or("Missing result reward field")?;
        set(group, "visible", "false");
        set(group, "name", &format!("final.{key}.{panel}"));
        let amount = node(group, value)?;
        set(amount, "name", &format!("final.{key}.{value}Value"));
        set(amount, "text", "");
        let label = children(group)?
            .iter_mut()
            .find(|node| xml_attr(node, "name").is_none())
            .ok_or("Missing result reward label")?;
        set(label, "name", &format!("final.{key}.{value}Label"));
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
        let line = load(client, "team_page2_line")?;
        let page = load(client, "team_page2")?;
        for (key, teams, suffix, slots) in [
            ("teams", TWO_TEAMS.as_slice(), "", 4),
            ("teams4", FOUR_TEAMS.as_slice(), "_duo", 2),
        ] {
            let mut page = page.clone();
            let group = node(&mut page, "template")?.clone();
            children(&mut page)?.clear();
            set(&mut page, "name", &format!("final.{key}"));
            for (i, color) in teams.iter().enumerate() {
                let mut group = group.clone();
                let image = format!("{color}Box{suffix}@zz");
                let [width, height] = image_size(client, &image)?;
                let panel = node(&mut group, "backPanel")?;
                set(panel, "image", &image);
                set(panel, "windowRect", &format!("0 0 {width} {height}"));
                resize_width_or_height(&mut group, 3, height)?;
                let list = node(&mut group, "list")?;
                for slot in 0..slots {
                    children(list)?.push(detail_row(&line, &format!("{key}.{i}.{slot}"), None)?);
                }
                children(&mut page)?.push(group);
            }
            children(stage)?.push(page);
        }
        let mut right = load(client, "team_RightPage2")?;
        set(&mut right, "name", "final.winner");
        set(node(&mut right, "resultPerfect")?, "visible", "false");
        children(stage)?.push(right);
    }
    Ok(())
}

struct Detail {
    root: u32,
    name: u32,
    highlight: Highlight,
    guild: u32,
    rp: [u32; 2],
    lucci: [u32; 2],
    rank: Option<u32>,
}

type Attributes = HashMap<(u32, &'static str), String>;
fn text(attrs: &mut Attributes, id: u32, value: String) {
    attrs.insert((id, "displayText"), value.clone());
    attrs.insert((id, "text"), value);
}

struct Highlight {
    frame: u32,
    tint: u32,
    panels: [u32; 2],
}

impl Highlight {
    fn bind(field: impl Fn(&str) -> Result<u32, String>) -> Result<Self, String> {
        Ok(Self {
            frame: field("meLine")?,
            tint: field("colorBg")?,
            panels: [field("tint0")?, field("tint1")?],
        })
    }

    fn patch(&self, attrs: &mut Attributes, local: bool, value: Option<&str>) {
        attrs.insert((self.frame, "visible"), local.to_string());
        let value = value.filter(|_| local);
        attrs.insert((self.tint, "visible"), value.is_some().to_string());
        if let Some(color) = value {
            for id in self.panels {
                attrs.insert((id, "hudTint"), color.into());
            }
        }
    }
}

impl Detail {
    fn patch(
        &self,
        attrs: &mut Attributes,
        row: Option<&crate::desktop::room::Row>,
        room: &Results,
        tint: Option<&str>,
    ) {
        attrs.insert((self.root, "visible"), row.is_some().to_string());
        if let Some(row) = row {
            text(attrs, self.name, row.name.clone());
            self.highlight
                .patch(attrs, room.slot == Some(row.slot), tint);
            if let Some(id) = self.rank {
                text(
                    attrs,
                    id,
                    row.rank.map_or_else(|| "x".into(), |r| r.to_string()),
                );
            }
            let data = room.details_by_seat.get(row.slot);
            let guild = data.and_then(|data| data.guild.as_ref());
            attrs.insert((self.guild, "visible"), guild.is_some().to_string());
            if let Some(guild) = guild {
                attrs.insert((self.guild, "guildText"), guild.clone());
            }
            for ([panel, value], amount) in [
                (self.rp, data.and_then(|data| data.rp)),
                (self.lucci, data.and_then(|data| data.lucci)),
            ] {
                attrs.insert((panel, "visible"), amount.is_some().to_string());
                if let Some(amount) = amount {
                    text(attrs, value, format!("+ {amount}"));
                }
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

struct TeamGroups {
    list: Column,
    groups: Vec<Vec<Detail>>,
}

struct TeamDetails {
    two: TeamGroups,
    four: TeamGroups,
    right: Column,
    winner: u32,
    perfect: u32,
    tints: [Option<String>; 4],
}

impl TeamDetails {
    fn tint(&self, team: u8, four: bool) -> Option<&str> {
        let color = team_color(team, four)?;
        let index = TEAMS.iter().position(|&alias| alias == color)?;
        self.tints[index].as_deref()
    }
}

struct Line {
    rank: u32,
    name: u32,
    time_panel: u32,
    time: u32,
    kart: Option<KartTime>,
    highlight: Highlight,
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

pub(super) type ScoreRoll = [Option<(u32, [ScoreGlyph; 3])>; 4];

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
    reels: [[Reel; 3]; 4],
    started_at: u32,
    last_frame: u32,
    last_stop: Option<u32>,
    next_stop: usize,
}

impl ScoreMotion {
    fn new(config: SpinConfig, points: [u8; 4], now: u32) -> Self {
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
    nodes: [Option<u32>; 4],
    config: SpinConfig,
    motion: Option<ScoreMotion>,
}

impl ScoreBoards {
    fn sample(&mut self, age: Option<f64>, points: [u8; 4]) -> ScoreRoll {
        // The right page begins rolling on its hold stage. During entry the
        // native board still has its three initial zeroes.
        let Some(now) = age.map(|age| age as u32) else {
            self.motion = None;
            return self.nodes.map(|id| {
                Some((
                    id?,
                    [ScoreGlyph {
                        previous: 9,
                        current: 0,
                        offset: 0.,
                    }; 3],
                ))
            });
        };
        let motion = self.motion.get_or_insert_with(|| {
            // Preserve the first rendered hold update at normal cadence. If
            // rendering missed the transition by a whole slow frame, catch
            // up from the start of the hold.
            let start = if now > MAX_SCORE_STEP_MS { 0 } else { now };
            ScoreMotion::new(self.config, points, start)
        });
        motion.update(self.config, now);
        std::array::from_fn(|i| Some((self.nodes[i]?, motion.reels[i].map(|reel| reel.glyph))))
    }
}

pub(in crate::host::hud) struct Bindings {
    pub(super) retire: String,
    pub(super) kart_names: Vec<Option<String>>,
    pub(super) reward_glyphs: String,
    pub(super) root: u32,
    list: Column,
    rank: u32,
    rank_group: u32,
    hide: Vec<u32>,
    lines: Vec<Line>,
    scores: Option<[ScoreBoards; 2]>,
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
        let display_text = |key| {
            string_bag_text(&bag, key, locale(client.region(), client.pack_region()))
                .or_else(|| string_bag_text(&bag, key, client.pack_region()))
        };
        let retire = display_text("#sb(retire)").unwrap_or("DNF").to_owned();
        let rp = display_text("#sb(rp)").unwrap_or("RP");
        let lucci = display_text("#sb(lucci)").unwrap_or("LUCCI");
        let reward_glyphs = format!("+ {rp}{lucci}");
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
        let teams = speed_team || mode == RaceMode::ItemTeam;
        let winners = TEAMS.map(|t| format!("{t}Win@zz"));
        let images = TEAMS.map(|t| format!("{t}Bg"));
        for n in doc.source["nodes"]
            .as_array_mut()
            .ok_or("Missing result nodes")?
        {
            if let Some(label) = row_attr(n, "name").and_then(|key| {
                key.starts_with("final.").then_some(())?;
                if key.ends_with(".rpLabel") {
                    Some(rp)
                } else if key.ends_with(".lucciLabel") {
                    Some(lucci)
                } else {
                    None
                }
            }) {
                let attr = n["attrs"]
                    .as_array_mut()
                    .and_then(|attrs| attrs.iter_mut().find(|pair| pair[0] == "text"))
                    .ok_or("Missing result reward text")?;
                attr[1] = label.into();
                n["meta"]["displayText"] = label.into();
            }
            if teams {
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
        }
        if teams {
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
                highlight: Highlight::bind(field)?,
                team: field("team")?,
                points: speed_team.then(|| field("tp")).transpose()?,
            });
        }
        let detail = |key: &str, ranked: bool| -> Result<Detail, String> {
            let field = |name: &str| id(&format!("final.{key}.{name}"));
            Ok(Detail {
                root: id(key)?,
                name: field("id")?,
                highlight: Highlight::bind(field)?,
                guild: field("gid")?,
                rp: [field("normalUserRp")?, field("rpValue")?],
                lucci: [field("lucci")?, field("lucciValue")?],
                rank: ranked.then(|| id(&format!("{key}.rank"))).transpose()?,
            })
        };
        let groups = |key: &str, count, seats| -> Result<TeamGroups, String> {
            let groups = (0..count)
                .map(|index| {
                    (0..seats)
                        .map(|i| detail(&format!("{key}.{index}.{i}"), false))
                        .collect::<Result<Vec<_>, _>>()
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(TeamGroups {
                list: column(&format!("final.{key}"))?,
                groups,
            })
        };
        let scores = |key: &str, count| -> Result<ScoreBoards, String> {
            let mut ids = [None; 4];
            for (i, node) in ids.iter_mut().take(count).enumerate() {
                *node = Some(id(&format!("{key}.{i}"))?);
            }
            Ok(ScoreBoards {
                column: column(key)?,
                nodes: ids,
                config: SpinConfig::bind(find(&format!("{key}.0"))?)?,
                motion: None,
            })
        };
        Ok(Self {
            personal: column("final.personal")?,
            details: (0..count)
                .map(|i| detail(&format!("detail.{i}"), true))
                .collect::<Result<_, _>>()?,
            teams: if teams {
                let paints = crate::discovery::PaintTable::load(client);
                Some(TeamDetails {
                    two: groups("teams", 2, 4)?,
                    four: groups("teams4", 4, 2)?,
                    right: column("final.winner")?,
                    winner: id("resultWinteam")?,
                    perfect: id("resultPerfect")?,
                    // P3563's red, blue, green and yellow decoration dye IDs.
                    tints: [1, 6, 4, 2].map(|id| {
                        let [a, r, g, b] = paints.by_color_id(id)?.rank.to_be_bytes();
                        Some(format!("{a} {r} {g} {b}"))
                    }),
                })
            } else {
                None
            },
            retire,
            kart_names,
            reward_glyphs,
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
                Some([scores("final.scores", 2)?, scores("final.scores4", 4)?])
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
            for boards in self.scores.iter_mut().flatten() {
                boards.motion = None;
            }
            return None;
        };
        let local = room
            .rows
            .iter()
            .find(|r| self.teams.is_none() && Some(r.slot) == room.slot && r.finish.is_some())
            .and_then(|r| r.rank);
        attrs.insert((self.rank_group, "visible"), local.is_some().to_string());
        if let Some(rank) = local {
            text(attrs, self.rank, rank.to_string());
        }
        attrs.insert((self.list.id, "visible"), (!second).to_string());
        let four = four_teams(room);
        let team_count = if four { 4 } else { 2 };
        let seats = 8 / usize::from(team_count);
        let grouped = self.teams.is_some()
            && room
                .rows
                .iter()
                .all(|r| r.team.is_some_and(|id| (1..=team_count).contains(&id)))
            && (1..=team_count).all(|team| {
                (1..=seats).contains(&room.rows.iter().filter(|r| r.team == Some(team)).count())
            });
        attrs.insert(
            (self.personal.id, "visible"),
            (second && !grouped).to_string(),
        );
        if let Some(teams) = &self.teams {
            attrs.insert(
                (teams.two.list.id, "visible"),
                (second && grouped && !four).to_string(),
            );
            attrs.insert(
                (teams.four.list.id, "visible"),
                (second && grouped && four).to_string(),
            );
            let color = crate::TeamScore::winner(&room.scores).and_then(|id| team_color(id, four));
            attrs.insert(
                (teams.right.id, "visible"),
                (second && color.is_some()).to_string(),
            );
            attrs.insert(
                (teams.perfect, "visible"),
                (second && color.is_some() && room.perfect == Some(true)).to_string(),
            );
            if second {
                if let Some(color) = color {
                    attrs.insert((teams.winner, "texture"), format!("{color}Win@zz"));
                    offsets.insert(teams.right.id, teams.right.width * slide);
                }
                if grouped {
                    let list = if four { &teams.four } else { &teams.two };
                    offsets.insert(list.list.id, -list.list.width * slide);
                    for (group, team) in list.groups.iter().zip(1..=team_count) {
                        let mut rows = room.rows.iter().filter(|r| r.team == Some(team));
                        let tint = teams.tint(team, four);
                        for d in group {
                            d.patch(attrs, rows.next(), room, tint);
                        }
                    }
                }
            }
        }
        if second {
            for boards in self.scores.iter_mut().flatten() {
                attrs.insert((boards.column.id, "visible"), "false".into());
                boards.motion = None;
            }
            if !grouped {
                offsets.insert(self.personal.id, -self.personal.width * slide);
                for (d, r) in self.details.iter().zip(&room.rows) {
                    let tint = if let Some(team) = r.team {
                        self.teams.as_ref().and_then(|teams| teams.tint(team, four))
                    } else {
                        Some(PERSONAL_RANK_TINT)
                    };
                    d.patch(attrs, Some(r), room, tint);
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
            let tint = if let Some(team) = row.team {
                self.teams
                    .as_ref()
                    .and_then(|team_details| team_details.tint(team, four))
            } else {
                Some(PERSONAL_RANK_TINT)
            };
            line.highlight
                .patch(attrs, room.slot == Some(row.slot), tint);
            if let Some(color) = row.team.and_then(|id| team_color(id, four)) {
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
            let pair = room.scores.len() == 2
                && [1, 2]
                    .into_iter()
                    .all(|team| room.scores.iter().any(|s| s.team_id == team));
            let mut roll = None;
            let [two, quad] = boards;
            for (board, visible, order) in
                [(two, pair, &[2, 1][..]), (quad, four, &[1, 2, 3, 4][..])]
            {
                let right = board.column;
                attrs.insert((right.id, "visible"), visible.to_string());
                if visible {
                    offsets.insert(right.id, right.width * slide);
                    let mut points = [0; 4];
                    for (i, team) in order.iter().enumerate() {
                        let score = room
                            .scores
                            .iter()
                            .find(|s| &s.team_id == team)
                            .unwrap()
                            .points;
                        points[i] = score;
                        text(attrs, board.nodes[i].unwrap(), score.to_string());
                    }
                    roll = Some(board.sample(room.score_roll_age(), points));
                } else {
                    board.motion = None;
                }
            }
            return roll;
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
    let mut motion = ScoreMotion::new(config, [18, 0, 7, 4], 3251);
    let digits = |motion: &ScoreMotion| motion.reels.map(|reels| reels.map(|r| r.glyph.current));
    assert_eq!(
        digits(&motion),
        [[0, 1, 3], [0, 0, 5], [0, 0, 2], [0, 0, 9]]
    );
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
    assert_eq!(
        digits(&motion),
        [[0, 1, 8], [0, 0, 0], [0, 0, 7], [0, 0, 4]]
    );
    for reel in motion.reels.iter().flatten() {
        assert_eq!(reel.motion, ReelMotion::Stopped);
        assert_eq!(reel.glyph.offset, 0.);
    }
}

#[test]
fn tp_board_catches_up_after_a_late_first_draw_and_long_frames() {
    let mut boards = ScoreBoards {
        column: Column { id: 1, width: 674. },
        nodes: [Some(2), Some(3), None, None],
        config: test_spin_config(),
        motion: None,
    };
    let mut roll = boards.sample(Some(1049.), [6, 18, 0, 0]);
    assert_eq!(boards.motion.as_ref().unwrap().started_at, 0);
    let digits = |roll: ScoreRoll| {
        roll.into_iter()
            .flatten()
            .map(|(_, glyphs)| glyphs.map(|g| (g.current, g.offset)))
            .collect::<Vec<_>>()
    };
    assert_ne!(digits(roll), [[(0, 0.); 3]; 2]);
    for age in [4750., 6020., 7650., 9100., 9650.] {
        roll = boards.sample(Some(age - 3251.), [6, 18, 0, 0]);
        for (_, glyphs) in roll.into_iter().flatten() {
            assert!(glyphs
                .iter()
                .all(|glyph| (0. ..=40.).contains(&glyph.offset)));
        }
    }
    assert_eq!(
        digits(roll),
        [[(0, 0.), (0, 0.), (6, 0.)], [(0, 0.), (1, 0.), (8, 0.)]]
    );
}

#[test]
fn result_pages_switch_canvas_only_after_race_over_and_refit_on_resize() {
    let mut room = Results {
        native_pages: true,
        rows: vec![crate::desktop::room::Row {
            slot: 0,
            name: "A".into(),
            rank: Some(1),
            finish: Some(1000.),
            team: None,
        }],
        ..Default::default()
    };
    let fit = |size, room: &Results| {
        display_layout(
            ViewportMetrics::from_physical(size, 2.),
            [1024., 768.],
            room,
        )
    };
    let live = fit([1600, 900], &room);
    assert_eq!(live.ratio, 900. / 768.);
    assert!(!room.advance(Results::RACE_OVER_MS - 1.));
    assert_eq!(fit([1600, 900], &room), live);
    assert!(!room.advance(1.));
    assert_eq!(room.page(), Some((false, 1.)));
    for (size, canvas, ratio) in [
        ([1600, 900], [1600., 900.], 1.),
        ([1920, 1080], [1920., 1080.], 1.),
        ([1400, 1050], [1400., 1050.], 1.),
        ([960, 540], [1600., 900.], 0.6),
        ([2560, 1440], [1920., 1080.], 4. / 3.),
        ([2560, 1080], [2560., 1080.], 1.),
    ] {
        let layout = fit(size, &room);
        assert_eq!([layout.canvas_width, layout.canvas_height], canvas);
        assert_eq!(layout.ratio, ratio);
        assert_eq!([layout.origin_x, layout.origin_y], [0., 0.]);
    }
    for dt in [251., 1., 7001., 1., 251.] {
        assert!(!room.advance(dt));
    }
    assert_eq!(room.page(), Some((true, 1.)));
    let page_two = fit([1600, 900], &room);
    assert_eq!(page_two.ratio, 1.);
    assert_eq!(fit([1280, 800], &room).origin_y, 50.);
    assert_eq!(fit([1600, 900], &Results::default()), live);
}

#[cfg(test)]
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
            native_pages: true,
            details_by_seat: vec![
                crate::ResultDetail::default(),
                crate::ResultDetail {
                    rp: Some(20),
                    lucci: Some(0),
                    guild: Some("车队".into()),
                },
            ],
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
        assert!(!room.advance(Results::RACE_OVER_MS));
        let roll = b.patch(&room, &mut attrs, &mut offsets);
        assert_eq!(offsets[&b.list.id], -702.);
        // Ask NativeUI for the pack's own left/center and right/center
        // anchors. The slide width is not the painted row width.
        use openkart_native_ui::tree;
        let mut world = bevy_ecs::world::World::new();
        let handle =
            tree::create(&mut world, &doc.source.to_string()).map_err(|e| e.to_string())?;
        let tree = tree::get(&world, handle).map_err(|e| e.to_string())?;
        let second = b.teams.as_ref().map_or(b.personal, |t| t.two.list);
        for [w, h] in [[1600, 900], [1920, 1080], [1400, 1050]] {
            let layout = display_layout(
                ViewportMetrics::from_physical([w, h], 1.),
                doc.logical_size,
                &room,
            );
            let canvas = tree::Rect {
                x: 0.,
                y: 0.,
                w: layout.canvas_width,
                h: layout.canvas_height,
            };
            let bounds = |id| tree.intrinsic(id, canvas, 0).unwrap().array();
            let top = ((f64::from(h) - 535.) * 0.5).floor();
            assert_eq!(bounds(b.list.id), [0., top, 702., 535.]);
            assert_eq!(bounds(second.id), [0., top, 900., 535.]);
            if let Some([boards, _]) = &b.scores {
                assert_eq!(
                    bounds(boards.column.id),
                    [f64::from(w) - 674., 0., 674., f64::from(h)]
                );
            }
        }
        if let Some([boards, _]) = &b.scores {
            assert_eq!(offsets[&boards.column.id], 674.);
            assert_eq!(boards.config.glyph_count, 11);
            assert_eq!(boards.config.height, 40.);
            assert_eq!(
                roll.unwrap()
                    .into_iter()
                    .flatten()
                    .map(|(_, glyphs)| glyphs.map(|g| g.current))
                    .collect::<Vec<_>>(),
                [[0; 3]; 2]
            );
        }
        assert_eq!(roll.is_some(), teams && !items);
        assert!(!room.advance(Results::SLIDE_MS));
        for slot in [None, Some(0), Some(1)] {
            room.slot = slot;
            let _ = b.patch(&room, &mut attrs, &mut offsets);
            assert_eq!(attrs[&(b.root, "visible")], "true");
            assert_eq!(
                attrs[&(b.rank_group, "visible")],
                (!teams && slot == Some(1)).to_string()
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
            if !teams && slot == Some(1) {
                assert_eq!(attrs[&(b.rank, "text")], "1");
            }
            if let Some([boards, _]) = &b.scores {
                let [Some(blue), Some(red), None, None] = boards.nodes else {
                    unreachable!()
                };
                assert_eq!(attrs[&(boards.column.id, "visible")], "true");
                assert_eq!(attrs[&(blue, "text")], "10");
                assert_eq!(attrs[&(red, "text")], "0");
            }
            assert_eq!(attrs[&(b.lines[1].rank, "text")], "x");
            assert_eq!(attrs[&(b.lines[1].time, "text")], b.retire);
            assert_eq!(
                attrs[&(b.lines[1].highlight.frame, "visible")],
                (slot == Some(0)).to_string()
            );
        }
        assert!(!room.advance(1.));
        assert!(!room.advance(1.));
        if b.scores.is_some() {
            let roll = b.patch(&room, &mut attrs, &mut offsets).unwrap();
            assert_eq!(
                roll.into_iter()
                    .flatten()
                    .map(|(_, glyphs)| glyphs.map(|g| g.current))
                    .collect::<Vec<_>>(),
                [[0, 1, 5], [0, 0, 5]]
            );
        }
        for dt in [7001., 1., 251., 1., 125.] {
            assert!(!room.advance(dt));
        }
        assert!(b.patch(&room, &mut attrs, &mut offsets).is_none());
        let left = b.teams.as_ref().map_or(b.personal, |t| t.two.list);
        assert_eq!(offsets[&left.id], -450.);
        if let Some(t) = &b.teams {
            assert_eq!(offsets[&t.right.id], t.right.width / 2.);
        }
        assert!(!room.advance(Results::SLIDE_MS / 2.));
        assert!(b.patch(&room, &mut attrs, &mut offsets).is_none());
        assert_eq!(attrs[&(b.list.id, "visible")], "false");
        assert_eq!(attrs[&(b.personal.id, "visible")], (!teams).to_string());
        assert_eq!(attrs[&(b.rank_group, "visible")], (!teams).to_string());
        if let Some(t) = &b.teams {
            assert_eq!(attrs[&(t.two.list.id, "visible")], "true");
            assert_eq!(attrs[&(t.four.list.id, "visible")], "false");
            assert_eq!(attrs[&(t.winner, "texture")], "blueWin@zz");
            let local = &t.two.groups[1][0];
            assert_eq!(attrs[&(local.highlight.frame, "visible")], "true");
            assert_eq!(
                attrs[&(local.highlight.panels[0], "hudTint")],
                "255 0 134 246"
            );
            assert_eq!(attrs[&(local.rp[1], "text")], "+ 20");
            assert_eq!(attrs[&(local.lucci[1], "text")], "+ 0");
            assert_eq!(attrs[&(local.guild, "guildText")], "车队");
            assert_eq!(attrs[&(t.two.groups[0][0].rp[0], "visible")], "false");
            assert_eq!(attrs[&(t.two.groups[0][1].root, "visible")], "false");
            assert_eq!(attrs[&(t.perfect, "visible")], "false");
            let perfect = t.perfect;
            room.scores[0].best_rank = None;
            let right = t.right.id;
            assert!(b.patch(&room, &mut attrs, &mut offsets).is_none());
            assert_eq!(attrs[&(right, "visible")], "false");
            room.scores[0].best_rank = Some(1);
            room.perfect = Some(true);
            assert!(b.patch(&room, &mut attrs, &mut offsets).is_none());
            assert_eq!(attrs[&(perfect, "visible")], "true");
        } else {
            assert_eq!(attrs[&(b.details[1].rank.unwrap(), "text")], "x");
            assert_eq!(
                attrs[&(b.details[0].highlight.panels[1], "hudTint")],
                PERSONAL_RANK_TINT
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn four_team_receipt_uses_duo_groups_and_the_authoritative_score_columns() -> Result<(), String> {
    use crate::desktop::room::Row;
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open(std::path::Path::new(&data))?;
    let pack = client.resource_version()?;
    let mode = RaceMode::SpeedTeam;
    let mut stage = window(&mut client, mode, 4)?;
    let groups = children(node(&mut stage, "final.teams4")?)?;
    for (group, color) in groups.iter_mut().zip(FOUR_TEAMS) {
        assert_eq!(xml_attr(group, "leftTopWH"), Some("0 0 702 130"));
        let bg = node(group, "backPanel")?;
        assert_eq!(
            xml_attr(bg, "image"),
            Some(format!("{color}Box_duo@zz").as_str())
        );
    }
    let mut doc = vehicle_document(
        &[stage],
        &mut client,
        pack,
        true,
        Some("gui_/tachometer/dual/tacho.bml"),
        3,
        None,
        VehicleHudArt::default().with_race_roster(true),
        &[],
    )?;
    let mut bindings = Bindings::bind(&mut client, &mut doc, mode, &[])?;
    let scores = [
        (4, 21, Some(1)),
        (3, 13, Some(2)),
        (2, 9, Some(3)),
        (1, 1, Some(4)),
    ];
    let mut room = Results {
        native_pages: true,
        scores: scores
            .map(|(team_id, points, best_rank)| crate::TeamScore {
                team_id,
                points,
                best_rank,
            })
            .to_vec(),
        rows: scores
            .into_iter()
            .enumerate()
            .map(|(slot, (team, _, rank))| Row {
                slot,
                rank,
                team: Some(team),
                name: format!("seat {slot}"),
                finish: Some(12_000. + slot as f64),
            })
            .collect(),
        slot: Some(2),
        ..Default::default()
    };
    let mut attrs = HashMap::new();
    let mut offsets = BTreeMap::new();
    assert!(!room.advance(Results::RACE_OVER_MS));
    let roll = bindings.patch(&room, &mut attrs, &mut offsets).unwrap();
    let [two, four] = bindings.scores.as_ref().unwrap();
    assert_eq!(attrs[&(two.column.id, "visible")], "false");
    assert_eq!(attrs[&(four.column.id, "visible")], "true");
    assert_eq!(
        roll.map(|entry| &attrs[&(entry.unwrap().0, "text")]),
        ["1", "9", "13", "21"]
    );
    for dt in [251., 1., 7001., 1., 251.] {
        assert!(!room.advance(dt));
    }
    attrs.clear();
    assert!(bindings.patch(&room, &mut attrs, &mut offsets).is_none());
    let teams = bindings.teams.as_ref().unwrap();
    assert_eq!(attrs[&(teams.two.list.id, "visible")], "false");
    assert_eq!(attrs[&(teams.four.list.id, "visible")], "true");
    assert_eq!(attrs[&(teams.winner, "texture")], "blueWin@zz");
    let own = &teams.four.groups[1][0];
    assert_eq!(attrs[&(own.name, "text")], "seat 2");
    assert_eq!(
        attrs[&(own.highlight.panels[0], "hudTint")],
        "255 255 204 27"
    );
    Ok(())
}
