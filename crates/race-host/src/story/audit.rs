//! Resolve each chapter/step/difficulty without launching a race or writing progress.
use super::*;
use crate::discovery::AssetKind;
use openkart_resources::equipment::EquipmentItem;
use std::collections::BTreeMap;

pub fn audit(data: &Path, region: Region) -> Result<Value, String> {
    let (mut pack, catalog) = RacePack::discover(data, region, &mut |_| {})?;
    let c = pack.prepared.as_mut().ok_or("missing pack")?;
    let base = root(c);
    let chapters = document(c, &format!("{base}/scenario.bml"))?;
    let mut all = Vec::new();
    let mut tracks = BTreeMap::new();
    let mut step_count = 0;
    for chapter in rows(&chapters, "Chapter") {
        let ch = token(required(chapter, "name")?)?;
        let steps = document(c, &format!("{base}/{ch}/scenarioSteps.bml"))?;
        for step in rows(&steps, "Step") {
            step_count += 1;
            let id = required(step, "id")?;
            let t = required(step, "type")?;
            let source = match t {
                "31" => "knockout",
                "32" => "checkPoint",
                "34" | "35" => "aiKart",
                _ => "drive",
            };
            let stage = token(required(step, "readyStage")?)?;
            let path = format!("{base}/{ch}/{stage}/{source}.bml");
            let mut summary =
                json!({"mission":format!("{ch}:{id}"),"type":t,"title":attr(step,"title")});
            if matches!(t, "1" | "3" | "15") {
                summary["status"] = "requires_multiplayer".into();
                all.push(summary);
                continue;
            }
            let doc = match document(c, &path) {
                Ok(d) => d,
                Err(e) => {
                    summary["status"] = "missing_definition".into();
                    summary["error"] = e.into();
                    all.push(summary);
                    continue;
                }
            };
            let before = all.len();
            for mode in doc["children"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r["name"] != "BaseParam")
            {
                for level in rows(mode, "LevelContent") {
                    let difficulty = required(level, "level")?;
                    let mut v = summary.clone();
                    v["mission"] = format!("{ch}:{id}:{difficulty}").into();
                    v["kind"] = mode["name"].clone();
                    let get = |k: &str| attr(level, k).or_else(|| attr(mode, k));
                    for k in [
                        "track",
                        "laps",
                        "item",
                        "timeLimit",
                        "distance",
                        "ksv",
                        "fixedKartId",
                        "fixedCharId",
                        "targetBlockName",
                        "timeValue",
                        "speedValue",
                        "RocketCount",
                    ] {
                        if let Some(s) = get(k) {
                            v[k] = s.into()
                        }
                    }
                    if let Some(track) = get("track") {
                        tracks.entry(track_asset(track)).or_insert_with(|| {
                            catalog
                                .resolve(AssetKind::Track, &track_asset(track))
                                .is_ok()
                        });
                    }
                    all.push(v)
                }
            }
            if all.len() == before {
                summary["status"] = "missing_level".into();
                all.push(summary);
            }
        }
    }
    let mut checks = BTreeMap::new();
    for (track, found) in &tracks {
        if !found {
            continue;
        }
        let result = (|| -> Result<Value, String> {
            let read = c.read_track(track)?;
            let root = read.path.rsplit_once('/').ok_or("missing track root")?.0;
            let g = openkart_resources::parse_track(&read.bytes)?;
            let f = openkart_resources::track_admission::runtime_features_for_track(
                &g,
                "time-attack",
                root,
            )?;
            let blocks = f["admissionLedger"]["records"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r["decision"] == "block" && !devil::handles(track, r))
                .map(|r| r["reason"].as_str().unwrap_or("blocked"))
                .collect::<std::collections::BTreeSet<_>>();
            let cubes = openkart_resources::track_admission::story_cubes(&g)?.len();
            let mut z = zone::Zone::default();
            Ok(
                json!({"targets":openkart_resources::track_admission::story_targets(&g)?.len(),"blocks":blocks,"cubes":cubes,"destination":z.bind(&g).is_ok()}),
            )
        })();
        checks.insert(track.clone(), result.unwrap_or_else(|e| json!({"error":e})));
    }
    let mut balloons = BTreeMap::new();
    let equipment = crate::host::cosmetics::equipment_catalog(c)?;
    for item in equipment.items(openkart_resources::equipment::catalog::EquipmentSlot::Balloon)? {
        let result = (|| -> Result<Value, String> {
            let name = item
                .internal
                .as_deref()
                .filter(|s| crate::host::cosmetics::decoration_name(s))
                .ok_or("invalid balloon name")?;
            let motion = crate::host::cosmetics::balloon_parameters(|k| item.row.attr(k))?;
            let mut count = 0;
            for root in ["stuff2_", "stuff"] {
                if let Some(f) = c.find_exact(&format!("{root}/balloon/{name}/balloon.1s"))? {
                    let g = openkart_resources::parse_track(&f.bytes)?;
                    openkart_resources::scene_settings(&g)?;
                    count += 1;
                }
            }
            if count != 1 {
                return Err(format!("{count} exact balloon models"));
            }
            Ok(
                json!({"motion":motion,"effect":item.row.attr("effect"),"prob":item.row.attr("prob")}),
            )
        })();
        balloons.insert(item.id,result.unwrap_or_else(|e|json!({"error":e,"motion":crate::host::cosmetics::balloon_parameters(|k|item.row.attr(k)).ok(),"effect":item.row.attr("effect"),"prob":item.row.attr("prob")})));
    }
    let mut models = BTreeMap::new();
    for row in &mut all {
        if !row["status"].is_null() {
            continue;
        }
        let result = (|| -> Result<(), String> {
            let mut m = pack.story_mission(row["mission"].as_str().unwrap())?;
            row["runtime_kind"] = m.report.kind.clone().into();
            row["opponents"] = m.report.opponents.into();
            m.resolve_track(&catalog)?;
            if let Some(id) = m.character {
                catalog.resolve_item(AssetKind::Character, &EquipmentItem::Id(id))?;
            }
            if let Some(id) = m.kart {
                let name = catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(id))?;
                pack.prepare_story_kart(&mut m, &name)?;
            }
            for ai in &m.actors {
                for (key, kind) in [
                    ("kart", AssetKind::Kart),
                    ("character", AssetKind::Character),
                ] {
                    if let Some(id) = ai["equipment"][key].as_u64().filter(|&n| n != 0) {
                        catalog.resolve_item(
                            kind,
                            &EquipmentItem::Id(id.try_into().map_err(|_| "invalid opponent id")?),
                        )?;
                    }
                }
            }
            if let Some(i) = &m.items {
                for path in i.bank.media.models.values() {
                    models.entry(path.clone()).or_insert_with(|| {
                        let check = (|| -> Result<(), String> {
                            let f = pack
                                .prepared
                                .as_mut()
                                .unwrap()
                                .find_exact(path)?
                                .ok_or("no model file")?;
                            openkart_resources::parse_track(&f.bytes)?;
                            Ok(())
                        })();
                        check.map_or_else(|e| json!({"error":e}), |_| json!("parsed"))
                    });
                }
                row["models"] = json!(i.bank.media.models.keys().collect::<Vec<_>>());
                row["sounds"] = json!(i.bank.media.sounds.keys().collect::<Vec<_>>());
                if !i.bank.media.models.contains_key("cube") {
                    return Err("missing cube model".into());
                }
            }

            let check = checks.get(&m.track).ok_or("missing track check")?;
            if let Some(e) = check["error"].as_str() {
                return Err(e.into());
            }
            if let Some(block) = check["blocks"][0].as_str() {
                return Err(block.into());
            }
            if m.zone.is_some() && check["destination"] != true {
                return Err("missing or invalid destination rings".into());
            }
            if m.items.is_some() {
                row["cubes"] = check["cubes"].clone();
                row["targets"] = check["targets"].clone();
                if m.items
                    .as_ref()
                    .is_some_and(|i| i.bank.media.models.contains_key("target"))
                    && row["targets"] == 0
                {
                    return Err("missing authored target markers".into());
                }
                if row["cubes"] == 0 && !m.items.as_ref().unwrap().attack {
                    return Err("no item cubes".into());
                }
            }
            Ok(())
        })();
        match result {
            Ok(()) => row["status"] = "resolved".into(),
            Err(e) => {
                row["status"] = "unresolved".into();
                row["error"] = e.into();
            }
        }
    }
    Ok(
        json!({"chapters":rows(&chapters,"Chapter").count(),"steps":step_count,"tracks":tracks,"track_checks":checks,"balloons":balloons,"item_models":models,"missions":all}),
    )
}
