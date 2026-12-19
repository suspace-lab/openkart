use serde::Deserialize;
use std::sync::OnceLock;

const SOURCE: &str = include_str!("classic-item-classification.json");
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Classes {
    pub devil: Vec<i32>,
    pub rocket: Vec<i32>,
    pub aimed: Vec<i32>,
    pub gear_rocket: Vec<i32>,
    pub route_bomb: Vec<i32>,
    pub timer_bomb: Vec<i32>,
    pub rolling_bomb: Vec<i32>,
    pub infected_bomb: Vec<i32>,
    pub stroke_extra: Vec<i32>,
    pub water_angel: Vec<i32>,
    pub spatial_extra: Vec<i32>,
    pub special_protection: Vec<i32>,
    pub all_protection: Vec<i32>,
}
pub(super) fn classes() -> &'static Classes {
    static CLASSES: OnceLock<Classes> = OnceLock::new();
    CLASSES.get_or_init(|| {
        serde_json::from_str(SOURCE).expect("Invalid shared P872 item classification")
    })
}
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) enum ProtectionMode {
    None,
    Special,
    All,
}
pub(super) fn mode(item: i32, shield: bool, independent: bool) -> ProtectionMode {
    let classes = classes();
    if classes.devil.contains(&item) || classes.special_protection.contains(&item) {
        ProtectionMode::Special
    } else if independent {
        if shield {
            ProtectionMode::Special
        } else {
            ProtectionMode::None
        }
    } else if shield || classes.all_protection.contains(&item) {
        ProtectionMode::All
    } else {
        ProtectionMode::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Case {
        item: i32,
        shield: bool,
        independent: bool,
        mode: ProtectionMode,
    }
    #[test]
    fn shared_protection_classification() {
        let raw: serde_json::Value = serde_json::from_str(SOURCE).unwrap();
        let cases: Vec<Case> = serde_json::from_value(raw["protectionCases"].clone()).unwrap();
        assert!(!cases.is_empty());
        for row in cases {
            assert_eq!(
                mode(row.item, row.shield, row.independent),
                row.mode,
                "item {}",
                row.item
            );
        }
    }
}
