//! Patch only plain block mappings. Always compare the full reparsed tree.
use super::*;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Args)]
pub struct Set {
    /// Repeat PATH=JSON for each replacement.
    #[arg(long, value_name = "PATH=JSON")]
    set: Vec<String>,
    /// Delete a leaf, restoring inherited defaults.
    #[arg(long, value_name = "PATH")]
    unset: Vec<String>,
    /// Print the configuration change as JSON.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    options: Update,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    schema: String,
    #[serde(default)]
    set: BTreeMap<String, Value>,
    #[serde(default)]
    unset: Vec<String>,
}
fn invalid(field: &'static str) -> Failure {
    Failure::new(
        4,
        "invalid_document",
        "Invalid or unsupported configuration setting; inspect `openkart schema --command api.config.patch` for supported keys",
        Some(field),
    )
}
pub(crate) fn player(path: Option<PathBuf>, args: Set) -> Result<(), Failure> {
    let mut set = BTreeMap::new();
    for pair in args.set {
        let (k, v) = pair.split_once('=').ok_or_else(|| invalid("--set"))?;
        if set
            .insert(
                k.to_string(),
                serde_json::from_str::<Value>(v).map_err(|_| invalid("--set"))?,
            )
            .is_some()
        {
            return Err(invalid("--set"));
        }
    }
    let path = crate::config::active_config_path(path.as_deref()).map_err(Failure::legacy)?;
    let bytes = json!({"schema":"openkart.config-patch/1","set":set,"unset":args.unset})
        .to_string()
        .into_bytes();
    let path = std::path::absolute(path).map_err(|e| Failure::legacy(e.to_string()))?;
    let value = files::update(path, files::Edit::SettingsInline(bytes), args.options)?;
    if args.json {
        emit(value)
    } else {
        println!(
            "{} changes, committed={}",
            value["changes"].as_array().unwrap().len(),
            value["committed"]
        );
        Ok(())
    }
}
fn layout(line: usize) -> Failure {
    Failure::new(
        4,
        "unsupported_layout",
        format!(
            "Line {line}: expected unique plain mapping keys and single-line scalars or arrays"
        ),
        Some("--config"),
    )
}
struct Row {
    line: usize,
    start: usize,
    end: usize,
    indent: usize,
}
fn index(text: &str) -> Result<BTreeMap<String, Row>, Failure> {
    let mut stack = Vec::<(usize, &str)>::new();
    let mut rows = BTreeMap::<String, Row>::new();
    let mut offset = 0;
    for (i, raw) in text.split_inclusive('\n').enumerate() {
        let base = offset;
        offset += raw.len();
        let s = raw.trim_end();
        let key = s.trim_start_matches(' ');
        if key.is_empty() || key.starts_with('#') {
            continue;
        }
        let indent = s.len() - key.len();
        let bad = || layout(i + 1);
        // serde_yaml emits indentless block sequences for built-in key arrays.
        if let Some(token) = key.strip_prefix("- ") {
            let path = stack.iter().map(|(_, k)| *k).collect::<Vec<_>>().join(".");
            let row = rows.get_mut(&path).ok_or_else(bad)?;
            if !path.starts_with("controls.profiles.")
                || stack.len() != 4
                || indent < row.indent
                || !plain(token)
                || !matches!(&text[row.end..base], "\n" | "\r\n")
            {
                return Err(bad());
            }
            row.end = base + s.len();
            continue;
        }
        let (name, rest) = key.split_once(':').ok_or_else(bad)?;
        if !plain(name) {
            return Err(bad());
        }
        while stack.last().is_some_and(|(n, _)| *n >= indent) {
            stack.pop();
        }
        if stack.len() > 32 {
            return Err(bad());
        }
        stack.push((indent, name));
        let path = stack.iter().map(|(_, k)| *k).collect::<Vec<_>>().join(".");
        let mut quote = None;
        let mut escape = false;
        let mut value = rest;
        for (j, c) in rest.char_indices() {
            if escape {
                escape = false;
                continue;
            }
            if let Some(q) = quote {
                if c == q {
                    quote = None
                } else if q == '"' && c == '\\' {
                    escape = true
                }
            } else if c == '#' && (j == 0 || rest[..j].ends_with(char::is_whitespace)) {
                value = &rest[..j];
                break;
            } else if matches!(c, '\'' | '"') {
                quote = Some(c)
            } else if matches!(c, '&' | '*' | '!' | '|' | '>' | '{' | '}') {
                return Err(bad());
            }
        }
        if quote.is_some() {
            return Err(bad());
        }
        let start = base + s.len() - rest.len() + value.len() - value.trim_start().len();
        if rows
            .insert(
                path,
                Row {
                    line: base,
                    start,
                    end: start + value.trim().len(),
                    indent,
                },
            )
            .is_some()
        {
            return Err(bad());
        }
    }
    Ok(rows)
}
fn plain(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
}
fn parse(text: &str) -> Result<Value, Failure> {
    let tree: serde_yaml::Value =
        serde_yaml::from_str(text).map_err(|e| layout(e.location().map_or(1, |p| p.line())))?;
    if tree.is_null()
        && text
            .lines()
            .all(|s| s.trim().is_empty() || s.trim_start().starts_with('#'))
    {
        return Ok(json!({}));
    }
    serde_json::to_value(tree).map_err(|_| layout(1))
}
pub(super) fn apply(
    before: &[u8],
    bytes: &[u8],
    file: &std::path::Path,
    field: &'static str,
) -> Result<(Vec<u8>, Vec<Value>), Failure> {
    if bytes.len() > files::LIMIT {
        return Err(invalid(field));
    }
    let patch: Patch = documents::strict_json(bytes, field)?;
    if patch.schema != "openkart.config-patch/1"
        || patch.set.len() + patch.unset.len() == 0
        || patch.set.len() + patch.unset.len() > 256
    {
        return Err(invalid(field));
    }
    let mut text = String::from_utf8(before.to_vec()).map_err(|_| layout(1))?;
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    if text.trim() == "{}" {
        text.clear();
    }
    let mut rows = index(&text)?;
    let mut tree = if text.is_empty() {
        json!({})
    } else {
        parse(&text)?
    };
    if rows.contains_key("window")
        && (rows.contains_key("video") || patch.set.keys().any(|p| p.starts_with("video.")))
    {
        return Err(layout(text[..rows["window"].line].lines().count() + 1));
    }
    let schema = contract::config();
    let props = &schema["properties"];
    let mut seen = BTreeSet::new();
    let mut changes = vec![];
    for (path, new) in patch
        .set
        .into_iter()
        .map(|(p, v)| (p, Some(v)))
        .chain(patch.unset.into_iter().map(|p| (p, None)))
    {
        let parts = path.split('.').collect::<Vec<_>>();
        let valid = match parts.as_slice() {
            [section @ ("video" | "audio" | "defaults"), key] => {
                props[*section]["properties"].get(*key).is_some()
            }
            ["controls", "active"] => true,
            ["controls", "profiles", name, key] => {
                plain(name)
                    && props["controls"]["properties"]["profiles"]["additionalProperties"]
                        ["properties"]
                        .get(*key)
                        .is_some()
            }
            _ => false,
        };
        if !valid {
            return Err(Failure::new(
                4,
                "invalid_document",
                "Unsupported configuration path; inspect `openkart schema --command api.config.patch` for supported keys",
                Some(field),
            ));
        }
        if !seen.insert(path.clone()) || new.as_ref().is_some_and(|v| v.is_null() || v.is_object())
        {
            return Err(invalid(field));
        }
        let pointer = format!("/{}", parts.join("/"));
        let old = tree.pointer(&pointer).cloned();
        if old == new {
            continue;
        }
        if !changes.is_empty() {
            rows = index(&text)?;
        }
        let mut cursor = &mut tree;
        let mut prefix = String::new();
        let mut pos = text.len();
        let mut indent = 0;
        for key in &parts[..parts.len() - 1] {
            if !prefix.is_empty() {
                prefix.push('.')
            }
            prefix.push_str(key);
            if let Some(row) = rows.get(&prefix) {
                pos = text[row.line..]
                    .find('\n')
                    .map_or(text.len(), |n| row.line + n + 1);
                indent = rows
                    .iter()
                    .find(|(p, _)| {
                        p.starts_with(&format!("{prefix}."))
                            && p.matches('.').count() == prefix.matches('.').count() + 1
                    })
                    .map_or(row.indent + 2, |(_, r)| r.indent);
            } else {
                if pos > 0 && !text[..pos].ends_with('\n') {
                    text.insert_str(pos, nl);
                    pos += nl.len()
                }
                let line = format!("{}{key}:{nl}", " ".repeat(indent));
                text.insert_str(pos, &line);
                pos += line.len();
                indent += 2;
            }
            cursor = cursor
                .as_object_mut()
                .ok_or_else(|| layout(1))?
                .entry(*key)
                .or_insert(json!({}));
        }
        let key = *parts.last().unwrap();
        let map = cursor.as_object_mut().ok_or_else(|| layout(1))?;
        if let Some(v) = &new {
            map.insert(key.into(), v.clone());
            let mut repr = v.to_string();
            if let Some(row) = rows.get(&path) {
                if text[row.start..row.end].starts_with('\'') {
                    if let Some(s) = v.as_str() {
                        repr = format!("'{}'", s.replace('\'', "''"))
                    }
                }
                if text[row.start..row.end].contains('\n') {
                    repr.insert(0, ' ')
                }
                text.replace_range(row.start..row.end, &repr)
            } else {
                if pos > 0 && !text[..pos].ends_with('\n') {
                    text.insert_str(pos, nl);
                    pos += nl.len()
                }
                text.insert_str(pos, &format!("{}{key}: {repr}{nl}", " ".repeat(indent)))
            }
        } else {
            map.remove(key);
            let row = rows.get(&path).ok_or_else(|| layout(1))?;
            let end = text[row.end..]
                .find('\n')
                .map_or(text.len(), |n| row.end + n + 1);
            if text[row.end..end].trim_start().starts_with('#') {
                text.replace_range(row.line..row.end, "")
            } else {
                text.replace_range(row.line..end, "");
            }
            if map.is_empty() {
                // Remove empty parent keys while preserving surrounding comment lines.
                for n in (1..parts.len()).rev() {
                    let p = parts[..n].join(".");
                    let r = &rows[&p];
                    let parent = tree
                        .pointer_mut(&format!(
                            "{}",
                            parts[..n - 1]
                                .iter()
                                .map(|k| format!("/{k}"))
                                .collect::<String>()
                        ))
                        .unwrap()
                        .as_object_mut()
                        .unwrap();
                    parent.remove(parts[n - 1]);
                    text.replace_range(r.line..r.end, "");
                    if !parent.is_empty() {
                        break;
                    }
                }
            }
        }
        if parse(&text)? != tree {
            return Err(layout(1));
        }
        changes.push(json!({"path":path,"before":old,"after":new}));
    }
    if tree == json!({}) {
        text.push_str("{}");
        text.push_str(nl)
    }
    let cfg: crate::config::ConfigFile =
        serde_json::from_value(tree.clone()).map_err(|_| invalid(field))?;
    if tree != json!({})
        && serde_yaml::from_str::<crate::config::ConfigFile>(&text).map_err(|_| invalid(field))?
            != cfg
    {
        return Err(invalid(field));
    }
    crate::config::ResolvedConfig::from_file(file, Some(&cfg)).map_err(|_| invalid(field))?;
    Ok((
        if changes.is_empty() {
            before.to_vec()
        } else {
            text.into_bytes()
        },
        changes,
    ))
}
