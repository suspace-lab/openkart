//! Surgical editing for a plain top-level YAML profile key.
use crate::config::ConfigFile;
use serde_yaml::{Mapping, Value};

// Find a trailing comment only if the preceding scalar parses independently
// to exactly the value in the complete document (including quoted '#').
fn suffix<'a>(line: &'a str, original: &Value) -> Result<&'a str, ()> {
    let tail = line.strip_prefix("profile:").ok_or(())?;
    if tail.trim_start().starts_with(['|', '>', '!', '&', '*']) {
        return Err(());
    }
    for end in tail.match_indices('#').map(|(i, _)| i).chain([tail.len()]) {
        if end < tail.len() && !tail[..end].ends_with(char::is_whitespace) {
            continue;
        }
        let raw = tail[..end].trim_end();
        if serde_yaml::from_str::<Value>(raw).as_ref().ok() == Some(original) {
            return Ok(&tail[raw.len()..]);
        }
    }
    Err(())
}

pub(super) fn patch(before: &str, target: Option<&str>) -> Result<String, ()> {
    let parse = |text: &str| {
        serde_yaml::from_str::<ConfigFile>(text).map_err(|_| ())?;
        serde_yaml::from_str::<Mapping>(text).map_err(|_| ())
    };
    let mut expected = parse(before)?;
    let old = expected.remove("profile");
    if let Some(value) = target {
        expected.insert("profile".into(), value.into());
    }
    let value = target.map(|v| serde_json::to_string(v).unwrap());
    let mut out = String::new();
    let mut found = false;
    for raw in before.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\r', '\n']);
        let newline = &raw[line.len()..];
        let text = line.trim_start();
        if text.starts_with('#') || text.is_empty() {
            out.push_str(raw);
            continue;
        }
        // Refuse directives, document markers, aliases and merges. Never
        // serialize the whole mapping back through serde_yaml.
        if ["---", "...", "%", "<<:"]
            .iter()
            .any(|s| text.starts_with(s))
            || (!line.starts_with("profile:")
                && text
                    .split(|c: char| c.is_whitespace() || matches!(c, '[' | '{' | ','))
                    .any(|w| w.starts_with(['&', '*']) || w.starts_with("<<:")))
        {
            return Err(());
        }
        if line.starts_with("profile:") {
            if found {
                return Err(());
            }
            found = true;
            let old = old.as_ref().ok_or(())?;
            let comment = suffix(line, old)?;
            if let Some(value) = &value {
                if target == old.as_str() {
                    out.push_str(raw);
                    continue;
                }
                out.push_str("profile: ");
                out.push_str(value);
            } else if expected.is_empty() {
                out.push_str("{}");
            } else if comment.is_empty() {
                continue;
            }
            out.push_str(comment);
            out.push_str(newline);
        } else if let Some(rest) = line.strip_prefix("{}") {
            if !rest.trim().is_empty() && !rest.trim_start().starts_with('#') {
                return Err(());
            }
            if let Some(value) = &value {
                found = true;
                out.push_str("profile: ");
                out.push_str(value);
                out.push_str(rest);
                out.push_str(newline);
            } else {
                out.push_str(raw)
            }
        } else {
            if text.starts_with('{') && text == line {
                return Err(());
            }
            out.push_str(raw);
        }
    }
    if !found {
        if old.is_some() {
            return Err(());
        }
        if let Some(value) = value {
            let newline = if before.contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            if !out.ends_with('\n') {
                out.push_str(newline)
            }
            out.push_str("profile: ");
            out.push_str(&value);
            if before.ends_with('\n') {
                out.push_str(newline)
            }
        }
    }
    if parse(&out)? != expected {
        return Err(());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_preserves_comments_and_newlines() {
        let before = "# hi\r\nprofile: 'old # file'  # keep\r\nclient: sample";
        let changed = patch(before, Some("new # file")).unwrap();
        assert_eq!(
            changed,
            "# hi\r\nprofile: \"new # file\"  # keep\r\nclient: sample"
        );
        assert_eq!(
            patch(&changed, None).unwrap(),
            "# hi\r\n  # keep\r\nclient: sample"
        );
        let clear = patch("profile: only\n", None).unwrap();
        assert_eq!(patch(&clear, Some("next")).unwrap(), "profile: \"next\"\n");
        assert_eq!(
            patch("client: sample", Some("file")).unwrap(),
            "client: sample\nprofile: \"file\""
        );
    }
}
