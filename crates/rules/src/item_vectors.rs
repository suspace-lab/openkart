//! Synthetic item cases and archived classification. See docs/engine/item-authority.zh-CN.md.
use serde::de::DeserializeOwned;
use serde_json::value::RawValue;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

pub(crate) const RULES: &str = include_str!("../tests/fixtures/synthetic-item-rules.json");

// Keep each group's original JSON so each consumer can decode its own input types.
static GROUPS: LazyLock<BTreeMap<&str, &RawValue>> = LazyLock::new(|| {
    let mut groups: BTreeMap<&str, &RawValue> = serde_json::from_str(include_str!(
        "../tests/fixtures/classic-item-authority-vectors.json"
    ))
    .unwrap();
    assert_eq!(groups.remove("schema").unwrap().get(), "1");
    groups
});

pub(crate) fn group<T: DeserializeOwned>(name: &str) -> Vec<T> {
    let rows: Vec<T> = serde_json::from_str(GROUPS[name].get())
        .unwrap_or_else(|e| panic!("invalid {name} vectors: {e}"));
    assert!(!rows.is_empty(), "empty vector group {name}");
    rows
}

#[derive(serde::Deserialize)]
pub(crate) struct Draw {
    pub limit: u32,
    pub value: u32,
}

/// Replay every prefix to verify both the next requested limit and the final result.
pub(crate) fn check_draws<T: std::fmt::Debug + PartialEq>(
    id: &str,
    draws: &[Draw],
    expected: &T,
    run: impl Fn(&mut dyn FnMut(u32) -> Result<u32, u32>) -> Result<T, u32>,
) {
    for prefix in 0..=draws.len() {
        let mut used = 0;
        let actual = run(&mut |limit| {
            let draw = draws[..prefix].get(used).ok_or(limit)?;
            assert_eq!(limit, draw.limit, "{id}");
            assert!(draw.value < limit, "{id}");
            used += 1;
            Ok(draw.value)
        });
        assert_eq!(used, prefix, "{id}");
        if let Some(next) = draws.get(prefix) {
            assert_eq!(actual, Err(next.limit), "{id} draw {prefix}");
        } else {
            assert_eq!(&actual.unwrap(), expected, "{id}");
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AreaContact {
    pub id: String,
    pub source_until: u32,
    pub steps: Vec<AreaStep>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AreaStep {
    pub at: u32,
    pub position: [f64; 3],
    pub active: bool,
    pub parents: usize,
    pub child_until: u32,
    pub hit: bool,
}

#[derive(serde::Deserialize)]
pub(crate) struct GroundContact {
    pub id: String,
    pub item: i32,
    pub local: [f64; 3],
    pub enemy: [f64; 3],
    pub targets: Vec<String>,
}

#[test]
fn classic_item_vector_inventory() {
    #[derive(serde::Deserialize)]
    struct Case {
        id: String,
    }
    let expected = [
        ("ufoRadius", 5),
        ("equipment", 67),
        ("protection", 4),
        ("siren", 3),
        ("inventoryLock", 6),
        ("ufoCancel", 4),
        ("enchant", 19),
        ("specialSlot", 8),
        ("cubeCollect", 9),
        ("sirenContact", 3),
        ("timedCast", 17),
        ("magnetAim", 5),
        ("mapContact", 7),
        ("areaContact", 2),
        ("blastWindows", 16),
        ("groundContact", 3),
    ];
    assert_eq!(GROUPS.len(), expected.len());
    let mut ids = BTreeSet::new();
    for (name, count) in expected {
        let rows = group::<Case>(name);
        assert_eq!(rows.len(), count, "{name}");
        for row in rows {
            assert!(!row.id.trim().is_empty(), "empty ID in {name}");
            assert!(
                ids.insert(row.id.clone()),
                "duplicate ID {} in {name}",
                row.id
            );
        }
    }
    assert_eq!(ids.len(), 178);
}

/// Preserve the original numeric classification as a reference only.
/// Live contacts use the typed race item rules.
#[test]
fn archived_protection_classification() {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Table {
        devil: Vec<i32>,
        special_protection: Vec<i32>,
        all_protection: Vec<i32>,
        protection_cases: Vec<Case>,
    }
    #[derive(serde::Deserialize)]
    struct Case {
        item: i32,
        shield: bool,
        independent: bool,
        mode: String,
    }
    let table: Table = serde_json::from_str(include_str!(
        "../tests/fixtures/classic-item-classification.json"
    ))
    .unwrap();
    assert_eq!(table.protection_cases.len(), 12);
    for row in table.protection_cases {
        let mode = if table.devil.contains(&row.item)
            || table.special_protection.contains(&row.item)
            || (row.independent && row.shield)
        {
            "special"
        } else if !row.independent && (row.shield || table.all_protection.contains(&row.item)) {
            "all"
        } else {
            "none"
        };
        assert_eq!(mode, row.mode, "item {}", row.item);
    }
}
