use super::{attr, boolean, list, text, Result, Value};

const PPL_ROOT: &str = "zeta_/cn/ppl";
pub const P2626_ADVERTISEMENT_CONFIG: &str = "zeta_/cn/ppl/ppl.xml";

fn segment(value: &str) -> Result<&str> {
    if !value.is_empty()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
        Ok(value)
    } else {
        Err(format!("Invalid advertisement theme {value:?}"))
    }
}

/// Offline selection for the admitted P2626 CN archive. Its default assets
/// use their own canonical prefix. The shipped world row can stand in for an
/// omitted default row: their entire archived in-game asset trees are equal.
pub fn p2626_advertisement_directories(config: &Value, theme: &str) -> Result<Vec<String>> {
    let theme = segment(theme)?;
    if config["name"] != "pplGeneral" {
        return Err("Expected pplGeneral advertisement configuration".into());
    }
    let mut ingame = None;
    for group in list(&config["children"]) {
        if attr(group, "groupName", true)? == Some("ingame") && ingame.replace(group).is_some() {
            return Err("Multiple ingame advertisement groups".into());
        }
    }
    let ingame = ingame.ok_or("Missing ingame advertisement group")?;
    let mut default = None;
    let mut world = None;
    for entry in list(&ingame["children"]) {
        let selected = match attr(entry, "folderName", true)? {
            Some("default") => &mut default,
            Some("world") => &mut world,
            _ => continue,
        };
        if selected.replace(boolean(entry, "enable")?).is_some() {
            return Err("Duplicate offline advertisement row".into());
        }
    }
    if default.or(world) != Some(true) {
        return Err("Missing enabled offline advertisement row".into());
    }
    let mut directories = vec![format!("{PPL_ROOT}/ingame/default/{theme}")];
    if let Some(alternates) = list(&config["children"])
        .iter()
        .find(|row| text(&row["name"]) == "altTheme")
    {
        for row in list(&alternates["children"]) {
            let original = attr(row, "orgTheme", true)?;
            let alternate = attr(row, "altTheme", true)?;
            let other = if original == Some(theme) {
                alternate
            } else if alternate == Some(theme) && boolean(row, "mirror")? {
                original
            } else {
                None
            };
            if let Some(other) = other.filter(|other| *other != theme) {
                directories.push(format!("{PPL_ROOT}/ingame/default/{}", segment(other)?));
                break;
            }
        }
    }
    Ok(directories)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(name: &str, attributes: &[(&str, &str)], children: Vec<Value>) -> Value {
        json!({
            "name": name,
            "attributes": attributes.iter().map(|(name, value)| json!({"name": name, "value":value})).collect::<Vec<_>>(),
            "children": children,
        })
    }

    fn group(folders: &[(&str, &str)]) -> Value {
        node(
            "pplGroup",
            &[("groupName", "ingame")],
            folders
                .iter()
                .map(|(folder, enabled)| {
                    node(
                        "ppl",
                        &[("folderName", folder), ("enable", enabled)],
                        vec![],
                    )
                })
                .collect(),
        )
    }

    #[test]
    fn p2626_offline_path_uses_default_prefix_and_preserves_theme_priority() {
        let config = node(
            "pplGeneral",
            &[],
            vec![
                group(&[("camelot", "true"), ("world", "true"), ("village", "true")]),
                node(
                    "altTheme",
                    &[],
                    vec![node(
                        "theme",
                        &[
                            ("orgTheme", "village"),
                            ("altTheme", "village2"),
                            ("mirror", "true"),
                        ],
                        vec![],
                    )],
                ),
            ],
        );
        assert_eq!(
            p2626_advertisement_directories(&config, "village").unwrap(),
            [
                "zeta_/cn/ppl/ingame/default/village",
                "zeta_/cn/ppl/ingame/default/village2",
            ]
        );
        assert_eq!(
            p2626_advertisement_directories(&config, "village2").unwrap()[1],
            "zeta_/cn/ppl/ingame/default/village"
        );
        assert!(p2626_advertisement_directories(&config, "../village").is_err());
    }

    #[test]
    fn p2626_offline_path_rejects_missing_disabled_and_conflicting_rows() {
        for group_rows in [
            vec![],
            vec![group(&[("village", "true")])],
            vec![group(&[("world", "true"), ("default", "false")])],
            vec![group(&[("world", "true"), ("world", "true")])],
            vec![group(&[("default", "true")]), group(&[("default", "true")])],
        ] {
            assert!(p2626_advertisement_directories(
                &node("pplGeneral", &[], group_rows),
                "village"
            )
            .is_err());
        }
        assert!(p2626_advertisement_directories(
            &node("pplGeneral", &[], vec![group(&[("default", "true")])]),
            "village",
        )
        .is_ok());
    }
}
