use super::{attr, boolean, list, text, Result, Value};

const PPL_ROOT: &str = "zeta_/cn/ppl";
pub const P2626_ADVERTISEMENT_CONFIG: &str = "zeta_/cn/ppl/ppl.xml";
pub const P3563_ADVERTISEMENT_GENERAL: &str = "zeta_/cn/ppl/ppl.bml";
pub const P3563_ADVERTISEMENT_COMMON: &str = "etc_/ppl.xml";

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

fn ingame_group(config: &Value) -> Result<&Value> {
    if config["name"] != "pplGeneral" {
        return Err("Expected pplGeneral advertisement configuration".into());
    }
    let mut ingame = None;
    for group in list(&config["children"]) {
        if attr(group, "groupName", true)? == Some("ingame") && ingame.replace(group).is_some() {
            return Err("Multiple ingame advertisement groups".into());
        }
    }
    ingame.ok_or_else(|| "Missing ingame advertisement group".into())
}

/// Offline selection for the admitted P2626 CN archive. Its default assets
/// use their own canonical prefix. The shipped world row can stand in for an
/// omitted default row: their entire archived in-game asset trees are equal.
pub fn p2626_advertisement_directories(config: &Value, theme: &str) -> Result<Vec<String>> {
    let ingame = ingame_group(config)?;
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
    theme_directories(config, "default", theme)
}

/// P3563 selects the single authored in-game campaign and reads the theme
/// substitutions from its separate common configuration.
pub fn p3563_advertisement_directories(
    general: &Value,
    common: &Value,
    theme: &str,
) -> Result<Vec<String>> {
    if common["name"] != "pplCommon" {
        return Err("Expected pplCommon advertisement configuration".into());
    }
    let [entry] = list(&ingame_group(general)?["children"]) else {
        return Err("Expected a single in-game advertisement campaign".into());
    };
    if !boolean(entry, "enable")? {
        return Err("In-game advertisement campaign is disabled".into());
    }
    let folder = attr(entry, "folderName", true)?.ok_or("Missing advertisement folder")?;
    theme_directories(common, folder, theme)
}

/// Resolve a selected campaign's texture directories in authored priority
/// order. A reverse substitution is valid only for a mirrored pair.
pub fn theme_directories(config: &Value, folder: &str, theme: &str) -> Result<Vec<String>> {
    let mount = format!("{PPL_ROOT}/ingame/{}", segment(folder)?);
    let theme = segment(theme)?;
    let mut directories = vec![format!("{mount}/{theme}")];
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
                directories.push(format!("{mount}/{}", segment(other)?));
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
    fn campaign_theme_fallback_obeys_mirror_and_validates_segments() {
        let config = |mirror| {
            node(
                "pplGeneral",
                &[],
                vec![node(
                    "altTheme",
                    &[],
                    vec![node(
                        "theme",
                        &[
                            ("orgTheme", "village"),
                            ("altTheme", "forest"),
                            ("mirror", mirror),
                        ],
                        vec![],
                    )],
                )],
            )
        };
        assert_eq!(
            theme_directories(&config("true"), "default", "forest").unwrap(),
            [
                "zeta_/cn/ppl/ingame/default/forest",
                "zeta_/cn/ppl/ingame/default/village",
            ]
        );
        assert_eq!(
            theme_directories(&config("false"), "default", "forest").unwrap(),
            ["zeta_/cn/ppl/ingame/default/forest"]
        );
        assert!(theme_directories(&config("true"), "../default", "forest").is_err());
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

    #[test]
    fn p3563_uses_the_active_campaign_and_common_theme_fallback() {
        let general = node("pplGeneral", &[], vec![group(&[("tomb", "true")])]);
        let common = node(
            "pplCommon",
            &[],
            vec![node(
                "altTheme",
                &[],
                vec![node(
                    "theme",
                    &[("orgTheme", "abyss"), ("altTheme", "village")],
                    vec![],
                )],
            )],
        );
        assert_eq!(
            p3563_advertisement_directories(&general, &common, "abyss").unwrap(),
            [
                "zeta_/cn/ppl/ingame/tomb/abyss",
                "zeta_/cn/ppl/ingame/tomb/village",
            ]
        );
        assert_eq!(
            p3563_advertisement_directories(&general, &common, "village").unwrap(),
            ["zeta_/cn/ppl/ingame/tomb/village"]
        );
        assert!(p3563_advertisement_directories(
            &node(
                "pplGeneral",
                &[],
                vec![group(&[("tomb", "true"), ("world", "true")])],
            ),
            &common,
            "abyss",
        )
        .is_err());
    }
}
