use super::*;
use crate::item_vectors::{group, RULES};
use serde_json::json;

#[derive(Deserialize)]
struct Draw {
    limit: u32,
    value: u32,
}

#[derive(Deserialize)]
struct Vector {
    id: String,
    operation: String,
    tunes: Value,
    #[serde(default)]
    item: i32,
    context: String,
    draws: Vec<Draw>,
    expected: Value,
}

fn synthetic_rules() -> EnchantRules {
    #[derive(Deserialize)]
    struct Fixture {
        enchant: EnchantRules,
    }
    serde_json::from_str::<Fixture>(RULES).unwrap().enchant
}

impl Vector {
    fn run(&self, rules: &EnchantRules, draw: impl FnMut(u32) -> Choice<u32>) -> Choice<Value> {
        let tunes = Tunes::read(&self.tunes);
        let context = EnchantContext {
            item_game: true,
            ai_game: self.context == "aiGame",
            boss: false,
        };
        let item = self.item;
        Ok(match self.operation.as_str() {
            "defense" | "shield" | "waterEscape" => {
                let outcome = rules.defense(tunes, item, context, draw)?;
                match self.operation.as_str() {
                    "shield" => json!({"blocked":outcome.is_some()}),
                    "waterEscape" => {
                        json!({"escaped":outcome == Some(DefenseOutcome::WaterEscape)})
                    }
                    // Labels used by the synthetic defense cases.
                    _ => json!({"phase":outcome.map(|result| match result {
                        DefenseOutcome::Block => "Escape",
                        DefenseOutcome::WaterEscape => "EscapeAffect",
                    })}),
                }
            }
            "coin" => json!({"coins":rules.coins(tunes, context, draw)?}),
            "twoRocket" => json!({"count":if rules.two_rocket(tunes) {2} else {1}}),
            op => {
                let hook = match op {
                    "acquire" => GainHook::Acquire,
                    "fired" => GainHook::Fired,
                    "firing" => GainHook::Firing,
                    _ => panic!("unknown enchant operation {op}"),
                };
                json!({"gain":rules.gain(tunes, hook, item, context, draw)?})
            }
        })
    }
}

#[test]
fn synthetic_enchant_vectors() {
    let rules = synthetic_rules();
    for mut row in group::<Vector>("enchant") {
        if let Some(coins) = row.expected.get_mut("coins") {
            *coins = json!(coins.as_f64().unwrap());
        }
        for prefix in 0..=row.draws.len() {
            let mut used = 0;
            let actual = row.run(&rules, |limit| {
                let draw = row.draws[..prefix].get(used).ok_or(limit)?;
                assert_eq!(limit, draw.limit, "{}", row.id);
                assert!(draw.value < limit);
                used += 1;
                Ok(draw.value)
            });
            assert_eq!(used, prefix, "{}", row.id);
            if let Some(next) = row.draws.get(prefix) {
                assert_eq!(actual, Err(next.limit), "{} draw {prefix}", row.id);
            } else {
                assert_eq!(actual.unwrap(), row.expected, "{}", row.id);
            }
        }
    }
}

#[test]
fn first_three_valid_slots_preserve_order_and_duplicates() {
    let rules = synthetic_rules();
    let tunes = Tunes::read(&json!([
        {"groupId":1,"tier":3}, {"groupId":116,"tier":4},
        {"groupId":101,"tier":2}, {"groupId":101,"tier":2},
        {"groupId":116,"tier":1}, {"groupId":117,"tier":3}
    ]));
    assert!(!rules.two_rocket(tunes));
    assert_eq!(
        rules.defense(Tunes::default(), 9, Default::default(), Err),
        Ok(None)
    );
    for (draws, outcome) in [
        (&[13, 12][..], DefenseOutcome::Block),
        (&[13, 13, 0][..], DefenseOutcome::WaterEscape),
    ] {
        let mut draws = draws.iter().copied();
        assert_eq!(
            rules.defense(tunes, 9, Default::default(), |limit| draws
                .next()
                .ok_or(limit)),
            Ok(Some(outcome))
        );
        assert_eq!(draws.next(), None);
    }
}

#[test]
fn ineligible_effects_skip_draws_and_eligible_extremes_still_roll() {
    let rules = EnchantRules::read(&json!({"groups":[{"id":106,"tiers":[{"tier":1,"effects":[
        {"type":"gain","item":2,"gain":8,"prob":100},
        {"type":"gain","item":1,"gain":9,"prob":100,"gameType":"unknown"},
        {"type":"gain","item":1,"gain":2,"prob":0},
        {"type":"gain","item":1,"gain":3,"prob":100,"gameType":"BossGame"},
        {"type":"gain","item":1,"gain":4,"prob":100,"gameType":"withoutBossFlag"},
        {"type":"gain","item":1,"gain":5,"prob":100,"gameType":"withoutBoss"}
    ]}]}]}));
    let tunes = Tunes::read(&json!([{"groupId":106,"tier":1}]));
    for (boss, expected) in [(true, 3), (false, 4)] {
        let context = EnchantContext {
            boss,
            ..Default::default()
        };
        let mut draws = [0, 99].into_iter();
        assert_eq!(
            rules.gain(tunes, GainHook::Acquire, 1, context, |limit| draws
                .next()
                .ok_or(limit)),
            Ok(Some(expected))
        );
        assert_eq!(draws.next(), None);
    }
}
