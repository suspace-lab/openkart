use std::{collections::BTreeMap, sync::OnceLock};

pub(super) fn strings() -> &'static BTreeMap<String, String> {
    static STRINGS: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    STRINGS.get_or_init(|| {
        serde_json::from_str(include_str!("loading_text.json")).expect("valid loading translations")
    })
}

pub(super) fn get(key: &str) -> &'static str {
    &strings()[key]
}
