//! Interactive presentation of play commands. No race selection is persisted here.
mod frame;
use crate::AssetEntry;
use crossterm::event::{self, Event, KeyCode as Key, KeyEventKind, KeyModifiers};
pub(super) use frame::loading;
use std::{
    cell::Cell,
    collections::HashMap,
    io::{self, IsTerminal},
    sync::LazyLock,
};

thread_local! {
    static LANGUAGE: Cell<Option<usize>> = const { Cell::new(None) };
}

pub(super) struct Session(Option<usize>);
impl Session {
    pub(super) fn start() -> Self {
        let tty = !cfg!(test)
            && io::stdin().is_terminal()
            && io::stdout().is_terminal()
            && io::stderr().is_terminal()
            && std::env::var_os("CI").is_none()
            && std::env::var_os("TERM").as_deref() != Some("dumb".as_ref())
            && crossterm::terminal::size().is_ok_and(|(w, h)| w >= 24 && h >= 8);
        #[cfg(windows)]
        let tty = tty && anstyle_query::windows::enable_ansi_colors().unwrap_or(false);
        Self(LANGUAGE.replace(tty.then_some(0)))
    }
    pub(super) fn region(&self, cn: bool) {
        if active() {
            LANGUAGE.set(Some(usize::from(!cn)));
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        LANGUAGE.set(self.0);
    }
}
pub(crate) fn active() -> bool {
    LANGUAGE.get().is_some()
}
pub(crate) fn translation(key: &str) -> Option<&'static str> {
    let index = LANGUAGE.get()?;
    static WORDS: LazyLock<HashMap<String, [String; 2]>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("ui/strings.json")).expect("play labels")
    });
    WORDS.get(key).map(|v| v[index].as_str())
}
pub(super) fn t(key: &str) -> &'static str {
    translation(key).unwrap_or_else(|| crate::player_text(key))
}

#[derive(Default)]
pub(crate) struct Position {
    pub(crate) row: usize,
    top: usize,
    query: String,
    group: usize,
    filters: Vec<Option<String>>,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Entry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub tags: Vec<(String, String)>,
    #[serde(skip)]
    pub accent: Option<(std::ops::Range<usize>, [u8; 3])>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rarities: Vec<(u16, Option<u16>)>,
    #[serde(skip)]
    pub reason: Option<String>,
    #[serde(skip)]
    pub subtitle: Option<String>,
}
impl Entry {
    pub(super) fn append_value(&mut self, value: &str) {
        use unicode_width::UnicodeWidthStr;
        self.name
            .push_str(&" ".repeat(14usize.saturating_sub(self.name.width()).max(2)));
        self.name.push_str(value);
    }

    pub(super) fn highlight_kart(&mut self, item: Option<u16>) {
        let level = self
            .rarities
            .iter()
            .find(|(id, _)| item.is_none_or(|n| n == *id))
            .and_then(|(_, level)| *level);
        self.accent = level
            .and_then(|n| Rarity::Kart(n).rgb())
            .map(|rgb| (0..self.name.len(), rgb));
    }

    pub(super) fn action(key: &str, label: &str) -> Self {
        Self {
            id: key.into(),
            name: t(label).into(),
            aliases: vec![],
            tags: vec![],
            reason: None,
            accent: None,
            rarities: vec![],
            subtitle: None,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub(crate) enum Rarity {
    Kart(u16),
    Part(u16),
}

impl Rarity {
    pub(super) fn rgb(self) -> Option<[u8; 3]> {
        // Main band of the kart card and the single-pixel part outline.
        let (level, colors): (_, &[[u8; 3]]) = match self {
            Self::Kart(n) => (
                n,
                &[
                    [252, 98, 76],
                    [255, 240, 0],
                    [242, 121, 252],
                    [217, 223, 237],
                    [118, 240, 233],
                    [221, 0, 0],
                    [255, 187, 42],
                ],
            ),
            Self::Part(n) => (
                n,
                &[
                    [255, 86, 73],
                    [238, 195, 15],
                    [206, 88, 207],
                    [160, 173, 187],
                ],
            ),
        };
        colors.get(usize::from(level.checked_sub(1)?)).copied()
    }
}

pub(crate) enum Answer {
    Pick(usize),
    Garage(usize),
    Back,
    Quit,
    Undo,
    Resume,
    Repeat,
    Text(String),
}
pub(crate) enum Page<'a> {
    Home,
    Menu,
    Cabin,
    Network,
    Race,
    Report,
    Karts {
        modified: &'a HashMap<String, String>,
        garage: bool,
    },
    Catalog(Option<&'a str>),
    Input {
        hint: &'a str,
        private: bool,
    },
}
impl Page<'_> {
    fn is_catalog(&self) -> bool {
        matches!(self, Self::Catalog(_) | Self::Karts { .. })
    }
}
struct Filter {
    key: String,
    values: Vec<String>,
}
fn groups(rows: &[Entry]) -> Vec<Filter> {
    let mut groups: Vec<Filter> = vec![];
    for (key, value) in rows.iter().flat_map(|row| &row.tags) {
        if let Some(group) = groups.iter_mut().find(|g| g.key == *key) {
            if !group.values.contains(value) {
                group.values.push(value.clone());
            }
        } else {
            groups.push(Filter {
                key: key.clone(),
                values: vec![value.clone()],
            });
        }
    }
    groups.retain(|g| g.values.len() > 1);
    for group in &mut groups {
        if group.key == "engine" {
            group.values.sort_by_key(|value| {
                openkart_runtime::DisplayOrder::KART_ENGINES
                    .iter()
                    .position(|label| label == value)
                    .unwrap_or(usize::MAX)
            });
        } else if matches!(group.key.as_str(), "mode" | "series") {
            group.values.sort_by_key(|value| value == t("other"));
        } else if group.key == "difficulty" {
            group
                .values
                .sort_by_key(|s| s.parse::<usize>().unwrap_or(usize::MAX));
        }
    }
    groups.sort_by_key(|g| match g.key.as_str() {
        "theme" => 0,
        "mode" => 1,
        "series" => 2,
        _ => 3,
    });
    groups
}

struct View<'a> {
    heading: &'a str,
    details: &'a str,
    rows: &'a [Entry],
    page: Page<'a>,
    axes: Vec<Filter>,
    hits: Vec<usize>,
    warning: String,
}
impl View<'_> {
    fn update(&mut self, pos: &mut Position) {
        self.hits = if pos.query.is_empty() || !self.page.is_catalog() {
            (0..self.rows.len()).collect()
        } else {
            let entries: Vec<_> = self
                .rows
                .iter()
                .map(|r| AssetEntry {
                    id: r.id.clone(),
                    name: Some(r.name.clone()),
                    aliases: r.aliases.clone(),
                })
                .collect();
            let index: HashMap<_, _> = entries
                .iter()
                .enumerate()
                .map(|(i, e)| (e.id.as_str(), i))
                .collect();
            crate::search::filter_entries(&entries, Some(&pos.query))
                .into_iter()
                .map(|e| index[e.id.as_str()])
                .collect()
        };
        self.hits.retain(|&i| {
            self.axes.iter().zip(&pos.filters).all(|(g, f)| {
                f.as_ref().is_none_or(|value| {
                    self.rows[i]
                        .tags
                        .iter()
                        .any(|(k, v)| k == &g.key && v == value)
                })
            })
        });
        pos.row = pos.row.min(self.hits.len().saturating_sub(1));
    }
    fn handle(
        &mut self,
        pos: &mut Position,
        key: Key,
        ctrl: bool,
        visible: usize,
    ) -> Option<Answer> {
        let catalog = self.page.is_catalog();
        let input = matches!(self.page, Page::Input { .. });
        let last = self.hits.len().saturating_sub(1);
        self.warning.clear();
        match key {
            Key::Char('c' | 'd') if ctrl => return Some(Answer::Quit),
            Key::Esc if !pos.query.is_empty() && catalog => pos.query.clear(),
            Key::Esc => return Some(Answer::Back),
            Key::Delete if matches!(self.page, Page::Race) => return Some(Answer::Undo),
            Key::Delete if catalog || input => return Some(Answer::Back),
            Key::Char('g') if ctrl && matches!(self.page, Page::Karts { garage: false, .. }) => {
                return self.hits.get(pos.row).copied().map(Answer::Garage)
            }
            Key::Enter if input => return Some(Answer::Text(pos.query.clone())),
            Key::Enter => {
                let &i = self.hits.get(pos.row)?;
                if let Some(reason) = &self.rows[i].reason {
                    self.warning = reason.clone();
                    return None;
                }
                return Some(Answer::Pick(i));
            }
            Key::Up | Key::Down | Key::Home | Key::End | Key::PageUp | Key::PageDown if !input => {
                pos.row = match key {
                    Key::Up if pos.row == 0 => last,
                    Key::Down if pos.row == last => 0,
                    Key::Up => pos.row - 1,
                    Key::Down => pos.row + 1,
                    Key::Home => 0,
                    Key::End => last,
                    Key::PageUp => pos.row.saturating_sub(visible),
                    _ => (pos.row + visible).min(last),
                };
                return None;
            }
            Key::Tab | Key::BackTab if !self.axes.is_empty() => {
                let n = self.axes.len();
                pos.group = (pos.group + if key == Key::Tab { 1 } else { n - 1 }) % n;
                return None;
            }
            Key::Right | Key::Left if !self.axes.is_empty() => {
                let values = &self.axes[pos.group].values;
                let focus = &mut pos.filters[pos.group];
                let n = values.len() + 1;
                let current = values
                    .iter()
                    .position(|v| Some(v) == focus.as_ref())
                    .map_or(0, |i| i + 1);
                let next = (current + if key == Key::Right { 1 } else { n - 1 }) % n;
                *focus = next.checked_sub(1).map(|i| values[i].clone());
            }
            Key::Char('l') if matches!(self.page, Page::Home) && !ctrl => {
                return Some(Answer::Repeat)
            }
            Key::Char('r') if matches!(self.page, Page::Home) && !ctrl => {
                return Some(Answer::Resume)
            }
            Key::Char('r') if ctrl && catalog => {
                pos.filters.fill(None);
                pos.query.clear();
            }
            Key::Char('r')
                if matches!(self.page, Page::Catalog(Some(_))) && pos.query.is_empty() =>
            {
                return Some(Answer::Resume)
            }
            Key::Backspace if input || catalog => {
                pos.query.pop();
            }
            Key::Char(c) if !ctrl && !c.is_control() => {
                if input || catalog {
                    pos.query.push(c);
                } else {
                    let shortcut = crate::search::half_width(c).to_string();
                    if shortcut == "b" || shortcut == "q" {
                        return Some(Answer::Back);
                    }
                    if let Some(i) = self.rows.iter().position(|e| e.id == shortcut) {
                        pos.row = i;
                        return Some(Answer::Pick(i));
                    }
                    return None;
                }
            }
            _ => return None,
        }
        pos.row = 0;
        pos.top = 0;
        self.update(pos);
        None
    }
}

pub(crate) fn choose(
    heading: &str,
    details: &str,
    rows: &[Entry],
    page: Page<'_>,
    pos: &mut Position,
) -> io::Result<Answer> {
    let axes = groups(rows);
    pos.filters.resize(axes.len(), None);
    pos.group = pos.group.min(axes.len().saturating_sub(1));
    let mut view = View {
        heading,
        details,
        rows,
        page,
        axes,
        hits: vec![],
        warning: String::new(),
    };
    view.update(pos);
    let mut frame = frame::Frame::open()?;
    loop {
        let visible = frame.draw(&view, pos)?;
        match event::read()? {
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                if let Some(out) = view.handle(
                    pos,
                    k.code,
                    k.modifiers.contains(KeyModifiers::CONTROL),
                    visible,
                ) {
                    return Ok(out);
                }
            }
            Event::Paste(data)
                if matches!(view.page, Page::Input { .. }) || view.page.is_catalog() =>
            {
                pos.query.extend(data.chars().filter(|c| !c.is_control()));
                pos.row = 0;
                view.update(pos);
            }
            _ => {}
        }
    }
}
pub(super) fn menu(
    title: &str,
    details: &str,
    items: &[(&str, &str)],
    pos: &mut Position,
) -> Result<String, String> {
    let rows: Vec<_> = items
        .iter()
        .map(|(key, label)| Entry::action(key, label))
        .collect();
    let page = if title == "home" {
        Page::Home
    } else {
        Page::Menu
    };
    Ok(
        match choose(t(title), details, &rows, page, pos).map_err(|e| e.to_string())? {
            Answer::Pick(i) => rows[i].id.clone(),
            Answer::Repeat => "l".into(),
            Answer::Resume => "r".into(),
            _ => "q".into(),
        },
    )
}
pub(super) fn input(key: &str, default: &str) -> Result<String, String> {
    let hint = match key {
        "laps" => t("laps_hint"),
        _ => default,
    };
    match choose(
        t(key),
        "",
        &[],
        Page::Input {
            hint,
            private: matches!(key, "room_code" | "pin"),
        },
        &mut Position::default(),
    )
    .map_err(|e| e.to_string())?
    {
        Answer::Text(s) if s.trim().is_empty() => Ok(default.into()),
        Answer::Text(s) => Ok(s.trim().into()),
        _ => Ok("q".into()),
    }
}

#[derive(Default)]
pub(super) struct Browser {
    modified: HashMap<String, String>,
    rows: Vec<Entry>,
    position: Position,
}
impl Browser {
    pub(super) fn load(kind: &str, mut rows: Vec<Entry>) -> Self {
        // A name facet, not a claim about which models share character data.
        // Only offer suffixes that are also names in the current pack.
        if kind == "characters" {
            let mut names: Vec<_> = rows
                .iter()
                .map(|r| &r.name)
                .filter(|n| {
                    n.chars().count() >= 2
                        && rows
                            .iter()
                            .filter(|r| r.name.ends_with(n.as_str()))
                            .take(3)
                            .count()
                            == 3
                })
                .cloned()
                .collect();
            names.sort_by_key(|s| std::cmp::Reverse(s.len()));
            if !names.is_empty() {
                for row in &mut rows {
                    let suffix = names
                        .iter()
                        .find(|n| row.name.ends_with(n.as_str()))
                        .map(String::as_str)
                        .unwrap_or(t("other"));
                    row.tags.push(("suffix".into(), suffix.into()));
                }
            }
        }
        let mut counts = HashMap::new();
        for row in &rows {
            *counts.entry(row.name.clone()).or_insert(0) += 1;
        }
        for row in &mut rows {
            if kind == "karts" {
                row.highlight_kart(None);
            }
            if !row.name.is_empty() && counts[&row.name] > 1 {
                row.aliases.push(row.name.clone());
                row.name.push_str(&format!("  ·  {}", row.id));
            }
        }
        for tag in rows.iter_mut().flat_map(|r| &mut r.tags) {
            if kind == "karts"
                && matches!(
                    tag.1.as_str(),
                    "other" | "etc" | "\u{5176}\u{5b83}" | "\u{5176}\u{4ed6}" | "Other"
                )
            {
                tag.1 = t("other").into();
            } else if tag.0 == "mode" {
                match tag.1.as_str() {
                    "item" => tag.1 = t("item_game").into(),
                    "speed" => tag.1 = t("speed_game").into(),
                    _ => {}
                }
            }
        }
        Self {
            rows,
            position: Position::default(),
            modified: HashMap::new(),
        }
    }
    pub(super) fn id(&self, i: usize) -> &str {
        &self.rows[i].id
    }
    pub(super) fn entry(&self, id: &str) -> Option<&Entry> {
        self.rows.iter().find(|r| r.id.eq_ignore_ascii_case(id))
    }
    pub(super) fn modifications(&self, id: Option<&str>) -> Option<&str> {
        self.modified.get(id?).map(String::as_str)
    }
    pub(super) fn mark_kart(&mut self, id: String, changes: String) {
        if !changes.is_empty() {
            self.modified.insert(id, changes);
        }
    }
    pub(super) fn set_profile(
        &mut self,
        current: Option<&str>,
        item: Option<u16>,
        changes: String,
    ) -> Option<String> {
        self.modified.clear();
        let i = self.profile_index(current, item)?;
        if self.position.filters.is_empty()
            && self.position.query.is_empty()
            && self.position.row == 0
        {
            self.position.row = i;
        }
        let row = &mut self.rows[i];
        row.highlight_kart(item);
        if !changes.is_empty() {
            self.modified.insert(row.id.clone(), changes);
        }
        Some(row.id.clone())
    }
    // A confirmed choice can be reopened from a different menu. Keep the
    // selected item, but leave the previous search and filters behind.
    fn remember_choice(&mut self, index: usize) -> String {
        self.position = Position::default();
        self.position.row = index;
        self.rows[index].id.clone()
    }
    pub(super) fn pick_kart(
        &mut self,
        garage: Option<&mut Position>,
    ) -> Result<Option<(String, bool)>, String> {
        let garage_open = garage.is_some();
        let page = Page::Karts {
            modified: &self.modified,
            garage: garage_open,
        };
        let selection = choose(
            t("karts"),
            "",
            &self.rows,
            page,
            garage.unwrap_or(&mut self.position),
        )
        .map_err(|e| e.to_string())?;
        Ok(match selection {
            Answer::Pick(i) if !garage_open => Some((self.remember_choice(i), false)),
            Answer::Pick(i) => Some((self.rows[i].id.clone(), false)),
            Answer::Garage(i) => Some((self.rows[i].id.clone(), true)),
            _ => None,
        })
    }
    pub(super) fn profile_index(&self, current: Option<&str>, item: Option<u16>) -> Option<usize> {
        self.rows
            .iter()
            .position(|r| item.is_some_and(|id| r.rarities.iter().any(|(n, _)| *n == id)))
            .or_else(|| {
                self.rows
                    .iter()
                    .position(|r| current.is_some_and(|s| r.id.eq_ignore_ascii_case(s)))
            })
            .or_else(|| {
                self.rows.iter().position(|r| {
                    current.is_some_and(|s| r.name == s || r.aliases.iter().any(|a| a == s))
                })
            })
    }
    pub(super) fn pick(&mut self, kind: &str) -> Result<Option<String>, String> {
        let selection = choose(
            t(kind),
            "",
            &self.rows,
            Page::Catalog(None),
            &mut self.position,
        )
        .map_err(|e| e.to_string())?;
        Ok(match selection {
            Answer::Pick(i) if kind == "characters" => Some(self.remember_choice(i)),
            Answer::Pick(i) => Some(self.rows[i].id.clone()),
            _ => None,
        })
    }
    pub(super) fn label(&self, id: &str) -> Option<&str> {
        self.rows
            .iter()
            .find(|r| r.id.eq_ignore_ascii_case(id) && !r.name.is_empty())
            .map(|r| r.name.as_str())
    }
}

pub(super) fn report(title: &str, lines: Vec<String>) -> Result<(), String> {
    let rows: Vec<_> = lines
        .into_iter()
        .map(|name| Entry {
            id: String::new(),
            name,
            aliases: vec![],
            tags: vec![],
            reason: None,
            accent: None,
            rarities: vec![],
            subtitle: None,
        })
        .collect();
    choose(t(title), "", &rows, Page::Report, &mut Position::default())
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub(super) fn speed(current: Option<&str>) -> Result<Option<String>, String> {
    let rows: Vec<_> = std::iter::once("auto")
        .chain(openkart_runtime::SpeedGrade::ALL.map(|s| s.as_str()))
        .map(|id| Entry::action(id, id))
        .collect();
    let mut pos = Position {
        row: rows
            .iter()
            .position(|r| Some(r.id.as_str()) == current)
            .unwrap_or(0),
        ..Default::default()
    };
    Ok(
        match choose(t("speed"), "", &rows, Page::Catalog(None), &mut pos)
            .map_err(|e| e.to_string())?
        {
            Answer::Pick(i) => Some(rows[i].id.clone()),
            _ => None,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn engine_filters_use_generation_order_and_distinguish_early_karts() {
        use openkart_runtime::DisplayOrder;
        let mut rows = Vec::new();
        for (id, name, grade, expected) in [
            ("burst1", "爆烈 C1", Some("1"), "C1"),
            ("panda1", "熊猫车 G3", Some("1"), "G3"),
            ("practiceR4", "", Some("1"), "R4"),
            ("turtle1", "龟龟车 E2", None, "E2"),
            ("other", "", Some("1"), "PRO"),
            ("kart", "", Some("2"), "SR"),
            ("g3700", "G3700 GT Z7+", Some("3"), "Z7"),
            ("scooter4", "迅影 HT", Some("4"), "HT"),
            ("new", "", Some("5"), "New"),
            ("nine", "", Some("6"), "9"),
            ("waveX", "", Some("7"), "X"),
            ("v1", "", Some("8"), "V1"),
            ("xun", "", Some("9"), "迅"),
        ] {
            let entry = AssetEntry {
                id: id.into(),
                name: Some(name.into()),
                aliases: vec![],
            };
            let label = DisplayOrder::kart_engine(&entry, grade).unwrap();
            assert_eq!(label, expected);
            let mut row = Entry::action(id, "karts");
            row.tags.push(("engine".into(), label.into()));
            rows.push(row);
        }
        let axes = groups(&rows);
        assert_eq!(
            axes[0].values,
            ["迅", "V1", "X", "9", "New", "HT", "Z7", "SR", "PRO", "R4", "G3", "E2", "C1"]
        );
        let mut unknown = AssetEntry {
            id: "saber4".into(),
            name: None,
            aliases: vec![],
        };
        for name in ["G3700", "棉花糖SRX-9", "MINI COOPER-X"] {
            unknown.name = Some(name.into());
            assert_eq!(DisplayOrder::kart_engine(&unknown, None), None);
        }
    }

    #[test]
    fn kart_filters_also_load_without_an_interactive_terminal() {
        let _session = Session(LANGUAGE.replace(None));
        let mut rows = vec![Entry::action("a", "garage"), Entry::action("b", "garage")];
        rows[0].tags = vec![
            ("mode".into(), "speed".into()),
            ("engine".into(), "other".into()),
        ];
        rows[1].tags = vec![
            ("mode".into(), "item".into()),
            ("engine".into(), "X".into()),
        ];
        let browser = Browser::load("karts", rows);
        let axes = groups(&browser.rows);
        assert_eq!(axes[1].values, ["X", "其他 / Other"]);
    }

    #[test]
    fn kart_filter_buckets_partition_all_rows_including_other() {
        let _session = Session(LANGUAGE.replace(Some(0)));
        let mut rows = Vec::new();
        for (id, mode, series, engine) in [
            ("a", "other", "other", "other"),
            ("b", "item", "其它", "V1"),
            ("c", "speed", "etc", "迅"),
            ("d", "speed", "棉花糖", "C1"),
        ] {
            let mut row = Entry::action(id, "karts");
            row.tags = [("mode", mode), ("series", series), ("engine", engine)]
                .map(|(k, v)| (k.into(), v.into()))
                .into();
            rows.push(row);
        }
        let browser = Browser::load("karts", rows);
        let mut view = View {
            heading: "",
            details: "",
            rows: &browser.rows,
            page: Page::Catalog(None),
            axes: groups(&browser.rows),
            hits: vec![],
            warning: String::new(),
        };
        assert_eq!(view.axes.len(), 3);
        assert_eq!(view.axes[1].values, ["棉花糖", "其他"]);
        for axis in 0..view.axes.len() {
            let mut pos = Position {
                filters: vec![None; view.axes.len()],
                group: axis,
                ..Default::default()
            };
            view.update(&mut pos);
            let all = view.hits.clone();
            let mut hits = Vec::new();
            for _ in 0..view.axes[axis].values.len() {
                view.handle(&mut pos, Key::Right, false, 5);
                hits.extend_from_slice(&view.hits);
            }
            assert_eq!(pos.filters[axis].as_deref(), Some("其他"));
            hits.sort_unstable();
            assert_eq!(hits, all);
        }
    }

    #[test]
    fn garage_focus_preserves_race_search_and_uses_the_equipped_variant() {
        let _session = Session(LANGUAGE.replace(Some(0)));
        let mut rows = vec![Entry::action("a", "tracks"), Entry::action("b", "karts")];
        rows[1].rarities = vec![(4, Some(3)), (5, Some(5))];
        let mut browser = Browser::load("karts", rows);
        browser.position.query = "hidden".into();
        browser.position.filters = vec![Some("other".into())];
        browser.set_profile(Some("b"), Some(5), "engine #30".into());
        let mut pos = Position::default();
        pos.row = browser.profile_index(Some("b"), Some(5)).unwrap();
        assert_eq!(pos.row, 1);
        assert_eq!(browser.position.query, "hidden");
        assert_eq!(browser.position.filters.len(), 1);
        let mut view = View {
            heading: "",
            details: "",
            rows: &browser.rows,
            page: Page::Karts {
                modified: &browser.modified,
                garage: false,
            },
            axes: vec![],
            hits: vec![0, 1],
            warning: String::new(),
        };
        let (lines, _, _) = frame::layout(&view, &mut pos, 80, 14, true);
        assert!(lines.iter().any(|line| line.contains("engine #30")));
        let line = lines.iter().find(|s| s.contains("›")).unwrap();
        assert!(line.contains(t("modified")));
        assert!(matches!(
            view.handle(&mut pos, Key::Char('g'), true, 5),
            Some(Answer::Garage(1))
        ));
        assert!(
            line.contains("\x1b[38;2;118;240;233m[") && line.contains("\x1b[38;2;118;240;233m]")
        );
        assert!(view.handle(&mut pos, Key::Char('g'), false, 5).is_none());
        assert_eq!(pos.query, "g");
        assert_eq!(Rarity::Part(2).rgb(), Some([238, 195, 15]));
        assert_eq!(Rarity::Part(0).rgb(), None);
        assert_eq!(Rarity::Kart(8).rgb(), None);
    }

    #[test]
    fn filtering_search_and_confirmation_use_original_indices() {
        let _session = Session(LANGUAGE.replace(Some(0)));
        let mut rows = vec![
            Entry::action("a", "tracks"),
            Entry::action("b", "karts"),
            Entry::action("c", "tracks"),
        ];
        for (i, row) in rows.iter_mut().enumerate() {
            row.tags.push(("theme".into(), (i % 2).to_string()));
            row.aliases.push("needle".into());
        }
        let mut pos = Position {
            filters: vec![None],
            ..Default::default()
        };
        let mut view = View {
            heading: "",
            details: "",
            rows: &rows,
            page: Page::Catalog(None),
            axes: groups(&rows),
            hits: vec![],
            warning: String::new(),
        };
        view.update(&mut pos);
        view.handle(&mut pos, Key::Right, false, 2);
        for c in "needle".chars() {
            view.handle(&mut pos, Key::Char(c), false, 2);
        }
        assert_eq!(view.hits, [0, 2]);
        view.handle(&mut pos, Key::Down, false, 2);
        assert!(matches!(
            view.handle(&mut pos, Key::Enter, false, 2),
            Some(Answer::Pick(2))
        ));
        assert!(view.handle(&mut pos, Key::Esc, false, 2).is_none());
        assert!(pos.query.is_empty());
        view.handle(&mut pos, Key::Char('r'), true, 2);
        assert_eq!(view.hits.len(), 3);
        assert!(matches!(
            view.handle(&mut pos, Key::Delete, false, 2),
            Some(Answer::Back)
        ));
    }
    #[test]
    fn rider_group_spacing_is_not_a_menu_choice() {
        let _session = Session(LANGUAGE.replace(Some(0)));
        for (count, gap, page) in [(5, 1, Page::Cabin), (9, 6, Page::Network)] {
            let mut rows: Vec<_> = (0..count)
                .map(|i| Entry::action(&i.to_string(), "gear"))
                .collect();
            rows[gap].name = "Current kart".into();
            rows[gap].subtitle = Some("Engine · Wheels".into());
            let mut view = View {
                heading: t("home"),
                details: "Menu",
                rows: &rows,
                page,
                axes: vec![],
                hits: vec![],
                warning: String::new(),
            };
            let mut pos = Position::default();
            view.update(&mut pos);
            pos.row = gap - 1;
            view.handle(&mut pos, Key::Down, false, count);
            assert_eq!(pos.row, gap);
            for h in [18, 10] {
                let (lines, _, _) = frame::layout(&view, &mut pos, 80, h, false);
                let i = lines
                    .iter()
                    .position(|s| s.contains("Current kart"))
                    .unwrap();
                if h == 18 {
                    assert!(lines[i - 1].contains(t("loadout")));
                    assert!(!lines[i + 1].contains("Engine"));
                    assert!(lines[h - 2].contains("Engine"));
                }
            }
        }
    }

    #[test]
    fn menu_guidance_and_catalog_editor_share_a_row() {
        let session = Session(LANGUAGE.replace(Some(0)));
        let mut rows = vec![Entry::action("1", "tracks"), Entry::action("2", "karts")];
        rows[0].tags.push(("mode".into(), t("speed_game").into()));
        rows[1].tags.push(("mode".into(), t("item_game").into()));
        let mut view = View {
            heading: t("home"),
            details: "",
            rows: &rows,
            page: Page::Home,
            axes: vec![],
            hits: vec![],
            warning: String::new(),
        };
        let mut pos = Position::default();
        view.update(&mut pos);
        for page in [Page::Home, Page::Race] {
            view.page = page;
            let (before, _, cursor) = frame::layout(&view, &mut pos, 80, 18, false);
            assert!(cursor.is_none() && !before.join("").contains('❯'));
            view.handle(&mut pos, Key::Down, false, 10);
            let (after, _, _) = frame::layout(&view, &mut pos, 80, 18, false);
            assert_ne!(before[16], after[16]);
            assert_eq!(before[17], after[17]);
        }
        view.page = Page::Catalog(None);
        view.axes = groups(&rows);
        pos.filters = vec![Some(t("speed_game").into())];
        view.update(&mut pos);
        for cn in [true, false] {
            session.region(cn);
            for (w, h) in [(11, 6), (23, 7), (49, 11), (80, 18)] {
                let (lines, _, cursor) = frame::layout(&view, &mut pos, w, h, false);
                assert_eq!(cursor, Some(3));
                assert!(lines[h - 2].contains('❯'));
                assert_eq!(lines.len(), h);
                assert!(lines.iter().all(|line| line.width() <= w));
            }
        }
    }

    #[test]
    fn scrolling_and_resizing_keep_the_editor_and_footer_in_place() {
        let session = Session(LANGUAGE.replace(Some(0)));
        let rows = vec![Entry::action("a", "race"); 50];
        let mut view = View {
            heading: t("home"),
            details: "\x1b[2J\n",
            rows: &rows,
            page: Page::Catalog(None),
            axes: vec![],
            hits: vec![],
            warning: String::new(),
        };
        let mut pos = Position::default();
        view.update(&mut pos);
        for (w, h) in [(80, 20), (23, 7), (42, 11)] {
            for key in [Key::End, Key::Up, Key::Home, Key::Down] {
                view.handle(&mut pos, key, false, 3);
                let (lines, visible, _) = frame::layout(&view, &mut pos, w, h, false);
                assert_eq!(lines.len(), h);
                assert!(lines
                    .iter()
                    .all(|s| s.width() <= w && !s.chars().any(char::is_control)));
                assert!((pos.top..pos.top + visible).contains(&pos.row));
                assert!(lines[h - 2].contains('❯'));
            }
        }
        view.page = Page::Race;
        assert!(matches!(
            view.handle(&mut pos, Key::Delete, false, 1),
            Some(Answer::Undo)
        ));
        assert_eq!(t("race"), "计时赛");
        session.region(false);
        assert_eq!(t("race"), "Time trial");
    }
}
