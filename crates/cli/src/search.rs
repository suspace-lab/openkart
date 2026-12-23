//! Shared ranking for list output and explicit run parameters.
use super::AssetEntry;
use std::sync::LazyLock;

#[derive(serde::Deserialize)]
struct SearchTerms {
    skid_suffixes: Vec<String>,
    skid_mark: String,
    anniversary: String,
    limited_edition: String,
}

static ZH_CN: LazyLock<SearchTerms> = LazyLock::new(|| {
    serde_json::from_str(include_str!("search.zh-CN.json")).expect("valid Chinese search terms")
});

fn compact(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap(),
            _ => c,
        })
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Tier {
    ExactId,
    ExactName,
    Full,
    Contains,
    Ordered,
    EditionCandidate,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Rank(pub(super) Tier, usize, usize);

fn score(value: &str, needle: &str) -> Option<Rank> {
    let value = compact(value);
    if value == needle {
        return Some(Rank(Tier::Full, 0, 0));
    }
    if let Some((before, _)) = value.split_once(needle) {
        return Some(Rank(
            Tier::Contains,
            before.chars().count(),
            value.chars().count(),
        ));
    }

    // Prefer tighter subsequences, then earlier starts. Count characters, not bytes.
    let mut chars = value.chars().enumerate();
    let mut start = 0;
    let mut gaps = 0;
    for (i, wanted) in needle.chars().enumerate() {
        let (pos, _) = chars.find(|&(_, c)| c == wanted)?;
        if i == 0 {
            start = pos;
        }
        gaps = pos - start - i;
    }
    Some(Rank(Tier::Ordered, gaps, start))
}

pub(super) fn ranked<'a>(entries: &'a [AssetEntry], query: &str) -> Vec<(Rank, &'a AssetEntry)> {
    let needle = compact(query);
    let hits = literal_ranks(entries, query, &needle);
    if !hits.is_empty() {
        return hits;
    }
    // Keep exact pack names first. Only rewrite specific search vocabulary,
    // never model IDs, equipment categories or unrelated Chinese word order.
    let alias = if let Some(prefix) = ZH_CN
        .skid_suffixes
        .iter()
        .find_map(|suffix| needle.strip_suffix(suffix))
    {
        format!("{prefix}{}", ZH_CN.skid_mark)
    } else if let Some(prefix) = needle.strip_suffix(&ZH_CN.anniversary) {
        let name = prefix.trim_end_matches(|c: char| c.is_ascii_digit());
        if name.is_empty() || name == prefix {
            return hits;
        }
        format!("{}{}{name}", &prefix[name.len()..], ZH_CN.anniversary)
    } else {
        return hits;
    };
    literal_ranks(entries, query, &alias)
}

// A descriptive "limited edition" suffix can help discover candidates.
// Never drop it when selecting a vehicle for a race or a profile edit.
pub(super) fn listed<'a>(entries: &'a [AssetEntry], query: &str) -> Vec<(Rank, &'a AssetEntry)> {
    let hits = ranked(entries, query);
    if hits.is_empty() {
        if let Some(short) = query
            .strip_suffix(&ZH_CN.limited_edition)
            .map(str::trim)
            .filter(|q| q.contains(&ZH_CN.anniversary))
        {
            // Retain the ordering by the shorter query, but never report its
            // match quality as the quality of the original edition request.
            let mut candidates = ranked(entries, short);
            for (rank, _) in &mut candidates {
                rank.0 = Tier::EditionCandidate;
            }
            return candidates;
        }
    }
    hits
}

fn literal_ranks<'a>(
    entries: &'a [AssetEntry],
    query: &str,
    needle: &str,
) -> Vec<(Rank, &'a AssetEntry)> {
    let mut hits = Vec::new();
    for entry in entries {
        let rank = if entry.id.eq_ignore_ascii_case(query) {
            Rank(Tier::ExactId, 0, 0)
        } else if entry.names().any(|name| name.eq_ignore_ascii_case(query)) {
            Rank(Tier::ExactName, 0, 0)
        } else if needle.is_empty() {
            // Punctuation alone is a literal search, never an empty wildcard.
            if !entry.id.contains(query) && !entry.names().any(|name| name.contains(query)) {
                continue;
            }
            Rank(Tier::Contains, 0, 0)
        } else {
            let Some(best) = std::iter::once(entry.id.as_str())
                .chain(entry.names())
                .filter_map(|value| score(value, needle))
                .min()
            else {
                continue;
            };
            best
        };
        hits.push((rank, entry));
    }
    hits.sort_by_key(|&(rank, _)| rank);
    hits
}

pub(super) fn filter_entries<'a>(
    entries: &'a [AssetEntry],
    search: Option<&str>,
) -> Vec<&'a AssetEntry> {
    match search.map(str::trim).filter(|q| !q.is_empty()) {
        Some(query) => listed(entries, query).into_iter().map(|(_, e)| e).collect(),
        None => entries.iter().collect(),
    }
}

// Run already checked exact selectors and pack aliases. Keep existing literal
// candidates (including saved choices) before widening to more permissive matches.
pub(super) fn keyword_matches<'a>(entries: &'a [AssetEntry], query: &str) -> Vec<&'a AssetEntry> {
    let hits = ranked(entries, query);
    let literal = query.to_lowercase();
    let original: Vec<_> = hits
        .iter()
        .filter_map(|&(_, e)| {
            (e.id.to_lowercase().contains(&literal)
                || e.names().any(|n| n.to_lowercase().contains(&literal)))
            .then_some(e)
        })
        .collect();
    if !original.is_empty() {
        return original;
    }
    let Some(&(best, _)) = hits.first() else {
        return Vec::new();
    };
    hits.into_iter()
        .take_while(|(rank, _)| rank.0 == best.0)
        .map(|(_, e)| e)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, name: &str) -> AssetEntry {
        AssetEntry {
            aliases: Vec::new(),
            id: id.into(),
            name: Some(name.into()),
        }
    }

    #[test]
    fn aliases_rank_once_per_model_and_work_for_run() {
        let mut kart = entry("shared", "测试车（网吧）");
        kart.aliases = vec!["测试车".into(), "经典·版".into()];
        let rows = [entry("other", "测试车二代"), kart];
        let hits = ranked(&rows, "测试车");
        assert_eq!(hits.len(), 2);
        let (rank, best) = hits[0];
        assert_eq!(rank.0, Tier::ExactName);
        assert_eq!(best.id, "shared");
        for query in ["经典", "经版", "·"] {
            assert_eq!(keyword_matches(&rows, query), [&rows[1]]);
        }
    }

    #[test]
    fn folds_width_case_and_separators_without_reordering() {
        let rows = [
            entry("village_R01", "城镇 高速公路"),
            entry("kart", "棉花糖·ＳＲ"),
        ];
        for query in [
            "城镇高速公路",
            "城镇高速",
            "高速",
            "城　镇-高，速",
            "城高路",
            "Ｖｉｌｌａｇｅ－ｒ０１",
        ] {
            assert_eq!(filter_entries(&rows, Some(query))[0].id, "village_R01");
        }
        for query in ["棉花糖sr", "棉花糖 S-R", "棉糖ｓＲ"] {
            assert_eq!(filter_entries(&rows, Some(query))[0].id, "kart");
        }
        for query in ["速高", "高高速", "？！", "城镇r01"] {
            assert!(filter_entries(&rows, Some(query)).is_empty());
        }
        assert_eq!(filter_entries(&rows, Some("_")).len(), 1);
    }

    #[test]
    fn anniversary_and_skid_terms_only_suggest_existing_items() {
        let rows = [
            entry("car", "20周年星纸 迅"),
            entry("skid", "方格印迹"),
            entry("wrap", "方格车膜"),
        ];
        for q in ["星纸２０周年", "星纸 20 周年限定版"] {
            assert_eq!(filter_entries(&rows, Some(q)), [&rows[0]]);
        }
        assert!(keyword_matches(&rows, "星纸20周年限定版").is_empty());
        for q in ["方格轮胎印", "方格胎印"] {
            assert_eq!(keyword_matches(&rows, q), [&rows[1]]);
        }
        assert!(filter_entries(&rows, Some("车模")).is_empty());
        assert!(filter_entries(&rows, Some("星纸21周年")).is_empty());
    }

    #[test]
    fn literal_search_precedes_localized_suffix_rewrites() {
        let rows = [
            entry("literal", "方格轮胎印"),
            entry("fallback", "方格印迹"),
        ];
        assert_eq!(keyword_matches(&rows, "方格轮胎印"), [&rows[0]]);
        assert_eq!(filter_entries(&rows, Some("方格轮胎印")), [&rows[0]]);
    }

    #[test]
    fn run_preserves_literal_candidates_when_search_widens() {
        let rows = [
            entry("a", "老城高速"),
            entry("b", "新城高 速"),
            entry("c", "城高架快速"),
        ];
        assert_eq!(filter_entries(&rows, Some("高速")).len(), 3);
        let hits = keyword_matches(&rows, "高速");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "a");
        assert_eq!(keyword_matches(&rows, "高-速").len(), 2);
    }

    #[test]
    fn ranks_both_fields_and_preserves_catalog_order_on_ties() {
        let rows = [
            entry("loose", "大甲乙道"),
            entry("later", "城大道"),
            entry("first", "大道北"),
            entry("tight", "大甲道"),
            entry("full", "大 道"),
            entry("second", "大道南"),
            entry("name", "大道"),
            entry("大道", "其他"),
        ];
        let ids: Vec<_> = filter_entries(&rows, Some("大道"))
            .into_iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(
            ids,
            ["大道", "name", "full", "first", "second", "later", "tight", "loose"]
        );
    }
}
