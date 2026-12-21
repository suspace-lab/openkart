mod assembly;

use super::{
    inventory::{Inventory, Item},
    read_rig, Rig, PACKS,
};
use crate::{
    assets::Client,
    host::bootstrap::{equipment_configuration, vehicle_tachometer},
    RaceMode,
};
use assembly::{scan, PackCache};
use openkart_race_engine::resources::ResourceAsset;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    path::PathBuf,
};

const GENERATIONS: [&str; 10] = [
    "经典", "PRO", "SR", "Z7", "HT", "New", "Nine", "X", "V1", "迅",
];

#[derive(Default)]
struct Vehicle {
    issues: BTreeMap<String, String>,
    opened: BTreeSet<String>,
    inventory_probes: BTreeSet<String>,
    fields: BTreeSet<(String, String)>,
    mounts: BTreeSet<String>,
    capabilities: BTreeSet<String>,
    hud: String,
    audio: Vec<String>,
}

impl Vehicle {
    fn issue(&mut self, kind: &str, subject: &str, detail: impl Into<String>) {
        self.issues
            .insert(format!("{kind}:{subject}"), detail.into());
    }
    fn observe(&mut self, kind: &str, subject: &str, result: Result<String, String>) {
        match result {
            Ok(path) => {
                self.opened.insert(path);
            }
            Err(error) => self.issue(kind, subject, error),
        }
    }
}

fn known_findings(source: &str) -> Result<BTreeSet<String>, String> {
    let mut findings = BTreeSet::new();
    for line in source
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let mut columns = line.splitn(3, '\t');
        let (Some(pack), Some(ids), Some(issue)) = (columns.next(), columns.next(), columns.next())
        else {
            return Err(format!("invalid vehicle baseline row {line:?}"));
        };
        if !PACKS.contains(&pack) || issue.is_empty() {
            return Err(format!("invalid vehicle baseline row {line:?}"));
        }
        for id in ids.split(',') {
            let (number, ordinal) = id.split_once('#').unwrap_or((id, "1"));
            if number.parse::<u16>().is_err() || ordinal.parse::<usize>().is_err() {
                return Err(format!("invalid vehicle baseline ID {id:?}"));
            }
            if !findings.insert(format!("{pack}\t{id}\t{issue}")) {
                return Err(format!("duplicate vehicle baseline issue in {line:?}"));
            }
        }
    }
    Ok(findings)
}

#[test]
fn original_pack_vehicle_infinite_boost_smoke() -> Result<(), String> {
    let Some(path) = std::env::var_os("OPENKART_TEST_P3563_DATA") else {
        return Ok(());
    };
    use openkart_simulation::{simulate_driving_probe, DrivingProbe};

    let path = PathBuf::from(path);
    let mut client = Client::open(&path)?;
    let inventory = Inventory::load(&mut client)?.ok_or("missing ItemTable")?;
    let rig = read_rig(&mut client, 1636, "whiteKnightXUN")?;
    let (words, _, presentation, grade, _, _, _) = equipment_configuration(
        &mut client,
        &rig.root,
        &rig.graph,
        RaceMode::InfiniteBoost,
        [&inventory.base, &inventory.local],
        &Default::default(),
        None,
    )?;
    assert_eq!(grade, 9);
    assert_eq!(
        vehicle_tachometer(&presentation, grade).as_deref(),
        Some("gui_/tachometer/xun/tacho.bml")
    );
    assert_ne!(words[325], 0., "infinite-boost dual-booster enable");
    assert!(simulate_driving_probe(&words, DrivingProbe::DualClassifier) >= 2.);
    Ok(())
}

#[test]
fn original_pack_vehicle_sweep() -> Result<(), String> {
    let packs: Vec<_> = PACKS
        .into_iter()
        .filter_map(|pack| {
            std::env::var_os(format!("OPENKART_TEST_{pack}_DATA"))
                .map(|path| (pack, PathBuf::from(path)))
        })
        .collect();
    if packs.is_empty() {
        return Ok(());
    }

    let selected_id = std::env::var("OPENKART_TEST_VEHICLE_ID").ok();
    let mut report = String::from("# OpenKart 车辆全量扫描\n\n范围为桌面单人计时赛及无限氮气的车辆表现。有意忽略道具赛必杀、队伍变体和联机专用属性，因为这两种模式不会触发它们。\n\n");
    let mut findings = String::new();
    let mut vehicles = String::new();
    let mut capabilities = String::new();
    let mut fields = BTreeMap::new();
    let mut mounts = BTreeMap::new();
    let known = known_findings(include_str!("known.tsv"))?;
    let mut new = BTreeSet::new();
    let mut observed = BTreeSet::new();
    let mut total = 0;
    let mut diagnostic_counts = BTreeMap::new();
    let mut capability_counts = BTreeMap::new();
    let field_states: BTreeMap<_, _> = include_str!("fields.tsv")
        .lines()
        .filter_map(|line| line.rsplit_once('\t'))
        .collect();
    let known_mounts: BTreeSet<_> = include_str!("mounts.tsv").lines().collect();
    let mut unknown = BTreeSet::new();
    for (pack, path) in packs {
        let mut client = Client::open(&path)?;
        client.omit_asset_suggestions();
        let inventory =
            Inventory::load(&mut client)?.ok_or_else(|| format!("{pack} 缺少 ItemTable"))?;
        let audio = client.entries_with_prefix("sound_/fx/kart")?;
        let (rider_path, rider) =
            client.read_character(if pack == "P872" { "dao" } else { "bazzi" })?;
        let rider_root = super::parent(&rider_path);
        let rider = ResourceAsset::new("model", &rider).map_err(|err| err.to_string())?;
        let mut cache = PackCache::default();
        let mut passed = 0;
        let mut known_issues = 0;
        let mut new_issues = 0;
        let mut candidates_only = 0;
        let mut scanned = 0;
        for ((category, id), item) in inventory
            .items
            .iter()
            .filter(|((kind, _), _)| kind == "kart")
        {
            if selected_id
                .as_deref()
                .is_some_and(|selected| selected != id)
            {
                continue;
            }
            if scanned % 100 == 0 {
                eprintln!("{pack}: {scanned} vehicles scanned");
            }
            let mut row = Vehicle::default();
            row.fields.extend(item.props.keys().cloned());
            if item.ambiguous {
                row.issue("definition", "duplicate-id", "ItemTable ID 重复");
            }
            client.begin_equipment_reads();
            match read_rig(
                &mut client,
                id.split('#')
                    .next()
                    .unwrap()
                    .parse()
                    .map_err(|_| format!("invalid {category} ID {id}"))?,
                &item.name,
            ) {
                Ok(rig) => {
                    if let Err(error) = scan(
                        &mut client,
                        &inventory,
                        item,
                        &rig,
                        &rider,
                        rider_root,
                        &audio,
                        &mut cache,
                        &mut row,
                    ) {
                        row.issue("assembly", "configure", error);
                    }
                }
                Err(error) => row.issue("model", "load", error),
            }
            let reads = client.end_equipment_reads();
            row.opened.extend(
                reads
                    .into_iter()
                    .filter(|path| !row.inventory_probes.contains(path)),
            );
            let grade = item
                .attr("engineGrade")
                .and_then(|g| g.parse::<usize>().ok())
                .unwrap_or(0);
            let generation = GENERATIONS.get(grade).unwrap_or(&"未知");
            for (tag, key) in row.fields {
                let key = format!("{tag}/{key}").to_ascii_lowercase();
                *fields.entry(key.clone()).or_insert(0) += 1;
                if !field_states.contains_key(key.as_str()) {
                    unknown.insert(format!("属性 {key}"));
                }
            }
            for name in row.mounts {
                *mounts.entry(name.clone()).or_insert(0) += 1;
                if !known_mounts.contains(name.as_str()) {
                    unknown.insert(format!("节点 {name}"));
                }
            }
            for capability in row.capabilities {
                *capability_counts.entry(capability.clone()).or_insert(0) += 1;
                writeln!(
                    capabilities,
                    "| {pack} | {id} | {} | {generation} | {capability} |",
                    item.name
                )
                .unwrap();
            }
            let mut regression = false;
            for (issue, detail) in &row.issues {
                *diagnostic_counts
                    .entry(issue.split_once(':').unwrap().0.to_owned())
                    .or_insert(0) += 1;
                let key = format!("{pack}\t{id}\t{issue}");
                let accepted = known.contains(key.as_str());
                if !accepted {
                    new.insert(key.clone());
                    regression = true;
                }
                observed.insert(key);
                writeln!(
                    findings,
                    "| {pack} | {id} | {} | {generation} | {} | {} | {} |",
                    item.name,
                    if accepted { "已知" } else { "新增" },
                    cell(issue),
                    cell(detail)
                )
                .unwrap();
            }
            let status = if regression {
                new_issues += 1;
                "新增"
            } else if row.issues.is_empty() {
                passed += 1;
                "通过"
            } else if row
                .issues
                .keys()
                .all(|key| key.starts_with("booster-resource:"))
            {
                candidates_only += 1;
                "仅生成候选缺失"
            } else {
                known_issues += 1;
                "已知"
            };
            scanned += 1;
            writeln!(
                vehicles,
                "| {pack} | {id} | {} | {generation} | {status} | {} | {} | {} |",
                item.name,
                cell(&row.hud),
                cell(&row.audio.join(", ")),
                cell(&row.opened.into_iter().collect::<Vec<_>>().join(", "))
            )
            .unwrap();
        }
        total += scanned;
        writeln!(
            report,
            "- {pack} 共 {scanned} 辆，{passed} 通过，{candidates_only} 仅生成候选缺失，{known_issues} 有其他已知诊断，{new_issues} 有新增诊断。"
        )
        .unwrap();
    }
    writeln!(report, "\n## 挂点及模型节点（{} 种）\n", mounts.len()).unwrap();
    for (name, count) in mounts {
        writeln!(report, "- `{name}` {count}").unwrap();
    }
    writeln!(report, "\n## 参数及属性（{} 种）\n", fields.len()).unwrap();
    for (name, count) in fields {
        writeln!(
            report,
            "- `{name}` {count}，{}",
            field_states.get(name.as_str()).unwrap_or(&"未知")
        )
        .unwrap();
    }
    report.push_str(
        "\n## 特殊能力\n\n| 包 | ID | 名称 | 代际 | 能力 |\n| --- | --- | --- | --- | --- |\n",
    );
    report.push_str(&capabilities);
    report.push_str("\n## 诊断\n\n| 包 | ID | 名称 | 代际 | 状态 | 分类 | 症状 |\n| --- | --- | --- | --- | --- | --- | --- |\n");
    report.push_str(&findings);
    report.push_str("\n## 诊断计数\n\n");
    for (kind, count) in diagnostic_counts {
        writeln!(report, "- `{kind}` {count}").unwrap();
    }
    report.push_str("\n## 特殊能力计数\n\n");
    for (capability, count) in capability_counts {
        writeln!(report, "- {capability} {count}").unwrap();
    }
    report.push_str("\n## 逐车装配\n\n| 包 | ID | 名称 | 代际 | 状态 | 仪表 | 音效 | 打开的资源 |\n| --- | --- | --- | --- | --- | --- | --- | --- |\n");
    report.push_str(&vehicles);
    let destination = std::env::var_os("OPENKART_TEST_VEHICLE_REPORT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp/openkart-vehicle-sweep.md"));
    std::fs::write(&destination, report).map_err(|error| error.to_string())?;
    if let Some(path) = std::env::var_os("OPENKART_TEST_VEHICLE_LEDGER") {
        std::fs::write(
            path,
            observed
                .into_iter()
                .map(|key| format!("{key}\n"))
                .collect::<String>(),
        )
        .map_err(|error| error.to_string())?;
    }
    assert!(total > 0, "no vehicles scanned");
    assert!(
        unknown.is_empty() && new.is_empty(),
        "{} unclassified keys ({:?}), {} new findings ({:?}). See {}",
        unknown.len(),
        unknown.iter().take(12).collect::<Vec<_>>(),
        new.len(),
        new.iter().take(12).collect::<Vec<_>>(),
        destination.display()
    );
    Ok(())
}

fn cell(value: &str) -> String {
    value.replace('|', "\\|").replace(['\r', '\n'], " ")
}
