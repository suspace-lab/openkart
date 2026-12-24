//! Regression vectors for the item authority using synthetic item rules.
use super::super::equipment_rules::CubeRank;
use super::enchant_rules::{self, EnchantContext};
use super::*;
use crate::race_items::area_ufo::area_ufo_outside;
use serde::{Deserialize, Serialize};

const VECTORS: &str = include_str!("../../tests/fixtures/classic-item-authority-vectors.json");

#[derive(Deserialize)]
struct Fixture {
    schema: u32,
    equipment: Vec<EquipmentVector>,
    protection: Vec<ProtectionVector>,
    siren: Vec<TimingVector<SirenStep>>,
    #[serde(rename = "inventoryLock")]
    inventory_lock: Vec<TimingVector<InventoryStep>>,
    #[serde(rename = "ufoCancel")]
    ufo_cancel: Vec<UfoCancelVector>,
    #[serde(rename = "ufoRadius")]
    ufo_radius: Vec<UfoRadiusVector>,
    #[serde(default)]
    enchant: Vec<EnchantVector>,
}

#[derive(Deserialize)]
struct Draw {
    limit: u32,
    value: u32,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct EnchantTuneWire {
    #[serde(rename = "groupId")]
    group_id: u16,
    tier: u8,
}

fn enchant_context(name: &str) -> EnchantContext {
    EnchantContext {
        item_game: true,
        ai_game: name.contains("aiGame"),
        boss: name.contains("boss"),
    }
}

fn enchant_equipment(tunes: &[EnchantTuneWire]) -> Equipment {
    serde_json::from_value(json!({"enchantAbilities": tunes})).unwrap()
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct EnchantVector {
    id: String,
    operation: String,
    tunes: Vec<EnchantTuneWire>,
    item: i32,
    context: String,
    draws: Vec<Draw>,
    expected: Value,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct EquipmentVector {
    id: String,
    operation: String,
    enchant: Vec<EnchantTuneWire>,
    context: String,
    item: i32,
    kart: i32,
    pet: i32,
    character: i32,
    bonus_card: bool,
    theme: String,
    profile: String,
    rank: Option<CubeRank>,
    level: i32,
    ice_theme: bool,
    map_placed: bool,
    draws: Vec<Draw>,
    expected: Value,
}

impl EquipmentVector {
    fn run(&self, rules: &StoryRules, draws: &[u32]) -> (Choice<Value>, usize) {
        let mut equipment = Equipment {
            kart: self.kart,
            pet: self.pet,
            character: self.character,
            bonus_card: self.bonus_card,
            present: true,
            ..Equipment::default()
        };
        for tune in self.enchant.iter().take(3) {
            if !(101..=120).contains(&tune.group_id) || !(1..=3).contains(&tune.tier) {
                continue;
            }
            equipment.enchant[equipment.enchant_count as usize] =
                tune.group_id * 10 + tune.tier as u16;
            equipment.enchant_count += 1;
        }
        let context = enchant_context(&self.context);
        let mut d = Entropy {
            values: draws,
            cursor: 0,
        };
        let result = match self.operation.as_str() {
            "acquire" => acquisition(rules, self.kart, &self.theme, self.level, self.item, &mut d)
                .map(|item| json!({"item":item})),
            "cubeWeight" => {
                let rank = self.rank.unwrap();
                let profile = &rules.weights[&self.profile];
                d.pick(profile.total(rank) as u32)
                    .map(|roll| json!({"item":profile.choose(rank, roll).unwrap()}))
            }
            "defend" => defense(
                self.item,
                rules,
                &equipment,
                self.ice_theme,
                context,
                &mut d,
            )
            .map(|response| json!({"response":response})),
            "mine" | "forceZone" => mine(
                self.item,
                rules,
                &equipment,
                self.map_placed,
                self.ice_theme,
                context,
                &mut d,
            )
            .map(|result| json!({"response":result.response,"coins":result.coins})),
            "coin" => {
                coins(rules, &equipment, self.item, &mut d).map(|coins| json!({"coins":coins}))
            }
            "firingGift" | "firedGift" => {
                let table = if self.operation == "firingGift" {
                    rules.firing_gains.gifts()
                } else {
                    &rules.fired_gains
                };
                gift(table, self.kart, self.item, &mut d).map(|item| json!({"item":item}))
            }
            operation => panic!("unknown operation {operation}"),
        };
        (result, d.cursor)
    }
}

#[derive(Debug, Deserialize, PartialEq)]
struct SelectedDefense {
    item: i32,
    instance: u64,
}

#[derive(Debug, Deserialize, PartialEq)]
struct ProtectionRecord {
    player: String,
    item: i32,
    instance: u64,
    until: f64,
}

#[derive(Deserialize)]
struct ProtectionVector {
    id: String,
    steps: Vec<ProtectionStep>,
    expected: Vec<ProtectionRecord>,
}

#[derive(Deserialize)]
#[serde(
    tag = "operation",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
enum ProtectionStep {
    Register {
        player: String,
        item: i32,
        instance: u64,
        time: f64,
        life: f64,
    },
    Hit {
        player: String,
        item: i32,
        time: f64,
        #[serde(default)]
        has_shield: bool,
        #[serde(default)]
        independent: bool,
        expected_mode: ProtectionMode,
        expected_defense: Option<SelectedDefense>,
    },
}

#[derive(Deserialize)]
struct TimingVector<T> {
    id: String,
    steps: Vec<T>,
}

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "lowercase")]
enum SirenStep {
    Cast {
        time: f64,
        player: String,
        instance: u64,
    },
    Source {
        time: f64,
        instance: u64,
        owner: Option<String>,
    },
}

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "lowercase")]
enum InventoryStep {
    Hit { time: f64, item: i32, instance: u64 },
    Inventory { time: f64, blocked: bool },
}

#[derive(Debug, Deserialize, PartialEq)]
struct UfoAreaRecord {
    owner: String,
    target: String,
    id: u64,
    until: f64,
}

#[derive(Debug, Deserialize, PartialEq)]
struct UfoChildRecord {
    target: String,
    owner: String,
    id: u64,
    at: f64,
    until: f64,
}

#[derive(Debug, Deserialize, PartialEq)]
struct UfoShotRecord {
    item: i32,
    id: u64,
    targets: Vec<String>,
}

#[derive(Debug, Deserialize, PartialEq)]
struct UfoState {
    areas: Vec<UfoAreaRecord>,
    children: Vec<UfoChildRecord>,
    shots: Vec<UfoShotRecord>,
}

#[derive(Deserialize)]
struct UfoCancelVector {
    id: String,
    targets: Vec<String>,
    initial: UfoState,
    expected: UfoState,
}

impl UfoCancelVector {
    fn assert_cancellation(self) {
        let mut state = State::default();
        state.areas = self
            .initial
            .areas
            .into_iter()
            .map(|area| AreaUfo {
                owner: area.owner,
                target: area.target,
                event: area.id as f64,
                until: area.until,
            })
            .collect();
        state.children = self
            .initial
            .children
            .into_iter()
            .map(|child| {
                (
                    child.target,
                    AreaContact {
                        owner: child.owner,
                        event: child.id as f64,
                        at: child.at,
                        until: child.until,
                    },
                )
            })
            .collect();
        state.clear_ufo_area(&self.targets);
        let mut shots = self.initial.shots;
        for shot in &mut shots {
            clear_ufo_targets(shot.item, &mut shot.targets, &self.targets);
        }
        let actual = UfoState {
            areas: state
                .areas
                .into_iter()
                .map(|area| UfoAreaRecord {
                    owner: area.owner,
                    target: area.target,
                    id: area.event as u64,
                    until: area.until,
                })
                .collect(),
            children: state
                .children
                .into_iter()
                .map(|(target, child)| UfoChildRecord {
                    target,
                    owner: child.owner,
                    id: child.event as u64,
                    at: child.at,
                    until: child.until,
                })
                .collect(),
            shots,
        };
        assert_eq!(actual, self.expected, "{}", self.id);
    }
}

#[derive(Deserialize)]
struct UfoRadiusVector {
    id: String,
    center: [f64; 3],
    point: [f64; 3],
    radius: f64,
    inside: bool,
}

fn state_life(rules: &StoryRules, item: i32, state: &str) -> f64 {
    rules.definitions[&item.to_string()]
        .state(state)
        .map_or(0.0, |row| row.life)
}

fn run_enchant(
    operation: &str,
    rules: &StoryRules,
    equipment: &Equipment,
    context: EnchantContext,
    item: i32,
    d: &mut Entropy,
) -> Choice<Value> {
    use enchant_rules::GainHook;
    Ok(match operation {
        "defense" => json!({
            "phase": defense(item, rules, equipment, false, context, d)?.map(|result| result.phase.name())
        }),
        "shield" => json!({
            "blocked": enchant_rules::defense(&rules.enchant, equipment, item, context, d)?.is_some()
        }),
        "waterEscape" => json!({
            "escaped": enchant_rules::water_escape(&rules.enchant, equipment, item, context, d)?
        }),
        "acquire" => json!({
            "gain": enchant_rules::gain(&rules.enchant, equipment, GainHook::Acquire, item, context, d)?
        }),
        "fired" => json!({
            "gain": enchant_rules::gain(&rules.enchant, equipment, GainHook::Fired, item, context, d)?
        }),
        "firing" => json!({
            "gain": enchant_rules::gain(&rules.enchant, equipment, GainHook::Firing, item, context, d)?
        }),
        "coin" => json!({
            "coins": enchant_rules::coins(&rules.enchant, equipment, context, d)?
        }),
        "twoRocket" => json!({
            "count": if enchant_rules::two_rocket(&rules.enchant, equipment) { 2 } else { 1 }
        }),
        operation => panic!("unknown enchant operation {operation}"),
    })
}

#[test]
fn synthetic_item_authority_vectors() {
    let fixture: Fixture = serde_json::from_str(VECTORS).unwrap();
    assert_eq!(fixture.schema, 1);
    assert!(!fixture.equipment.is_empty() && !fixture.protection.is_empty());
    assert!(!fixture.siren.is_empty() && !fixture.inventory_lock.is_empty());
    assert!(!fixture.ufo_cancel.is_empty() && !fixture.ufo_radius.is_empty());
    assert!(!fixture.enchant.is_empty());
    let rules = synthetic_item_rules();

    for row in fixture.equipment {
        let draws: Vec<_> = row
            .draws
            .iter()
            .map(|draw| {
                assert!(
                    draw.value < draw.limit,
                    "{} has a draw outside the requested range",
                    row.id
                );
                draw.value
            })
            .collect();
        for (index, draw) in row.draws.iter().enumerate() {
            let (partial, used) = row.run(&rules, &draws[..index]);
            assert_eq!(partial, Err(draw.limit), "{} draw {index}", row.id);
            assert_eq!(used, index, "{} draw {index}", row.id);
        }
        let (actual, used) = row.run(&rules, &draws);
        assert_eq!(used, draws.len(), "{} total draws", row.id);
        let mut expected = row.expected;
        if let Some(coins) = expected.get_mut("coins") {
            *coins = json!(coins.as_f64().unwrap());
        }
        assert_eq!(actual.unwrap(), expected, "{}", row.id);
    }

    for row in fixture.enchant {
        let equipment = enchant_equipment(&row.tunes);
        let context = enchant_context(&row.context);
        let draws: Vec<_> = row.draws.iter().map(|draw| draw.value).collect();
        for (index, draw) in row.draws.iter().enumerate() {
            let mut partial = Entropy {
                values: &draws[..index],
                cursor: 0,
            };
            assert_eq!(
                run_enchant(
                    &row.operation,
                    &rules,
                    &equipment,
                    context,
                    row.item,
                    &mut partial
                ),
                Err(draw.limit),
                "{} draw {index}",
                row.id
            );
        }
        let mut d = Entropy {
            values: &draws,
            cursor: 0,
        };
        let mut expected = row.expected;
        if let Some(coins) = expected.get_mut("coins") {
            *coins = json!(coins.as_f64().unwrap());
        }
        assert_eq!(
            run_enchant(
                &row.operation,
                &rules,
                &equipment,
                context,
                row.item,
                &mut d
            )
            .unwrap(),
            expected,
            "{}",
            row.id
        );
        assert_eq!(d.cursor, draws.len(), "{} total draws", row.id);
    }

    for vector in fixture.protection {
        let mut state = State::default();
        for (index, step) in vector.steps.into_iter().enumerate() {
            match step {
                ProtectionStep::Register {
                    player,
                    item,
                    instance,
                    time,
                    life,
                } => {
                    state.protect(player, item, instance as f64, time, life);
                }
                ProtectionStep::Hit {
                    player,
                    item,
                    time,
                    has_shield,
                    independent,
                    expected_mode,
                    expected_defense,
                } => {
                    let protection_mode = mode(item, has_shield, independent);
                    assert_eq!(protection_mode, expected_mode, "{} step {index}", vector.id);
                    let actual = state.defend(&player, time, protection_mode).map(|defense| {
                        SelectedDefense {
                            item: defense.item,
                            instance: defense.event_id as u64,
                        }
                    });
                    assert_eq!(actual, expected_defense, "{} step {index}", vector.id);
                }
            }
        }
        let retained: Vec<_> = state
            .protections
            .iter()
            .map(|ward| ProtectionRecord {
                player: ward.player.clone(),
                item: ward.item,
                instance: ward.event as u64,
                until: ward.until,
            })
            .collect();
        assert_eq!(retained, vector.expected, "{}", vector.id);
    }
    for vector in fixture.siren {
        let mut state = State::default();
        for (index, step) in vector.steps.into_iter().enumerate() {
            match step {
                SirenStep::Cast {
                    time,
                    player,
                    instance,
                } => {
                    state.siren_enter(player, instance as f64, time, state_life(&rules, 24, "Use"));
                }
                SirenStep::Source {
                    time,
                    instance,
                    owner,
                } => {
                    assert_eq!(
                        state.siren_owner(instance as f64, time),
                        owner,
                        "{} step {index}",
                        vector.id
                    );
                }
            }
        }
    }
    for vector in fixture.inventory_lock {
        let mut state = State::default();
        for (index, step) in vector.steps.into_iter().enumerate() {
            match step {
                InventoryStep::Hit {
                    time,
                    item,
                    instance,
                } => {
                    if infected(item) {
                        state.lock(
                            instance as f64,
                            time,
                            state_life(&rules, item, "Affect")
                                + state_life(&rules, item, "PostAffect"),
                        );
                    }
                }
                InventoryStep::Inventory { time, blocked } => {
                    assert_eq!(state.blocked(time), blocked, "{} step {index}", vector.id);
                }
            }
        }
    }
    for vector in fixture.ufo_cancel {
        vector.assert_cancellation();
    }
    for vector in fixture.ufo_radius {
        assert_eq!(
            !area_ufo_outside(vector.center, vector.point, vector.radius),
            vector.inside,
            "{}",
            vector.id,
        );
    }
}
