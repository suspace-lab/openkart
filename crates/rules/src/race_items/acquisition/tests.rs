use super::*;
use crate::item_vectors::{check_draws, group, Draw, RULES};
use serde_json::json;

#[derive(Deserialize)]
struct Fixture {
    #[serde(flatten)]
    acquisition: Acquisition,
    enchant: EnchantRules,
}

impl Fixture {
    fn check(&self, id: &str, source: i32, pickup: Pickup<'_>, draws: &[Draw], expected: i32) {
        check_draws(id, draws, &expected, |draw| {
            self.acquisition
                .resolve(source, pickup, &self.enchant, draw)
        });
    }
}

#[test]
fn synthetic_acquisition_vectors() {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Vector {
        id: String,
        operation: String,
        item: i32,
        kart: i32,
        theme: String,
        level: i32,
        draws: Vec<Draw>,
        expected: Value,
    }
    let fixture: Fixture = serde_json::from_str(RULES).unwrap();
    let mut count = 0;
    for row in group::<Vector>("equipment")
        .into_iter()
        .filter(|r| r.operation == "acquire")
    {
        let pickup = Pickup {
            kart: row.kart,
            theme: &row.theme,
            level: row.level,
            ..Default::default()
        };
        fixture.check(
            &row.id,
            row.item,
            pickup,
            &row.draws,
            row.expected["item"].as_i64().unwrap() as i32,
        );
        count += 1;
    }
    assert_eq!(count, 17);
}

#[test]
fn cube_conversions_between_selection_and_coin_draws() {
    let fixture: Fixture = serde_json::from_str(RULES).unwrap();
    let cases = group::<Value>("cubeCollect");
    // Base items are the results of the recorded weight rolls. Only the
    // grove case has a separate coin draw after each inventory write.
    for (id, sources, coins) in [
        ("collect-rolled-infected-water-bomb", &[9][..], 0),
        ("collect-rolled-banana-to-water-mine", &[8][..], 0),
        (
            "collect-grove-at-radius-and-bonus-threshold",
            &[0, 8][..],
            1,
        ),
        ("collect-kart-cloud-conversion-at-level-one", &[0][..], 0),
    ] {
        let row = cases.iter().find(|r| r["id"] == id).unwrap();
        let pickup = Pickup {
            kart: row["kart"].as_i64().unwrap() as i32,
            theme: row["track"].as_str().unwrap().split_once('_').unwrap().0,
            level: row["level"].as_i64().unwrap() as i32,
            tunes: Tunes::read(&row["enchantAbilities"]),
            context: EnchantContext {
                item_game: true,
                ..Default::default()
            },
            fixed: false,
        };
        let steps = row["steps"].as_array().unwrap();
        assert_eq!(steps.len(), sources.len());
        for (&source, step) in sources.iter().zip(steps) {
            let draws: Vec<Draw> = serde_json::from_value(step["draws"].clone()).unwrap();
            fixture.check(
                id,
                source,
                pickup,
                &draws[1..draws.len() - coins],
                step["expected"]["item"].as_i64().unwrap() as i32,
            );
        }
    }
}

#[test]
fn cloud_miss_falls_back_then_each_stage_uses_the_previous_result() {
    let fixture: Fixture = serde_json::from_value(json!({
        "cloudTransforms":{
            "themes":{"ice":{"1":{"item":8,"probability":20}}},
            "karts":{"7":{"item":9,"probability":30}}
        },
        "transforms":{
            "levels":{"9":{"1":{"item":6,"probability":40}}},
            "karts":{"31":{"7":{"item":8,"probability":60}}}
        },
        "animalBoosters":{"7":{"probability":50}},
        "enchant":{"groups":[{"id":115,"tiers":[{"tier":1,"effects":[
            {"type":"gain","item":8,"gain":37,"prob":70},
            {"type":"gain","item":0,"gain":1,"prob":70}
        ]}]}]}
    }))
    .unwrap();
    let pickup = Pickup {
        kart: 7,
        theme: "ice",
        level: 1,
        tunes: Tunes::read(&json!([{"groupId":115,"tier":1}])),
        ..Default::default()
    };
    let draws = [20, 29, 39, 49, 59, 69].map(|value| Draw { limit: 100, value });
    fixture.check("chain", 0, pickup, &draws, 37);
    fixture.check(
        "fixed still enchants",
        0,
        Pickup {
            fixed: true,
            ..pickup
        },
        &draws[5..],
        1,
    );
}

#[test]
fn matching_course_theme_shadows_level_even_on_miss() {
    let rules = Acquisition::from(json!({"transforms":{
        "themes":{"8":{"ice":{"1":{"item":3,"probability":20},"2":{"item":3,"probability":0},"3":{"item":3}}}},
        "levels":{"8":{"1":{"item":4,"probability":100},"2":{"item":4,"probability":100},"3":{"item":4,"probability":100}}}
    }}));
    for level in 1..=3 {
        let pickup = Pickup {
            theme: "ice",
            level,
            ..Default::default()
        };
        let mut draws = (level == 1).then_some(20);
        assert_eq!(
            rules.convert(8, pickup, |limit| draws.take().ok_or(limit)),
            Ok(8)
        );
        assert!(draws.is_none());
    }
}
