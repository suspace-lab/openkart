mod inspect;
use self::inspect::{canonical, scan, Track};
use crate::{
    assets::{AssetKind, Client},
    discovery::load_track_laps,
    SpeedGrade,
};
use openkart_resources::parse_model;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    path::PathBuf,
};

const PACKS: [&str; 6] = ["P3563", "P872", "P1141", "P1243", "P1616", "P2626"];
const BASELINE: &str = include_str!("baseline.tsv");
const KEYS: &str = include_str!("keys.tsv");

fn line(text: &str) -> String {
    text.replace(['\n', '\r', '\t', '\0'], " ")
}

fn ignored_course(pack: &str, id: &str) -> Option<&'static str> {
    let (folder, _) = id.split_once(':').unwrap_or((id, ""));
    match (pack, folder) {
        ("P3563" | "P872", "village_C101" | "village_C108" | "village_C114" | "village_C116") => {
            return Some("驾照考试由专用阶段处理金币目标、攻击和路线事件");
        }
        (
            "P3563" | "P872",
            "forest_B01" | "ice_B01" | "village_B01" | "village_B02" | "village_B03"
            | "village_B04",
        ) => {
            return Some("奖励关使用独立的金币和宝石收集规则");
        }
        ("P3563", "pirate_P01") => {
            return Some("钓鱼场景，原课程引用 RoadObj02 但未放置任何 ToRoad");
        }
        _ => {}
    }
    let (lesson, section) = folder.strip_prefix("village_L")?.split_once('_')?;
    if lesson.bytes().all(|byte| byte.is_ascii_digit())
        && section
            .split('_')
            .next()
            .is_some_and(|part| part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        Some("驾照练习使用独立的路线事件与过关规则")
    } else {
        None
    }
}

#[test]
fn original_pack_track_sweep() -> Result<(), String> {
    let packs: Vec<_> = PACKS
        .iter()
        .filter_map(|pack| {
            std::env::var_os(format!("OPENKART_TEST_{pack}_DATA"))
                .map(|path| (*pack, PathBuf::from(path)))
        })
        .collect();
    if packs.is_empty() {
        eprintln!("track sweep skipped: set OPENKART_TEST_P*_DATA");
        return Ok(());
    }
    let keys: BTreeMap<_, _> = KEYS
        .lines()
        .filter(|row| !row.is_empty() && !row.starts_with('#'))
        .map(|row| {
            let (key, classification) = row
                .split_once('\t')
                .ok_or("missing property classification")?;
            let (state, reason) = classification
                .split_once('\t')
                .ok_or("missing classification reason")?;
            if !matches!(state, "接入" | "有意忽略" | "已知漏接") || reason.trim().is_empty()
            {
                return Err(format!("invalid classification for {key}"));
            }
            Ok((key, (state, reason)))
        })
        .collect::<Result<_, String>>()?;
    let mut baseline = BTreeSet::new();
    for row in BASELINE
        .lines()
        .filter(|row| !row.is_empty() && !row.starts_with('#'))
    {
        let fields: Vec<_> = row.split('\t').collect();
        let [pack, kind, detail, tracks] = fields.as_slice() else {
            return Err("invalid track baseline row".into());
        };
        for id in tracks.split(',') {
            baseline.insert(format!("{pack}\t{id}\t{kind}\t{detail}"));
        }
    }
    let mut report = String::from("# OpenKart 地图与赛道扫描\n\n");
    report.push_str("范围为桌面单人计时赛与无限氮气共用的正向赛道几何。道具箱与金币、NPC、剧情、驾照、组队及反向赛道属于其他规则或课程。\n\n");
    let mut inventory = BTreeMap::<String, BTreeSet<String>>::new();
    let mut types = BTreeMap::<String, BTreeSet<String>>::new();
    let mut issues = BTreeSet::new();
    let mut course_states = BTreeMap::<&str, usize>::new();
    for (pack, path) in packs {
        let mut client = Client::open(&path)?;
        client.omit_asset_suggestions();
        let laps = load_track_laps(&mut client);
        let speed = SpeedGrade::default_for_pack(client.modern_layout()?);
        let mut ids = client.available_ids(AssetKind::Track)?;
        let mut variants = BTreeSet::new();
        let mut reverse = BTreeSet::new();
        for directory in ["track_", "track"] {
            for path in client.entries_with_prefix(directory)? {
                let parts: Vec<_> = path.split('/').collect();
                if let [_, id, filename] = parts.as_slice() {
                    match filename.to_ascii_lowercase().as_str() {
                        "track_xmas.1s" => {
                            variants.insert(format!("{id}:track_xmas"));
                        }
                        "track_rvs.1s" | "track_xmas_rvs.1s" => {
                            reverse.insert(format!("{id}/{filename}"));
                        }
                        _ => {}
                    }
                }
            }
        }
        let defaults = ids.len();
        let seasonal = variants.len();
        ids.extend(variants);
        ids.sort_unstable();
        if ids.is_empty() {
            return Err(format!("{pack}: no tracks discovered"));
        }
        let preferred = match pack {
            "P3563" => "dragonSaberX",
            "P872" => "practiceR4",
            _ => "",
        };
        let kart_id = if preferred.is_empty() {
            let mut karts = client.available_ids(AssetKind::Kart)?;
            karts.sort_unstable();
            karts.into_iter().next().ok_or("no stock test kart")?
        } else {
            preferred.into()
        };
        let (kart_path, bytes) = client.read_kart(&kart_id)?;
        let kart = parse_model(&bytes, "model")?;
        let kart_root = kart_path.rsplit_once('/').ok_or("missing kart root")?.0;
        let mut audio_paths = client.entries_with_prefix("sound_/bgm")?;
        audio_paths.extend(client.entries_with_prefix("sound_/fx/road")?);
        writeln!(
            report,
            "## {pack}（{defaults} 个默认课程，{seasonal} 个季节型号）\n"
        )
        .unwrap();
        writeln!(
            report,
            "- 有意忽略 {} 个反向型号，使用独立反向课程规则。",
            reverse.len()
        )
        .unwrap();
        eprintln!("{pack}: {} tracks", ids.len());
        ids.retain(|id| {
            if let Some(reason) = ignored_course(pack, id) {
                writeln!(report, "- `{id}` · 有意忽略 · {reason}").unwrap();
                *course_states.entry("有意忽略").or_default() += 1;
                false
            } else {
                true
            }
        });
        if ids.is_empty() {
            return Err(format!("{pack}: no solo courses discovered"));
        }
        let scanned = std::thread::scope(|scope| {
            let jobs = ids
                .iter()
                .take(4)
                .enumerate()
                .map(|(index, _)| {
                    let (path, laps, kart, audio_paths) = (&path, &laps, &kart, &audio_paths);
                    let ids = ids.iter().skip(index).step_by(4);
                    scope.spawn(move || {
                        let mut client = Client::open(path)?;
                        client.omit_asset_suggestions();
                        let mut scanned = Vec::with_capacity(ids.len());
                        for id in ids {
                            let mut track = Track::default();
                            client.begin_equipment_reads();
                            let loaded =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    let base_id =
                                        id.split_once(':').map_or(id.as_str(), |(base, _)| base);
                                    scan(
                                        &mut client,
                                        id,
                                        laps.get(&base_id.to_ascii_lowercase())
                                            .copied()
                                            .unwrap_or(3),
                                        speed,
                                        kart,
                                        kart_root,
                                        audio_paths,
                                        &mut track,
                                    )
                                }));
                            let opened: BTreeSet<_> = client
                                .end_equipment_reads()
                                .iter()
                                .map(|path| canonical(path))
                                .collect();
                            match loaded {
                                Ok(Ok(())) => {}
                                Ok(Err(error)) => track.issue("load", error),
                                Err(_) => track.issue("panic", "headless assembly panicked"),
                            }
                            scanned.push((id, track, opened));
                        }
                        Ok::<_, String>(scanned)
                    })
                })
                .collect::<Vec<_>>();
            jobs.into_iter()
                .map(|job| {
                    job.join()
                        .map_err(|_| format!("{pack}: sweep worker panicked"))?
                })
                .collect::<Result<Vec<_>, String>>()
        })?;
        let mut scanned: Vec<_> = scanned.into_iter().flatten().collect();
        scanned.sort_unstable_by(|(left, _, _), (right, _, _)| left.cmp(right));
        for (id, track, opened) in scanned {
            let location = format!("{pack}/{id}");
            let mut course_issues = BTreeSet::new();
            for reference in &track.references {
                let normalized = canonical(reference);
                if !opened.iter().any(|path| {
                    path == &normalized
                        || (!normalized.contains('/') && path.ends_with(&format!("/{normalized}")))
                }) {
                    course_issues.insert(format!("{pack}\t{id}\tunopened\t{}", line(reference)));
                }
            }
            for (kind, detail) in &track.issues {
                course_issues.insert(format!("{pack}\t{id}\t{kind}\t{}", line(detail)));
            }
            let state = if course_issues
                .iter()
                .any(|row| !baseline.contains(row.as_str()))
            {
                "新增诊断"
            } else if course_issues.is_empty() {
                "无装配诊断"
            } else {
                "已知装配诊断"
            };
            *course_states.entry(state).or_default() += 1;
            let count = course_issues.len();
            issues.extend(course_issues);
            for key in track.keys {
                inventory
                    .entry(line(&key))
                    .or_default()
                    .insert(location.clone());
            }
            for kind in track.types {
                types
                    .entry(line(&kind))
                    .or_default()
                    .insert(location.clone());
            }
            writeln!(
                report,
                "- `{id}` · {state} · {} 引用 · {} 打开 · {count} 诊断",
                track.references.len(),
                opened.len(),
            )
            .unwrap();
        }
    }
    writeln!(report, "\n## 课程装配状态\n").unwrap();
    for (state, count) in course_states {
        writeln!(report, "- {state} · {count}").unwrap();
    }
    writeln!(report, "\n## 属性键（{}）\n", inventory.len()).unwrap();
    let mut key_states = BTreeMap::<&str, usize>::new();
    for (key, tracks) in &inventory {
        let (state, reason) = keys
            .get(key.as_str())
            .copied()
            .unwrap_or(("未分类", "需要确认运行时行为"));
        *key_states.entry(state).or_default() += 1;
        writeln!(
            report,
            "- `{key}` · {} 条 · {} · {state} · {reason}",
            tracks.len(),
            tracks.first().unwrap()
        )
        .unwrap();
    }
    for (state, count) in key_states {
        writeln!(report, "- {state} · {count} 键").unwrap();
    }
    writeln!(report, "\n## 机关类型与标志（{}）\n", types.len()).unwrap();
    for (kind, tracks) in &types {
        writeln!(
            report,
            "- `{kind}` · {} 条 · {}",
            tracks.len(),
            tracks.first().unwrap()
        )
        .unwrap();
    }
    let new: Vec<_> = issues
        .iter()
        .filter(|row| !baseline.contains(row.as_str()))
        .collect();
    let unknown: Vec<_> = inventory
        .keys()
        .filter(|key| !keys.contains_key(key.as_str()))
        .collect();
    writeln!(
        report,
        "\n## 诊断（已知 {}，新增 {}，未分类属性 {}）\n",
        issues.len() - new.len(),
        new.len(),
        unknown.len()
    )
    .unwrap();
    report.push_str("\n```tsv\n");
    for row in &issues {
        writeln!(report, "{row}").unwrap();
    }
    report.push_str("```\n");
    let path = std::env::var_os("OPENKART_TEST_TRACK_REPORT")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/tmp/openkart-track-sweep.md".into());
    std::fs::write(&path, report).map_err(|e| e.to_string())?;
    if !new.is_empty() || !unknown.is_empty() {
        return Err(format!(
            "{} new issues, {} unclassified keys; report: {}",
            new.len(),
            unknown.len(),
            path.display()
        ));
    }
    Ok(())
}
