//! Exercise each admitted configuration independently of the ItemTable scan.
use super::{
    choose_rig, equipment_configuration, field_index, inventory::children, resolve_with_tables,
    selection, Client, Inventory, RaceMode, Rig, PARAMS, PARTS,
};
use crate::assets::table_attr;
use serde_json::{json, Value};
use std::{collections::BTreeMap, fmt::Write, path::PathBuf};

const PART_WORDS: [usize; 4] = [268, 283, 277, 309];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Status {
    Wiring,
    ValueMismatch,
    Missing,
    Ignored,
}

#[derive(Default)]
struct TuningReport {
    counts: BTreeMap<&'static str, [usize; 4]>,
    findings: BTreeMap<String, String>,
}

impl TuningReport {
    fn record(&mut self, system: &'static str, option: &str, status: Status, detail: &str) {
        let counts = self.counts.entry(system).or_default();
        counts[status as usize] += 1;
        if matches!(status, Status::Missing | Status::ValueMismatch) || !detail.is_empty() {
            let kind = if status == Status::Missing {
                "missing"
            } else if status == Status::Ignored {
                "ignored"
            } else {
                "value"
            };
            self.findings
                .insert(format!("{system}/{option}/{kind}"), detail.into());
        }
    }

    fn markdown(&self) -> String {
        let mut report = String::from(
            "## 改装选项扫描\n\n| 系统 | 选项 | 接通 | 数值不符 | 漏接 | 有意忽略 |\n| --- | --- | --- | --- | --- | --- |\n",
        );
        for (system, [wired, numeric, missing, ignored]) in &self.counts {
            writeln!(
                report,
                "| {system} | {} | {wired} | {numeric} | {missing} | {ignored} |",
                wired + numeric + missing + ignored
            )
            .unwrap();
        }
        report.push_str("\n以 P3563 原表为数值基准。经典等级点数取 kartLevelClient，加成取 enchant。迅等级点数取 kart12TuningData，迅部件增量取 partsConst。X/V1 对比分数范围与分数变化斜率。Exceed 对比起用百分比、碰撞充能和充能器次数，喷焰场景闭包见物品部分。\n\n");
        report.push_str("组合检查覆盖附魔槽位上限、同组互斥、车型代际准入、不同级别的点数上限，以及部件和进阶同时装配后的叠加。\n\n");
        report.push_str("| 改装选项 | 诊断 |\n| --- | --- |\n");
        for (option, detail) in &self.findings {
            writeln!(
                report,
                "| {option} | {} |",
                detail.replace('|', "&#124;").replace('\n', " ")
            )
            .unwrap();
        }
        report
    }
}

struct Config {
    words: [f64; 512],
    stock: [u16; 4],
    tail_light: Value,
}

fn config(
    client: &mut Client<'_>,
    inventory: &Inventory,
    rig: &Rig,
    request: Value,
) -> Result<Config, String> {
    let mut request = request;
    request["kartItemId"] = rig.id.into();
    let resolved = resolve_with_tables(
        client,
        &rig.name,
        RaceMode::TimeAttack,
        serde_json::from_value(request).map_err(|error| error.to_string())?,
        &inventory.base,
        &inventory.local,
    )?;
    let (words, _, presentation, _, _, _, stock) = equipment_configuration(
        client,
        &rig.root,
        &rig.graph,
        RaceMode::TimeAttack,
        [&inventory.base, &inventory.local],
        &Default::default(),
        Some(&resolved),
    )?;
    Ok(Config {
        words,
        stock,
        tail_light: presentation["tailLampColorSource"].clone(),
    })
}

struct OnKart<'a, 'data> {
    client: &'a mut Client<'data>,
    inventory: &'a Inventory,
    rig: &'a Rig,
    baseline: Config,
}

impl<'a, 'data> OnKart<'a, 'data> {
    fn new(
        client: &'a mut Client<'data>,
        inventory: &'a Inventory,
        rig: &'a Rig,
    ) -> Result<Self, String> {
        let baseline = config(client, inventory, rig, json!({}))?;
        Ok(Self {
            client,
            inventory,
            rig,
            baseline,
        })
    }

    fn apply(&mut self, request: Value) -> Result<Config, String> {
        config(self.client, self.inventory, self.rig, request)
    }

    fn record(
        &mut self,
        report: &mut TuningReport,
        system: &'static str,
        id: &str,
        request: Value,
        expected: &[(usize, f64)],
    ) -> Option<Config> {
        match self.apply(request) {
            Err(error) => {
                report.record(system, id, Status::Missing, &error);
                None
            }
            Ok(actual) => {
                let expected_change = expected.is_empty()
                    || expected
                        .iter()
                        .any(|&(word, wanted)| !close(self.baseline.words[word], wanted));
                let disagreements = expected
                    .iter()
                    .filter_map(|&(word, wanted)| {
                        (!close(actual.words[word], wanted)).then(|| {
                            format!("槽 {word} 原版 {wanted:.8}，装配 {:.8}", actual.words[word])
                        })
                    })
                    .collect::<Vec<_>>();
                if expected_change && actual.words == self.baseline.words {
                    report.record(system, id, Status::Missing, "驾驶向量与原配相同");
                } else if disagreements.is_empty() {
                    report.record(system, id, Status::Wiring, "");
                } else {
                    report.record(
                        system,
                        id,
                        Status::ValueMismatch,
                        &disagreements.join(" / "),
                    );
                }
                Some(actual)
            }
        }
    }
}

fn close(value: f64, expected: f64) -> bool {
    (value - expected).abs() <= 2. * f32::EPSILON as f64 * expected.abs().max(1.)
}

fn xv1_payload(grade: u8, slot: usize, rarity: u8, score: u16) -> Value {
    let sku = grade - 6;
    json!({"xV1Parts": {PARTS[slot]: {
        "family": if grade == 7 { "x" } else { "v1" },
        "slot": PARTS[slot], "itemId": sku, "value": score, "grade": rarity,
    }}})
}

fn range(node: &Value) -> Result<(u16, u16, usize), String> {
    let number = |key| {
        table_attr(node, key)
            .and_then(|value| value.parse::<u16>().ok())
            .ok_or_else(|| format!("score range has no {key}"))
    };
    let (start, end, step) = (number("min")?, number("max")?, number("unit")?);
    if start > end || step == 0 {
        return Err("invalid score range".into());
    }
    Ok((start, end, usize::from(step)))
}

fn xv1(report: &mut TuningReport, kart: &mut OnKart<'_, '_>, grade: u8) -> Result<(), String> {
    let constants = &kart.inventory.x_scores;
    let grid = children(constants)
        .find(|node| node["name"] == "gradeSection")
        .ok_or("missing X/V1 score grid")?;
    let generation = children(grid)
        .find(|node| table_attr(node, "engineGrade") == Some(&grade.to_string()))
        .ok_or("missing X/V1 generation")?;
    for (slot, param) in PARAMS.iter().enumerate() {
        let group = children(generation)
            .find(|node| table_attr(node, "param") == Some(param))
            .ok_or_else(|| format!("missing X/V1 {param} score bands"))?;
        let word = PART_WORDS[slot];
        // The original weightConst gives a slope for each score. The
        // host's body-dependent offset is removed with the first valid score.
        let weights = child(constants, "weightConst")?;
        let weight = children(weights)
            .find(|node| table_attr(node, "name") == Some(param))
            .and_then(|node| table_attr(node, "value"))
            .ok_or("missing X/V1 score weight")?;
        let values: Vec<f64> = weight
            .split(',')
            .map(|value| {
                value
                    .trim()
                    .parse::<f64>()
                    .map_err(|_| format!("invalid X/V1 coefficient {value}"))
            })
            .collect::<Result<_, _>>()?;
        let slope = match slot {
            0 | 1 => {
                1. / values
                    .get(2)
                    .filter(|value| **value > 0.)
                    .ok_or("invalid part divisor")?
            }
            2 => *values.first().ok_or("missing wheel multiplier")?,
            _ => 1.,
        };
        let mut anchor = None;
        for (index, rarity) in ["normal", "rare", "legend", "unique"]
            .into_iter()
            .enumerate()
        {
            let band = children(group)
                .find(|node| node["name"] == rarity)
                .ok_or_else(|| format!("missing X/V1 {rarity} score band"))?;
            let (min, max, step) = range(band)?;
            for score in (min..=max).step_by(step) {
                let id = format!("grade{grade}/{}/{rarity}/{score}", PARTS[slot]);
                let expected: Vec<_> = anchor
                    .map(|(score_at, value)| (word, value + (f64::from(score) - score_at) * slope))
                    .into_iter()
                    .collect();
                if let Some(actual) = kart.record(
                    report,
                    "X/V1 部件",
                    &id,
                    xv1_payload(grade, slot, 4 - index as u8, score),
                    &expected,
                ) {
                    if actual.words[word] != kart.baseline.words[word] && anchor.is_none() {
                        anchor = Some((f64::from(score), actual.words[word]));
                    }
                    if expected.is_empty()
                        && actual.words[word] == kart.baseline.words[word]
                        && actual.words != kart.baseline.words
                    {
                        // A change to an unrelated slot is still a missing projection.
                        report.counts.get_mut("X/V1 部件").unwrap()[Status::Wiring as usize] -= 1;
                        report.record(
                            "X/V1 部件",
                            &id,
                            Status::Missing,
                            &format!("槽 {word} 未改变"),
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

fn child<'a>(node: &'a Value, name: &str) -> Result<&'a Value, String> {
    children(node)
        .find(|row| row["name"] == name)
        .ok_or_else(|| format!("missing {name}"))
}

struct ClassicRules {
    groups: [(String, String); 4],
    budgets: BTreeMap<u8, BTreeMap<u8, u8>>,
    coating: Vec<(u8, u8, u8)>,
}

impl ClassicRules {
    fn read(client: &mut Client<'_>) -> Result<Self, String> {
        let path = format!("zeta_/{}/enchant/kartLevelClient.xml", client.pack_region());
        let bytes = client
            .find(&path)?
            .ok_or("missing original classic progression table")?;
        let table = super::parse_pack_table_root(&path, &bytes)?;
        let effect = child(&table, "KartLevelEffect")?;
        let point_set = child(effect, "PointSet")?;
        let groups = children(point_set)
            .map(|row| {
                Ok((
                    table_attr(row, "name")
                        .ok_or("missing classic slot")?
                        .into(),
                    table_attr(row, "tuneGroupId")
                        .ok_or("missing classic tune group")?
                        .into(),
                ))
            })
            .collect::<Result<Vec<_>, String>>()?
            .try_into()
            .map_err(|_| "expected four classic slots")?;
        let mut budgets = BTreeMap::<u8, BTreeMap<u8, u8>>::new();
        for row in children(child(child(&table, "KartLevelUp")?, "RewardSet")?) {
            let number = |key| {
                table_attr(row, key)
                    .and_then(|value| value.parse::<u8>().ok())
                    .ok_or_else(|| format!("invalid classic reward {key}"))
            };
            let (grade, level, points) = (
                number("engineGrade")?,
                number("kartLevel")?,
                number("point")?,
            );
            if budgets
                .entry(grade)
                .or_default()
                .insert(level, points)
                .is_some()
            {
                return Err(format!("duplicate classic progress award {grade}/{level}"));
            }
        }
        let coating = children(child(effect, "SpecialSlotSet")?)
            .map(|row| {
                let number = |key| {
                    table_attr(row, key)
                        .and_then(|value| value.parse::<u8>().ok())
                        .ok_or_else(|| format!("invalid classic appearance {key}"))
                };
                Ok((
                    number("slotId")?,
                    number("kartLevel")?,
                    number("envMapIdx")?,
                ))
            })
            .collect::<Result<_, String>>()?;
        Ok(Self {
            groups,
            budgets,
            coating,
        })
    }
}

fn classic(
    report: &mut TuningReport,
    kart: &mut OnKart<'_, '_>,
    grade: u8,
    awards: &BTreeMap<u8, u8>,
    groups: &[(String, String); 4],
) -> Result<(), String> {
    let mut budget = 0_u8;
    for (level, award) in
        std::iter::once((0, 0)).chain(awards.iter().map(|(&level, &award)| (level, award)))
    {
        budget += award;
        let zero = json!({"classicProgression": {"level": level, "points": [0, 0, 0, 0]}});
        let expected_stock = kart
            .baseline
            .words
            .into_iter()
            .enumerate()
            .collect::<Vec<_>>();
        kart.record(
            report,
            "经典进阶",
            &format!("grade{grade}/level{level}/stock"),
            zero,
            &expected_stock,
        );
        let mut allocated = [0u8; 4];
        let mut remaining = budget;
        let mut expected = Vec::new();
        for (slot, (_, group)) in groups.iter().enumerate() {
            allocated[slot] = remaining.min(10);
            remaining -= allocated[slot];
            if allocated[slot] != 0 {
                let id = format!("{group}.{}", allocated[slot]);
                let item = kart
                    .inventory
                    .items
                    .get(&("enchant".into(), id.clone()))
                    .ok_or_else(|| format!("missing classic skill {id}"))?;
                expected.extend(authored_delta(item, &kart.baseline));
            }
        }
        if budget > 0 {
            kart.record(
                report,
                "经典等级点数",
                &format!("grade{grade}/level{level}/cap{budget}"),
                json!({"classicProgression": {"level": level, "points": allocated}}),
                &expected,
            );
        }
        if let Some(slot) = allocated.iter_mut().find(|points| **points < 10) {
            *slot += 1;
            if kart
                .apply(json!({"classicProgression": {"level": level, "points": allocated}}))
                .is_ok()
            {
                report.record(
                    "经典等级点数",
                    &format!("grade{grade}/level{level}/overCap{budget}"),
                    Status::ValueMismatch,
                    "超过原版等级点数上限仍通过准入",
                );
            } else {
                report.record(
                    "经典等级点数",
                    &format!("grade{grade}/level{level}/overCap{budget}"),
                    Status::Wiring,
                    "",
                );
            }
        }
        for (slot, (name, group)) in groups.iter().enumerate() {
            for points in 1..=budget.min(10) {
                let id = format!("{group}.{points}");
                let definition = kart
                    .inventory
                    .items
                    .get(&("enchant".into(), id.clone()))
                    .ok_or_else(|| format!("missing authored classic skill {id}"))?;
                let expected = authored_delta(definition, &kart.baseline);
                let mut values = [0; 4];
                values[slot] = points;
                kart.record(
                    report,
                    "经典进阶",
                    &format!("grade{grade}/level{level}/{name}/{points}"),
                    json!({"classicProgression":{"level":level,"points":values}}),
                    &expected,
                );
            }
        }
    }
    Ok(())
}

fn authored_delta(item: &super::Item, baseline: &Config) -> Vec<(usize, f64)> {
    item.props
        .iter()
        .filter_map(|((source, field), value)| {
            if source != "tune" {
                return None;
            }
            let word = field_index(field)?;
            let delta = openkart_resources::parse_decimal_number(value)?;
            Some((word, (baseline.words[word] as f32 + delta as f32) as f64))
        })
        .collect()
}

fn factory(
    report: &mut TuningReport,
    kart: &mut OnKart<'_, '_>,
    classic_groups: &[(String, String); 4],
) {
    for ((kind, id), item) in &kart.inventory.items {
        match kind.as_str() {
            "enchant" => {
                if id
                    .split_once('.')
                    .is_some_and(|(group, _)| classic_groups.iter().any(|(_, id)| id == group))
                {
                    continue;
                }
                if super::flying_pet_promotion(id) {
                    if matches!(id.as_str(), "202.1" | "203.1" | "205.1" | "206.1") {
                        report.record(
                            "工厂附魔",
                            id,
                            Status::Ignored,
                            "飞宠转职组，工厂概率表无此词条",
                        );
                    } else {
                        report.record("工厂附魔", id, Status::Ignored, "");
                    }
                } else if let Some(request) = selection(kind, id, kart.rig, kart.inventory, item) {
                    let expected = authored_delta(item, &kart.baseline);
                    kart.record(report, "工厂附魔", id, request, &expected);
                } else {
                    let speed_effect = item.props.keys().any(|(source, field)| {
                        source == "tune"
                            && matches!(
                                super::inventory::disposition(source, field),
                                Some(super::Key::Bound | super::Key::Missing)
                            )
                    });
                    report.record(
                        "工厂附魔",
                        id,
                        if speed_effect {
                            Status::Missing
                        } else {
                            Status::Ignored
                        },
                        if speed_effect {
                            "目录效果没有可用竞速配置"
                        } else {
                            ""
                        },
                    );
                }
            }
            _ => {}
        }
    }
}

fn plant_parts(report: &mut TuningReport, kart: &mut OnKart<'_, '_>) {
    for ((kind, id), item) in &kart.inventory.items {
        if !matches!(
            kind.as_str(),
            "tuneEnginePatch" | "tuneHandle" | "tuneWheel" | "tuneSupportKit"
        ) {
            continue;
        }
        let system = "旧工厂 AddSpec/SetSpec";
        let option = format!("{kind}/{id}");
        let has_speed_effect = item.props.keys().any(|(source, field)| {
            source == "tune"
                && matches!(
                    super::inventory::disposition(source, field),
                    Some(super::Key::Bound | super::Key::Missing)
                )
        });
        if !has_speed_effect {
            report.record(system, &option, Status::Ignored, "仅库存或其他模式效果");
            continue;
        }
        let Some(request) = selection(kind, id, kart.rig, kart.inventory, item) else {
            report.record(system, &option, Status::Missing, "没有可用目录选择");
            continue;
        };
        match kart.apply(request) {
            Ok(actual) => {
                let tail = item.props.get(&("tune".into(), "tailLampColor".into()));
                let tail_matches = tail.is_none_or(|tail| {
                    actual
                        .tail_light
                        .as_str()
                        .is_some_and(|color| color.split_whitespace().eq(tail.split_whitespace()))
                });
                if !tail_matches {
                    report.record(
                        system,
                        &option,
                        Status::ValueMismatch,
                        "旧工厂尾灯颜色与原表不一致",
                    );
                } else if actual.words != kart.baseline.words || tail.is_some() {
                    report.record(system, &option, Status::Wiring, "");
                } else {
                    report.record(system, &option, Status::Missing, "驾驶向量与原配相同");
                }
            }
            Err(error) => report.record(system, &option, Status::Missing, &error),
        }
    }
}

fn xun_parts(
    report: &mut TuningReport,
    kart: &mut OnKart<'_, '_>,
    alternate: &Rig,
) -> Result<(), String> {
    for ((kind, id), item) in &kart.inventory.items {
        let Some(slot) = super::part_slot(kind).filter(|_| kind.ends_with("12")) else {
            continue;
        };
        let level = id
            .parse::<u16>()
            .map_err(|_| format!("invalid part ID {id}"))?;
        let option = format!("{kind}/{id}");
        let request = json!({"xunParts": {PARTS[slot]: level}});
        if super::p3563_value_only_xun_part(kind, id, item) {
            let error = kart
                .apply(request)
                .err()
                .ok_or_else(|| format!("catalog unexpectedly admits {option}"))?;
            if !error.contains("unknown") && !error.contains("is unavailable") {
                return Err(format!("{option}: {error}"));
            }
            report.record(
                "迅部件",
                &option,
                Status::Ignored,
                "数值表预留的唯一品质部件，原包装备目录无此 ID",
            );
            continue;
        }
        let key = ("part".into(), PARAMS[slot].into());
        let value = item
            .props
            .get(&key)
            .and_then(|value| value.parse::<f64>().ok());
        let compare = |test: &mut OnKart<'_, '_>, report: &mut TuningReport| {
            let word = PART_WORDS[slot];
            let stock = test
                .inventory
                .items
                .get(&(kind.clone(), test.baseline.stock[slot].to_string()))
                .and_then(|stock| stock.props.get(&key))
                .and_then(|value| value.parse::<f64>().ok());
            let expected: Vec<_> = if level == 1 {
                test.baseline.words.into_iter().enumerate().collect()
            } else {
                value
                    .zip(stock)
                    .map(|(value, stock)| (word, test.baseline.words[word] + value - stock))
                    .into_iter()
                    .collect()
            };
            let request = json!({"xunParts": {PARTS[slot]: level}});
            test.record(
                report,
                "迅部件",
                &format!("{kind}/{id}"),
                request,
                &expected,
            );
        };
        if kart.baseline.stock[slot] == level {
            let mut secondary = OnKart::new(kart.client, kart.inventory, alternate)?;
            compare(&mut secondary, report);
        } else {
            compare(kart, report);
        }
    }
    Ok(())
}

fn xun_options(report: &mut TuningReport, kart: &mut OnKart<'_, '_>) -> Result<(), String> {
    let path = format!(
        "zeta_/{}/engine/kart12TuningData.xml",
        kart.client.pack_region()
    );
    let bytes = kart
        .client
        .find(&path)?
        .ok_or("missing original Xun progression table")?;
    let table = super::parse_pack_table_root(&path, &bytes)?;
    let mut budgets = vec![0_usize];
    for row in children(child(&table, "KartLevelUpProb")?) {
        let award = table_attr(row, "tuningPoint")
            .and_then(|point| point.parse::<usize>().ok())
            .ok_or("invalid Xun level point award")?;
        budgets.push(budgets.last().copied().unwrap() + award);
    }
    for (level, &budget) in budgets.iter().enumerate() {
        let zero = json!({"xunProgression": {"level": level, "research": 1,
            "skills": [{"id": 0, "points": 0}, {"id": 0, "points": 0}, {"id": 0, "points": 0}]
        }});
        let expected_stock = kart
            .baseline
            .words
            .into_iter()
            .enumerate()
            .collect::<Vec<_>>();
        kart.record(
            report,
            "迅等级点数",
            &format!("level{level}/stock"),
            zero,
            &expected_stock,
        );
        let mut allocated = [0_usize; 3];
        let mut remaining = budget;
        let mut expected = Vec::new();
        for (index, group) in ["411", "412", "413"].into_iter().enumerate() {
            allocated[index] = remaining.min(5);
            remaining -= allocated[index];
            if allocated[index] != 0 {
                let id = format!("{group}.{}", allocated[index]);
                let definition = kart
                    .inventory
                    .items
                    .get(&("xunSkill".into(), id.clone()))
                    .ok_or_else(|| format!("missing authored Xun skill {id}"))?;
                expected.extend(authored_delta(definition, &kart.baseline));
            }
        }
        let request = |allocated: [usize; 3]| {
            json!({"xunProgression": {"level": level, "research": 1,
                "skills": std::array::from_fn::<_, 3, _>(|index| json!({"id": index + 1, "points": allocated[index]}))
            }})
        };
        if budget > 0 {
            kart.record(
                report,
                "迅等级点数",
                &format!("level{level}/cap{budget}"),
                request(allocated),
                &expected,
            );
        }
        let slot = allocated.iter().position(|points| *points < 5).unwrap_or(0);
        allocated[slot] += 1;
        if kart.apply(request(allocated)).is_ok() {
            report.record(
                "迅等级点数",
                &format!("level{level}/overCap{budget}"),
                Status::ValueMismatch,
                "超过原版等级／槽位点数上限仍通过准入",
            );
        } else {
            report.record(
                "迅等级点数",
                &format!("level{level}/overCap{budget}"),
                Status::Wiring,
                "",
            );
        }
    }
    for ((kind, id), item) in &kart.inventory.items {
        match kind.as_str() {
            "xunSkill" => {
                let expected = authored_delta(item, &kart.baseline);
                if expected.is_empty() {
                    report.record("迅进阶", id, Status::Ignored, "");
                    continue;
                }
                let Some(request) = selection(kind, id, kart.rig, kart.inventory, item) else {
                    return Err(format!("cannot build Xun skill {id}"));
                };
                let points = id.rsplit_once('.').unwrap().1.parse::<usize>().unwrap();
                let skill = request["xunProgression"]["skills"][0]["id"]
                    .as_u64()
                    .ok_or("missing research skill ID")?;
                for (level, &budget) in budgets.iter().enumerate().skip(1) {
                    if points > budget {
                        continue;
                    }
                    for research in 1..=4 {
                        if skill > 3 && research != 4 && (skill - 1) / 3 + 1 != research {
                            continue;
                        }
                        let mut request = request.clone();
                        request["xunProgression"]["level"] = level.into();
                        request["xunProgression"]["research"] = research.into();
                        for other in [1, 2] {
                            request["xunProgression"]["skills"][other] =
                                json!({"id": 0, "points": 0});
                        }
                        kart.record(
                            report,
                            "迅进阶",
                            &format!("research{research}/level{level}/{id}"),
                            request,
                            &expected,
                        );
                    }
                }
            }
            "exceedType" => {
                let Some(request) = selection(kind, id, kart.rig, kart.inventory, item) else {
                    return Err(format!("cannot build Exceed {id}"));
                };
                for level in 0..=5 {
                    let mut request = request.clone();
                    request["exceed"]["upgradeLevel"] = level.into();
                    let id = format!("type{id}/level{level}");
                    if level < 5 {
                        match kart.apply(request) {
                            Err(error) if error.contains("level-5") => {
                                report.record("Exceed", &id, Status::Ignored, "")
                            }
                            Err(error) => report.record("Exceed", &id, Status::Missing, &error),
                            Ok(_) => report.record(
                                "Exceed",
                                &id,
                                Status::ValueMismatch,
                                "提前通过五级准入",
                            ),
                        }
                        continue;
                    }
                    let value = |key: &str| {
                        item.props
                            .get(&("exceed".into(), key.into()))
                            .and_then(|value| value.parse::<f64>().ok())
                    };
                    let fraction = value("accelGaugeMinUsable");
                    let total =
                        request["exceed"]["change"]["fields"]["instAccelGaugeLength"].as_f64();
                    let expected: Vec<_> = [
                        (
                            314,
                            fraction
                                .zip(total)
                                .map(|(percent, total)| total * percent / 100.),
                        ),
                        (317, value("chargeInstAccelGaugeByWall")),
                        (323, value("chargerSystemboosterUseCount")),
                    ]
                    .into_iter()
                    .filter_map(|(word, value)| value.map(|value| (word, value)))
                    .collect();
                    kart.record(report, "Exceed", &id, request, &expected);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn combinations(
    client: &mut Client<'_>,
    inventory: &Inventory,
    factory: &Rig,
    x: &Rig,
    xun: &Rig,
) -> Result<(), String> {
    let mut fixture = OnKart::new(client, inventory, factory)?;
    assert!(fixture
        .apply(json!({"factoryAbilities": [101, 601, 901]}))
        .is_ok());
    assert!(fixture
        .apply(json!({"factoryAbilities": [101, 601, 701, 901]}))
        .is_err());
    assert!(fixture
        .apply(json!({"factoryAbilities": [101, 102]}))
        .is_err());
    let classic = json!({"classicProgression": {"level": 5, "points": [10, 0, 0, 0]}});
    let part = fixture.apply(classic.clone())?.words[72];
    let ability = fixture.apply(json!({"factoryAbilities": [201]}))?.words[72];
    let mut combined = classic;
    combined["factoryAbilities"] = json!([201]);
    let stack = fixture.apply(combined)?.words[72];
    assert!(close(stack, part + ability - fixture.baseline.words[72]));
    assert!(fixture
        .apply(json!({"classicProgression": {"level": 1, "points": [3, 0, 0, 0]}}))
        .is_err());

    let mut fixture = OnKart::new(client, inventory, x)?;
    let score = super::x_score(inventory, 0, 7).ok_or("no X engine score")?;
    let request = xv1_payload(7, 0, 4, score);
    assert!(fixture.apply(request.clone()).is_ok());
    assert!(fixture.apply(json!({"xunParts": {"engine": 2}})).is_err());
    let mut incompatible = request;
    incompatible["xunParts"] = json!({"engine": 2});
    assert!(fixture.apply(incompatible).is_err());

    let mut fixture = OnKart::new(client, inventory, xun)?;
    assert!(fixture.apply(json!({"xunParts": {"engine": 2}})).is_ok());
    let skill = json!({"xunProgression": {"level": 5, "research": 4,
        "skills": [{"id": 7, "points": 5}, {"id": 0, "points": 0}, {"id": 0, "points": 0}]
    }});
    let mut closed_research = skill.clone();
    closed_research["xunProgression"]["research"] = 1.into();
    assert!(fixture.apply(closed_research).is_err());
    let part = fixture.apply(json!({"xunParts": {"engine": 2}}))?.words[268];
    let ability = fixture.apply(skill.clone())?.words[268];
    let mut combined = skill;
    combined["xunParts"] = json!({"engine": 2});
    let stack = fixture.apply(combined)?.words[268];
    assert!(close(stack, part + ability - fixture.baseline.words[268]));
    Ok(())
}

fn sweep(client: &mut Client<'_>, inventory: &Inventory) -> Result<TuningReport, String> {
    let rig = |client: &mut Client<'_>, role| {
        choose_rig(client, inventory, role)?
            .ok_or_else(|| format!("no representative kart for {role}"))
    };
    let (factory_rig, x, v1, xun, second_xun) = (
        rig(client, "factory")?,
        rig(client, "x")?,
        rig(client, "v1")?,
        rig(client, "xun")?,
        rig(client, "xun-secondary")?,
    );
    let mut report = TuningReport::default();
    let classic_rules = ClassicRules::read(client)?;
    for (grade, awards) in classic_rules.budgets {
        let role = format!("classic-{grade}");
        let rig = super::choose_rig_with(client, inventory, &role, |client, rig| {
            config(client, inventory, rig, json!({})).is_ok()
        })?
        .ok_or_else(|| format!("no compatible classic grade {grade} kart"))?;
        classic(
            &mut report,
            &mut OnKart::new(client, inventory, &rig)?,
            grade,
            &awards,
            &classic_rules.groups,
        )?;
    }
    let coating_rig = rig(client, "classic-6")?;
    for (slot, level, index) in classic_rules.coating {
        let request = |level| {
            json!({
                "kartItemId": coating_rig.id,
                "classicProgression": {"level": level, "points": [0, 0, 0, 0]},
                "classicCoatingSlot": slot,
            })
        };
        let actual =
            super::resolved_assembly(client, inventory, &coating_rig, request(level), None);
        let locked =
            super::resolved_assembly(client, inventory, &coating_rig, request(level - 1), None);
        let (status, detail) = match (actual, locked) {
            (Ok(actual), Err(error))
                if actual.cosmetics["wrap"] == index && error.contains("requires level") =>
            {
                (Status::Wiring, String::new())
            }
            (Err(error), _) => (Status::Missing, error),
            _ => (
                Status::ValueMismatch,
                format!("车膜 {index} 或等级 {level} 门禁不符"),
            ),
        };
        report.record(
            "经典进阶车膜",
            &format!("slot{slot}/level{level}"),
            status,
            &detail,
        );
    }
    let level_only = super::resolved_assembly(
        client,
        inventory,
        &coating_rig,
        json!({"kartItemId": coating_rig.id,
            "classicProgression": {"level": 5, "points": [0, 0, 0, 0]}}),
        None,
    )?;
    assert!(level_only.cosmetics["wrap"].is_null());
    let mixed = super::resolved_assembly(
        client,
        inventory,
        &coating_rig,
        json!({"kartItemId": coating_rig.id, "classicCoatingSlot": 1, "partsCoatingId": 1,
            "classicProgression": {"level": 5, "points": [0, 0, 0, 0]}}),
        None,
    );
    assert!(mixed.is_err_and(|error| error.contains("share one slot")));
    factory(
        &mut report,
        &mut OnKart::new(client, inventory, &factory_rig)?,
        &classic_rules.groups,
    );
    let plant = rig(client, "classic")?;
    plant_parts(&mut report, &mut OnKart::new(client, inventory, &plant)?);
    xv1(&mut report, &mut OnKart::new(client, inventory, &x)?, 7)?;
    xv1(&mut report, &mut OnKart::new(client, inventory, &v1)?, 8)?;
    let mut kart = OnKart::new(client, inventory, &xun)?;
    xun_parts(&mut report, &mut kart, &second_xun)?;
    xun_options(&mut report, &mut kart)?;
    combinations(client, inventory, &factory_rig, &x, &xun)?;
    Ok(report)
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn original_pack_tuning_options() -> Result<(), String> {
    let path = PathBuf::from(
        std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("set OPENKART_TEST_P3563_DATA")?,
    );
    let mut client = Client::open(&path)?;
    client.omit_asset_suggestions();
    let inventory = Inventory::load(&mut client)?.ok_or("missing ItemTable")?;
    let report = sweep(&mut client, &inventory)?;
    let path = std::env::var_os("OPENKART_TEST_TUNING_REPORT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("openkart-equipment-tuning.md"));
    std::fs::write(&path, report.markdown()).map_err(|error| error.to_string())?;
    let known: std::collections::BTreeSet<_> = include_str!("known-tuning.txt")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    let new: Vec<_> = report
        .findings
        .keys()
        .filter(|key| !key.ends_with("/ignored") && !known.contains(key.as_str()))
        .collect();
    assert!(
        new.is_empty(),
        "{} new tuning findings: {:?}; see {}",
        new.len(),
        &new[..new.len().min(12)],
        path.display()
    );
    Ok(())
}
