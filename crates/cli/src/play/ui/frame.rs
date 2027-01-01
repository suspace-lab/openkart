use super::{t, Page, Position, View};
use crossterm::terminal;
use std::io::{self, Write};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

// Never let pack strings wrap into another row or control the terminal.
fn fit(raw: &str, width: usize) -> String {
    let mut s = String::new();
    let mut used = 0;
    for c in raw.chars().filter(|c| !c.is_control()) {
        let w = c.width().unwrap_or(0);
        if used + w > width {
            break;
        }
        s.push(c);
        used += w;
    }
    s
}
fn tail(raw: &str, width: usize) -> &str {
    let mut start = raw.len();
    let mut used = 0;
    for (i, c) in raw.char_indices().rev() {
        used += c.width().unwrap_or(0);
        if used > width {
            break;
        }
        start = i;
    }
    &raw[start..]
}
fn paint(s: &str, code: &str, color: bool) -> String {
    if color {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.into()
    }
}
fn heading(title: &str, count: &str, w: usize, color: bool) -> String {
    let brand = " // OpenKart";
    let suffix = if w >= 40 { count } else { "" };
    let prefix = if w >= 32 { brand } else { "" };
    let name = fit(
        &format!("  {title}"),
        w.saturating_sub(prefix.width() + suffix.width() + 1),
    );
    let gap = " ".repeat(w.saturating_sub(prefix.width() + name.width() + suffix.width() + 1));
    format!(
        "{}{}{gap}{}",
        paint(prefix, "1;36", color),
        paint(&name, "1", color),
        paint(suffix, "2", color)
    )
}

fn tabs(axis: &super::Filter, active: Option<&str>, focus: bool, w: usize, color: bool) -> String {
    let mut values = vec![t("all")];
    values.extend(axis.values.iter().map(String::as_str));
    let selected = values.iter().position(|v| Some(*v) == active).unwrap_or(0);
    let lead = fit(
        &format!(" {} {}  ", if focus { "›" } else { " " }, t(&axis.key)),
        w.saturating_sub(6),
    );
    let limit = w.saturating_sub(lead.width() + 2);
    let tab = fit(&format!("[{}]", values[selected]), limit);
    let mut used = tab.width();
    let (mut left, mut right) = (selected, selected);
    loop {
        let old = (left, right);
        if left > 0 && used + values[left - 1].width() + 2 <= limit {
            left -= 1;
            used += values[left].width() + 2;
        }
        if right + 1 < values.len() && used + values[right + 1].width() + 2 <= limit {
            right += 1;
            used += values[right].width() + 2;
        }
        if old == (left, right) {
            break;
        }
    }
    let mut line = paint(&lead, if focus { "1;36" } else { "2" }, color);
    line.push(if left > 0 { '‹' } else { ' ' });
    for (i, v) in values.iter().enumerate().take(right + 1).skip(left) {
        if i > left {
            line.push_str("  ");
        }
        if i == selected {
            line.push_str(&paint(
                &tab,
                if focus {
                    "1;7;36"
                } else if active.is_some() {
                    "1;36"
                } else {
                    "1"
                },
                color,
            ));
        } else {
            line.push_str(&paint(&fit(v, limit), "2", color && !focus));
        }
    }
    if right + 1 < values.len() {
        line.push('›');
    }
    line
}

fn item(
    view: &View,
    pos: &Position,
    row: &super::Entry,
    selected: bool,
    w: usize,
    color: bool,
) -> String {
    let mark = if selected { " › " } else { "   " };
    let key = match view.page {
        Page::Home | Page::Race | Page::Menu | Page::Cabin | Page::Network => {
            format!("{:>2}   ", row.id)
        }
        _ => String::new(),
    };
    let name = if row.name.is_empty() {
        &row.id
    } else {
        &row.name
    };
    let (mut line, width) = if let Some((range, [r, g, b])) = row
        .accent
        .as_ref()
        .filter(|(range, _)| color && name.get(range.clone()).is_some())
    {
        let prefix = fit(&format!("{mark}{key}{}", &name[..range.start]), w);
        let room = w - prefix.width();
        let title = fit(&name[range.clone()], room.saturating_sub(2));
        let style = |s: &str| paint(s, "1;36", selected);
        if title.is_empty() {
            (style(&prefix), prefix.width())
        } else {
            let suffix = fit(&name[range.end..], room - title.width() - 2);
            let rgb = format!("38;2;{r};{g};{b}");
            let line = format!(
                "{}{}{}{}{}",
                style(&prefix),
                paint("[", &rgb, true),
                style(&title),
                paint("]", &rgb, true),
                style(&suffix)
            );
            (line, prefix.width() + title.width() + suffix.width() + 2)
        }
    } else {
        let mut line = fit(&format!("{mark}{key}{name}"), w);
        let width = line.width();
        if selected {
            line = paint(&line, "1;36", color);
        } else if row.reason.is_some() {
            line = paint(&line, "2", color);
        } else if color && !key.is_empty() && line.starts_with(&format!("{mark}{key}")) {
            line = format!(
                "{mark}{}{}",
                paint(&key, "2", true),
                &line[mark.len() + key.len()..]
            );
        }
        (line, width)
    };
    let mut width = width;
    if let Page::Karts { modified, .. } = &view.page {
        if modified.contains_key(&row.id) {
            let badge = format!("  {}", t("modified"));
            if width + badge.width() <= w {
                width += badge.width();
                line.push_str(&paint(&badge, "1;33", color));
            }
        }
    }
    if w >= 56 && !row.tags.is_empty() {
        let tags = row
            .tags
            .iter()
            .filter(|(key, _)| {
                !view
                    .axes
                    .iter()
                    .zip(&pos.filters)
                    .any(|(axis, filter)| axis.key == *key && filter.is_some())
            })
            .filter_map(|(key, value)| match key.as_str() {
                "difficulty" => Some(format!("{} {value}", t(key))),
                "engine" => Some(format!("{} {value:2}", t(key))),
                "mode" => Some(value.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("  ·  ");
        let tags = fit(&tags, w / 3);
        if !tags.is_empty() && width + tags.width() + 4 <= w {
            line.push_str(&" ".repeat(w - width - tags.width() - 2));
            line.push_str(&paint(&tags, if selected { "36" } else { "2" }, color));
        }
    }
    line
}

fn hint(view: &View, pos: &Position) -> String {
    let Some(row) = view.hits.get(pos.row).map(|&i| &view.rows[i]) else {
        return String::new();
    };
    if let Some(info) = &row.subtitle {
        return info.clone();
    }
    let section = match view.page {
        Page::Home => "home",
        Page::Cabin => "cabin",
        Page::Network => "network",
        Page::Race => "race",
        Page::Report => return t("report_hint").into(),
        _ => return row.name.clone(),
    };
    let key = if row.id.is_empty() { "start" } else { &row.id };
    super::translation(&format!("{section}_{key}"))
        .unwrap_or(&row.name)
        .to_owned()
}

fn help<'a>(view: &'a View, pos: &Position, w: usize) -> &'a str {
    if !view.warning.is_empty() {
        return &view.warning;
    }
    let key = match view.page {
        Page::Report => "report_keys",
        Page::Input { .. } if w < 42 => "compact_input",
        Page::Input { .. } => "input_keys",
        Page::Karts { garage: false, .. } if w < 50 => "kart_short",
        Page::Karts { garage: false, .. } if !pos.query.is_empty() => "kart_search",
        Page::Karts { garage: false, .. } => "kart_keys",
        _ if view.page.is_catalog() && !pos.query.is_empty() => "clear",
        _ if view.page.is_catalog() && !view.axes.is_empty() && w < 68 => "compact_filter",
        _ if view.page.is_catalog() && !view.axes.is_empty() => "filter_keys",
        _ if w < 42 => "short",
        Page::Race => "edit_keys",
        Page::Home => "home_keys",
        _ => "keys",
    };
    t(key)
}

fn detail_lines(info: &str, w: usize, indent: usize, limit: usize) -> Vec<String> {
    if limit == 0 || w <= indent + 4 {
        return vec![];
    }
    let mut result = Vec::new();
    let mut line = String::new();
    let width = w - indent;
    for part in info.split(" · ") {
        if !line.is_empty() && line.width() + part.width() + 3 > width {
            if result.len() + 1 == limit {
                line = fit(&line, width - 1) + "…";
                break;
            }
            result.push(format!("{}{line}", " ".repeat(indent)));
            line.clear();
        }
        if !line.is_empty() {
            line.push_str(" · ");
        }
        line.push_str(part);
    }
    result.push(format!("{}{}", " ".repeat(indent), fit(&line, width)));
    result
}

pub(super) fn layout(
    view: &View,
    pos: &mut Position,
    w: usize,
    h: usize,
    color: bool,
) -> (Vec<String>, usize, Option<usize>) {
    let mut lines = Vec::new();
    let rules = h >= 11;
    let room = h - if rules { 3 } else { 2 };
    let count = if matches!(view.page, Page::Home) {
        format!("v{}", env!("CARGO_PKG_VERSION"))
    } else if view.rows.is_empty() {
        String::new()
    } else {
        format!(
            "{} / {}",
            pos.row + usize::from(!view.hits.is_empty()),
            view.hits.len()
        )
    };
    lines.push(heading(view.heading, &count, w, color));
    if room >= 6 {
        let info = match view.page {
            Page::Karts { modified, garage } => {
                let selected = view.hits.get(pos.row).map(|&i| &view.rows[i].id);
                let details = selected
                    .and_then(|id| modified.get(id))
                    .map(String::as_str)
                    .unwrap_or_else(|| t(if garage { "garage_hint" } else { "kart_hint" }));
                let summary = if selected.is_some_and(|id| modified.contains_key(id)) {
                    format!("{}  {details}", t("modified"))
                } else {
                    format!("{}  {details}", t("garage_factory"))
                };
                let limit = if room >= 12 { 2 } else { 1 };
                for line in detail_lines(&summary, w, 3, limit) {
                    lines.push(paint(&line, "36", color));
                }
                String::new()
            }
            Page::Catalog(Some(last)) => format!("   r  {}  {last}", t("last")),
            Page::Race if view.details.is_empty() => format!("   {}", t("setup_hint")),
            _ => format!("   {}", view.details),
        };
        if !info.is_empty() {
            lines.push(paint(&fit(&info, w), "2", color));
        }
    }
    let num_axes = view.axes.len().min(room.saturating_sub(lines.len() + 1));
    let first = (pos.group + 1).saturating_sub(num_axes);
    for i in first..first + num_axes {
        lines.push(tabs(
            &view.axes[i],
            pos.filters[i].as_deref(),
            pos.group == i,
            w,
            color,
        ));
    }
    if room > lines.len() + 6 {
        lines.push(String::new());
    }
    let sections: &[(usize, &str)] = match view.page {
        Page::Cabin => &[(0, "identity"), (1, "loadout"), (4, "records")],
        Page::Network => &[(0, "play_together"), (4, "advanced_rooms"), (6, "loadout")],
        Page::Home => &[(4, "")],
        Page::Race => &[(7, ""), (9, "")],
        _ => &[],
    };
    let mut slots = room - lines.len();
    let mut extra = Vec::new();
    if matches!(view.page, Page::Race) {
        if let Some(info) = view.rows.iter().find_map(|r| r.subtitle.as_deref()) {
            let indent = if w >= 62 { 22 } else { 8 };
            extra = detail_lines(
                info,
                w,
                indent,
                slots.saturating_sub(view.hits.len()).min(2),
            );
            slots -= extra.len();
        }
    }
    let grouped = slots >= view.hits.len() + sections.len();
    let spaced = matches!(view.page, Page::Cabin | Page::Network)
        && slots >= view.hits.len() + sections.len() + 2;
    let visible = slots - if grouped { sections.len() } else { 0 } - if spaced { 2 } else { 0 };
    pos.top = pos
        .top
        .min(pos.row)
        .min(view.hits.len().saturating_sub(visible))
        .max((pos.row + 1).saturating_sub(visible));
    if view.hits.is_empty() && !matches!(view.page, Page::Input { .. }) {
        lines.push(fit(&format!("   {}", t("empty")), w));
    }
    for (n, &idx) in view.hits.iter().enumerate().skip(pos.top).take(visible) {
        if grouped {
            if let Some(&(_, label)) = sections.iter().find(|(start, _)| *start == n) {
                if spaced && n != 0 {
                    lines.push(String::new());
                }
                if label.is_empty() {
                    lines.push(String::new());
                } else {
                    let title = fit(&format!("   {}  ", t(label)), w);
                    let rule = "─".repeat(w.min(49).saturating_sub(title.width()));
                    lines.push(format!(
                        "{}{}",
                        paint(&title, "36", color),
                        paint(&rule, "2", color)
                    ));
                }
            }
        }
        lines.push(item(view, pos, &view.rows[idx], n == pos.row, w, color));
        if view.rows[idx].subtitle.is_some() {
            lines.extend(extra.iter().map(|s| paint(s, "2", color)));
        }
    }
    lines.resize(room, String::new());
    if rules {
        lines.push(paint(&"─".repeat(w), "2", color));
    }
    let cursor = if matches!(view.page, Page::Input { .. }) || view.page.is_catalog() {
        let placeholder = match view.page {
            Page::Input { hint, .. } => hint,
            _ => t("find"),
        };
        let query =
            if matches!(view.page, Page::Input { private: true, .. }) && !pos.query.is_empty() {
                "********"
            } else {
                &pos.query
            };
        let value = tail(query, w.saturating_sub(4));
        let field = if value.is_empty() {
            paint(
                &fit(&format!(" {placeholder}"), w.saturating_sub(4)),
                "2",
                color,
            )
        } else {
            value.into()
        };
        lines.push(format!("{}{field}", paint(" ❯ ", "1;36", color)));
        Some(value.width() + 3)
    } else {
        lines.push(format!(
            "{}{}",
            paint(" • ", "36", color),
            fit(&hint(view, pos), w.saturating_sub(3))
        ));
        None
    };
    let keys = fit(&format!("   {}", help(view, pos, w)), w);
    if view.warning.is_empty() {
        let mut footer = String::new();
        for part in keys.split_inclusive(' ') {
            let key = part.trim_end();
            let normal = matches!(
                key,
                "Ctrl+G"
                    | "↑↓"
                    | "←→"
                    | "Tab"
                    | "Esc"
                    | "Ctrl+R"
                    | "Delete"
                    | "Del"
                    | "Enter"
                    | "Backspace"
            );
            footer.push_str(&paint(part, "2", color && !normal && !key.is_empty()));
        }
        lines.push(footer);
    } else {
        lines.push(paint(&keys, "33", color));
    }
    (lines, visible, cursor)
}

pub(super) struct Frame {
    up: usize,
    restore: bool,
    color: bool,
}
impl Frame {
    pub(super) fn open() -> io::Result<Self> {
        let restore = !terminal::is_raw_mode_enabled()?;
        if restore {
            terminal::enable_raw_mode()?;
        }
        let frame = Self {
            up: 0,
            restore,
            color: std::env::var_os("NO_COLOR").is_none(),
        };
        crossterm::execute!(io::stderr(), crossterm::event::EnableBracketedPaste)?;
        Ok(frame)
    }
    fn rewind(&self) -> String {
        if self.up == 0 {
            "\r".into()
        } else {
            format!("\r\x1b[{}A", self.up)
        }
    }
    pub(super) fn draw(&mut self, view: &View, pos: &mut Position) -> io::Result<usize> {
        let (cols, rows) = terminal::size()?;
        if cols < 12 || rows < 7 {
            return Err(io::Error::other("Terminal too small"));
        }
        let max_height = if matches!(view.page, Page::Network) {
            20
        } else {
            18
        };
        let height = usize::from(rows - 1).min(max_height);
        let width = usize::from(cols - 1).min(100);
        let (lines, visible, col) = layout(view, pos, width, height, self.color);
        let mut buf = format!("\x1b[?25l{}", self.rewind());
        buf.push_str(&lines.join("\x1b[K\r\n"));
        buf.push_str("\x1b[J\x1b[1A\r");
        if let Some(col) = col {
            buf.push_str(&format!("\x1b[{col}C\x1b[?25h"));
        }
        io::stderr().write_all(buf.as_bytes())?;
        self.up = height - 2;
        Ok(visible)
    }
}
impl Drop for Frame {
    fn drop(&mut self) {
        let _ = write!(io::stderr(), "{}\x1b[J\x1b[?25h", self.rewind());
        let _ = crossterm::execute!(io::stderr(), crossterm::event::DisableBracketedPaste);
        if self.restore {
            let _ = terminal::disable_raw_mode();
        }
    }
}

// Display the exact query while it runs, then return to the same anchor.
// Leave normal terminal input and signal handling enabled during the child.
pub(crate) fn loading(command: &str) -> io::Result<()> {
    let (cols, rows) = terminal::size()?;
    let width = usize::from(cols.saturating_sub(1)).clamp(2, 100);
    let mut lines = vec![heading(
        t("loading"),
        "",
        width,
        std::env::var_os("NO_COLOR").is_none(),
    )];
    let mut rest = command;
    while !rest.is_empty() && lines.len() < usize::from(rows.saturating_sub(1)) {
        let line = fit(rest, width);
        rest = &rest[line.len()..];
        lines.push(line);
    }
    write!(
        io::stderr(),
        "{}\r\x1b[{}A",
        lines.join("\r\n"),
        lines.len() - 1
    )
}
