//! Local scenario selection. Story records never enter the time-trial leaderboard.
use crate::{
    assets::{document, required, rows, table_attr as attr, token, Client},
    host::ghost::GhostPlayback,
    host::{bootstrap::vec3, ghost::GhostSampler, RaceEngine},
    NativeSession, RacePack, Region,
};
use openkart_race_hud::finish::FinishOutcome;
mod audit;
pub(crate) mod devil;
pub(crate) mod errata;
#[cfg(feature = "desktop")]
pub(crate) mod hud;
pub(crate) mod items;
pub(crate) mod pilot;
pub use audit::audit;
#[cfg(test)]
mod outcomes;
mod zone;
#[cfg(feature = "desktop")]
pub(crate) const CHECKPOINT_CUE: (u32, u32) = (u32::MAX, u32::MAX);

use openkart_rules::lifecycle_rules::{
    checkpoint::{Checkpoint, CheckpointConfig, CheckpointRequest, CheckpointSurface},
    knockout::{Knockout, KnockoutConfig, KnockoutRow, KnockoutUpdate},
};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::Path;

fn track_asset(track: &str) -> String {
    match track.strip_suffix("_rvs") {
        Some(base) => format!("{base}:track_rvs"),
        None => track.to_string(),
    }
}
fn ai_paths(c: &mut Client<'_>, track: &str) -> Result<Vec<Value>, String> {
    let bytes: Vec<_> = track.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let hash = match openkart_archive::checksum(&bytes, 0) {
        0 => 1,
        u32::MAX => 2,
        v => v,
    };
    let mut paths = Vec::new();
    for i in 1..=32 {
        let key = format!("track_/common/aiPath/{track}_{i}.kap");
        let Some(file) = c.find_exact(&key)? else {
            break;
        };
        let path =
            openkart_resources::ai::path(&file.bytes, hash).map_err(|e| format!("{key}: {e}"))?;
        if path["points"].as_array().is_none_or(|p| p.len() < 19) {
            return Err(format!("invalid AI path {key}"));
        }
        paths.push(path);
    }
    if paths.is_empty() || paths.len() == 32 {
        return Err(format!("missing or excessive AI paths for {track}"));
    }
    Ok(paths)
}

pub(crate) fn root(client: &Client<'_>) -> String {
    format!("zeta_/{}/scenario", client.region().to_ascii_lowercase())
}

pub fn list(dir: &Path, region: Region, chapter: Option<&str>) -> Result<Vec<Value>, String> {
    let mut c = Client::open_with_region(dir, region)?;
    let base = root(&c);
    let (path, kind, key) = match chapter {
        Some(s) => (
            format!("{base}/{}/scenarioSteps.bml", token(s)?),
            "Step",
            "id",
        ),
        None => (format!("{base}/scenario.bml"), "Chapter", "name"),
    };
    let doc = document(&mut c, &path)?;
    rows(&doc, kind)
        .map(|r| {
            Ok(json!({
                "id": required(r, key)?,
                "title": attr(r, "title"),
                "goal": attr(r, "howToClear"),
                "type": attr(r, "type"),
                "synopsis":attr(r,"synopsis"),
                "levels":rows(r,"Level").map(|l|json!({"level":attr(l,"difficult")})).collect::<Vec<_>>()
            }))
        })
        .collect()
}

#[derive(Default, Clone, Debug, Serialize)]
pub struct Report {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zone: Option<zone::Status>,
    pub mission: String,
    pub title: String,
    pub goal: String,
    pub kind: String,
    pub limit_ms: Option<u32>,
    pub collisions: u32,
    pub opponents: usize,
    pub ai_paths: usize,
    pub lead_m: Option<f64>,
    pub passed: Option<bool>,
    pub reason: Option<&'static str>,
    pub distance_m: Option<f64>,
    pub collision_limit: Option<u32>,
    pub checkpoint_speed: Option<[f64; 2]>,
    pub checkpoints: u32,
    pub retired: Vec<usize>,
    pub finish_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<items::Stats>,
}
pub struct Mission {
    pub test_drive: bool,
    pub test_idle: bool,
    pub(crate) pilot_cap: f64,
    #[cfg(feature = "desktop")]
    pub(crate) hide_minimap: bool,
    #[cfg(feature = "desktop")]
    pub(crate) screen_image: bool,
    check_wrong_way: bool,
    bound: bool,
    devil: Option<(u32, u32)>,
    was_behind: bool,
    zone: Option<zone::Zone>,
    pub(crate) checkpoint: Option<Checkpoint>,
    initial_limit: Option<u32>,
    knockout: Option<Knockout>,
    rivals: Vec<GhostSampler>,
    pub(crate) actors: Vec<Value>,
    pub(crate) distances: Vec<f64>,
    pub(crate) rider_results: Vec<(u32, FinishOutcome)>,
    pub speed: Option<crate::SpeedGrade>,
    last_tick: Option<(u32, u32)>,
    pub report: Report,
    pub track: String,
    pub laps: u32,
    pub kart: Option<u16>,
    pub character: Option<u16>,
    pub(crate) opponent: Option<GhostPlayback>,
    sampler: Option<GhostSampler>,
    opponent_delay_ms: u32,
    max_distance: Option<f64>,

    fleet: Option<Value>,
    pub(crate) items: Option<items::StoryItems>,
}
impl Mission {
    /// Set the StayZone target sequence before attaching the mission.
    /// Each restart draws the next target. Other missions ignore this seed.
    pub fn set_zone_seed(&mut self, seed: u64) {
        if let Some(zone) = &mut self.zone {
            zone.set_seed(seed);
        }
    }

    /// Resolve the authored track without accepting a different course when
    /// the pack only contains AI paths or minimap images for this mission.
    pub fn resolve_track(&self, catalog: &crate::Catalog) -> Result<String, String> {
        let (folder, stem) = self.track.split_once(':').unwrap_or((&self.track, "track"));
        if !catalog
            .entries(crate::AssetKind::Track)
            .iter()
            .any(|a| a.id.eq_ignore_ascii_case(folder))
        {
            return Err(format!(
                "story {} requires the missing track model {folder}/{stem}.1s",
                self.report.mission
            ));
        }
        catalog.resolve(crate::AssetKind::Track, &self.track)
    }
    pub(crate) fn prepare(&mut self, graph: &openkart_resources::AssetGraph) -> Result<(), String> {
        if let Some(zone) = &mut self.zone {
            zone.bind(graph)?;
        }
        if let Some(items) = &mut self.items {
            items.prepare(graph)?;
        }
        Ok(())
    }
    #[cfg(feature = "desktop")]
    pub(crate) fn restart(&mut self) -> Result<(), String> {
        self.last_tick = None;
        self.distances.fill(0.);
        self.rider_results.clear();
        self.bound = false;
        self.was_behind = false;
        if let Some(z) = &mut self.zone {
            z.reset();
            self.report.zone = None;
        }
        self.report.reset_progress(self.initial_limit);
        for r in &mut self.rivals {
            r.reset()?
        }
        if let Some(k) = &mut self.knockout {
            use openkart_rules::lifecycle_rules::knockout::KnockoutRequest;
            k.apply(KnockoutRequest::from_wire(&json!({"op":"reset"})))?;
        }
        if let Some(cp) = &mut self.checkpoint {
            cp.apply(CheckpointRequest::from_wire(&json!({"op":"reset"})))?;
        }
        self.report.collisions = 0;
        if let Some(items) = &mut self.items {
            items.reset();
            self.report.items = Some(Default::default());
        }
        self.report.lead_m = None;
        if let Some(s) = &mut self.sampler {
            s.reset()?
        }
        Ok(())
    }
    pub(crate) fn update<E: RaceEngine>(
        &mut self,
        session: &mut NativeSession<E>,
    ) -> Result<bool, String> {
        // The desktop prompt and the wrong-way sound share this observation.
        if !self.check_wrong_way {
            session.last.wrong_way_since = None;
        }
        let tick = (
            session.last.revision.generation,
            session.last.revision.simulation,
        );
        if self.last_tick.replace(tick) == Some(tick) {
            return Ok(false);
        }
        let obs = &session.last.clone();
        if let Some(items) = self.items.as_ref().filter(|i| i.attack) {
            if obs.elapsed_ms <= 0.
                || self.report.passed.is_some()
                || self.report.expired(obs.elapsed_ms)
            {
                items.publish_slot(session, self.report.items.as_mut().unwrap());
            }
            session.story_items_active = true;
        }
        let time = obs.results.map_or(obs.elapsed_ms, |r| r.finish_ms);
        if self.report.passed.is_some()
            || (time <= 0. && (self.fleet.is_none() || session.story_fleet.is_some()))
        {
            return Ok(false);
        }
        // Check the previous deadline before a gate can grant additional time.
        if self.report.expired(time) {
            if self.fleet.is_some() && !self.actors.is_empty() {
                self.rider_results.push((1, FinishOutcome::BeatTarget));
            }
            self.report.resolve(time, obs.finished, false, None);
            return Ok(!obs.finished);
        }
        if let Some((delay, duration)) = self.devil {
            let tag = session.scenario_config["sections"][obs.section as usize]
                .as_str()
                .unwrap_or("");
            session
                .story_steering
                .get_or_insert_with(Default::default)
                .observe(tag, time as u32, delay, duration);
        }
        let mut end = None;
        if let Some(config) = &self.fleet {
            let id = match session.story_fleet {
                Some(i) => i,
                None => {
                    let mut options = session.scenario_config.clone();
                    options["drivers"] = config["drivers"].clone();
                    let mut words = Vec::new();
                    let mut paths = Vec::new();
                    for path in config["paths"].as_array().ok_or("missing story paths")? {
                        let points = path["points"].as_array().ok_or("missing AI points")?;
                        for point in points {
                            for key in ["position", "direction"] {
                                for axis in ["x", "y", "z"] {
                                    words.push(
                                        point[key][axis].as_f64().ok_or("invalid AI coordinate")?,
                                    );
                                }
                            }
                        }
                        paths.push(
                            json!({"pointCount":points.len(),"lapMarkers":path["lapMarkers"]}),
                        );
                    }
                    options["paths"] = paths.into();
                    options["totalLaps"] = self.laps.into();
                    let i = session
                        .engine
                        .story_fleet_create(&options.to_string(), &words)
                        .map_err(|e| e.to_string())?;
                    session.story_fleet = Some(i);
                    session.story_items_active = self.items.is_some();
                    i
                }
            };
            {
                // Local reset protection does not suspend the other racers.
                let racing = obs.phase == 2 && !obs.finished && time > 0.;
                let (eligible, interaction) = if obs.finished || obs.reset_kart_action {
                    (false, false)
                } else {
                    session
                        .engine
                        .story_interaction(session.session, session.race)
                        .map_err(|e| e.to_string())?
                };
                let cmd = json!({
                    "op":"story-tick", "time":time as u32,
                    "racing":racing, "interaction":interaction
                });
                let reply = session
                    .engine
                    .story_fleet_command(id, &cmd.to_string())
                    .map_err(|e| e.to_string())?;

                let response: Value = serde_json::from_str(&reply).map_err(|e| e.to_string())?;
                let opponents = response["result"].as_array().ok_or("invalid fleet reply")?;
                for (distance, o) in self.distances.iter_mut().zip(opponents) {
                    if let Some(d) = o["route"]["distance"].as_f64() {
                        *distance = d;
                    }
                }
                // The stage checks the local crossing after the entire fleet.
                // A simultaneous finish supersedes the provisional NPC win,
                // never an earlier verdict or an expired mission deadline.
                if !obs.finished {
                    for (i, o) in opponents.iter().enumerate() {
                        if o["route"]["lap"]
                            .as_f64()
                            .is_some_and(|lap| lap > self.laps as f64)
                        {
                            self.rider_results
                                .push((i as u32 + 1, FinishOutcome::BeatTarget));
                            end = Some((false, "opponentFinished"));
                        }
                    }
                }
                if let Some(items) = &mut self.items {
                    items.step(
                        session,
                        id,
                        opponents,
                        eligible,
                        self.report.items.as_mut().unwrap(),
                    )?;
                }
                self.report.lead_m = opponents
                    .iter()
                    .filter_map(|o| o["route"]["distance"].as_f64())
                    .map(|d| (obs.continuous_distance - d) / 8.)
                    .reduce(f64::min);
            }
        }
        if time <= 0. {
            return Ok(false);
        }
        if let Some(items) = self.items.as_mut().filter(|i| i.attack) {
            items.attack_step(session, self.report.items.as_mut().unwrap())?;
        }
        if let Some(zone) = &mut self.zone {
            self.report.zone = Some(zone.update(obs.position, time));
        }
        if let Some(cp) = &mut self.checkpoint {
            let sections = &session.scenario_config["sections"];
            if !self.bound {
                cp.apply(CheckpointRequest::from_wire(
                    &json!({"op":"bind","surfaces":sections}),
                ))?;
                self.bound = true;
            }
            let tag = sections[obs.section as usize].as_str().unwrap_or("");
            if tag.starts_with("checkPoint") {
                let target = cp.next_speed();
                cp.surface(CheckpointSurface {
                    tag,
                    lap: obs.lap.into(),
                    speed: Some(obs.speed_kmh),
                    elapsed: Some(time.trunc()),
                })?;
                let state = cp.diagnostics();
                if state.passed as u32 > self.report.checkpoints {
                    // The success sound belongs to the gate crossing, never the timer.
                    #[cfg(feature = "desktop")]
                    if !state.failed {
                        session.last.map_audio_cues.push(CHECKPOINT_CUE);
                    }
                    self.report.checkpoint_speed = target.map(|t| [obs.speed_kmh.trunc(), t]);
                }
                self.report.checkpoints = state.passed as u32;
                self.report.limit_ms = self
                    .initial_limit
                    .map(|n| n.saturating_add(state.bonus as u32));
                if state.failed {
                    end = Some((false, "speedBelowTarget"))
                } else if state.complete {
                    end = Some((true, "allSpeedGates"))
                }
            }
        }
        if let Some(ko) = &mut self.knockout {
            let mut cars = vec![(0usize, obs.lap as f64, obs.continuous_distance)];
            for (i, r) in self.rivals.iter_mut().enumerate() {
                let route = route_progress(session, i, r, time)?;
                cars.push((i + 1, route[1], route[4]));
            }
            cars.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| b.0.cmp(&a.0)));
            let mut rank = 0;
            let rows = cars
                .iter()
                .map(|&(id, lap, _)| {
                    let place = rank;
                    if !self.report.retired.contains(&id) {
                        rank += 1;
                    }
                    KnockoutRow {
                        id: Some(id as f64),
                        lap: Some(lap),
                        rank: Some(place as f64),
                    }
                })
                .collect();
            ko.apply_update(
                KnockoutUpdate {
                    lap: obs.lap as f64,
                    rows: Some(rows),
                },
                false,
            )?;
            let state = ko.diagnostics();
            self.report.retired = state.retired;
            if state.failed {
                end = Some((false, "eliminated"))
            } else if state.complete {
                end = Some((true, "survived"))
            }
        }
        if self.report.collision_limit.is_some() {
            self.report.collisions = session
                .engine
                .driving_events(session.session)
                .map_err(|e| e.to_string())?
                .1;
        }
        if let (Some(max), Some(sampler)) = (self.max_distance, &mut self.sampler) {
            let progress = route_progress(session, 0, sampler, time)?;
            let sample = sampler.sample(time)?;
            let [x, y, z] = sample.position;
            let delta = [
                obs.position[0] - x,
                obs.position[1] - z,
                obs.position[2] + y,
            ];
            // Same scale as lifecycle_rules::challenger::distance.
            let dist = delta.iter().map(|v| v * v).sum::<f64>().sqrt() / 8.;
            // The grid separation is visible even during the head start.
            self.report.distance_m = Some(dist);
            // A delayed KSV sits on its start grid until the opponent launches.
            // Comparing ranks before launch can turn a spawn offset into an instant loss.
            if sample.visible && time >= f64::from(self.opponent_delay_ms) {
                let lead = obs.continuous_distance - progress[4];
                self.report.lead_m = Some(lead / 8.);
                let escape = self.report.kind == "Escape";
                if let Some(verdict) = pursuit(&mut self.was_behind, escape, lead, dist, max) {
                    end = Some(verdict);
                }
            }
        }
        let missing_gate = self.checkpoint.as_ref().is_some_and(|cp| !cp.all_passed());
        self.report.resolve(time, obs.finished, missing_gate, end);
        if self.fleet.is_some() && self.report.passed == Some(true) {
            self.rider_results.extend(
                (1..=self.actors.len() as u32).map(|slot| (slot, FinishOutcome::MissedTarget)),
            );
        }
        Ok(self.report.passed.is_some() && !obs.finished)
    }
}
fn mission_limit(raw: Option<&str>) -> Result<Option<u32>, String> {
    Ok(raw
        .map(str::parse::<u32>)
        .transpose()
        .map_err(|_| "invalid story timeLimit")?
        .filter(|&ms| ms != 0))
}
impl Report {
    #[cfg(feature = "desktop")]
    fn reset_progress(&mut self, initial_limit: Option<u32>) {
        self.passed = None;
        self.reason = None;
        self.distance_m = None;
        self.checkpoint_speed = None;
        self.finish_ms = None;
        self.retired.clear();
        self.checkpoints = 0;
        self.limit_ms = initial_limit;
    }

    fn expired(&self, time: f64) -> bool {
        self.limit_ms.is_some_and(|limit| time > f64::from(limit))
    }

    // The same crossing can end a lap and violate an objective. Evaluate the
    // objective before accepting an ordinary finish, then latch the verdict.
    fn resolve(
        &mut self,
        time: f64,
        finished: bool,
        missing_gate: bool,
        event: Option<(bool, &'static str)>,
    ) {
        if self.passed.is_some() {
            return;
        }
        let result = if self.expired(time) {
            (false, "timeout")
        } else if self
            .collision_limit
            .is_some_and(|limit| limit > 0 && self.collisions >= limit)
        {
            (false, "collisionLimit")
        } else if let Some(result) = event {
            result
        } else if let Some(z) = &self.zone {
            if z.cleared {
                (true, "heldZone")
            } else if finished {
                (false, "zoneNotHeld")
            } else {
                return;
            }
        } else if !finished {
            return;
        } else if missing_gate {
            (false, "missedGate")
        } else if self.items.as_ref().is_some_and(|i| i.destroyed < i.targets) {
            (false, "remainingTargets")
        } else {
            (true, "finishLine")
        };
        self.passed = Some(result.0);
        self.reason = Some(result.1);
        self.finish_ms = Some(time.round() as u32);
    }
}

impl RacePack {
    pub fn prepare_story_kart(&mut self, m: &mut Mission, kart: &str) -> Result<(), String> {
        if let Some(items) = &mut m.items {
            let model = crate::assets::kart_model_id(kart);
            let registered = self.registered_kart(model)?;
            let client = self.prepared.as_mut().ok_or("race pack already consumed")?;
            // As in equipment resolution, prefer the graded registration.
            // Several ungraded items can share one model. A fixed story row
            // must survive that aliasing and still prove ownership.
            let id = match (registered, m.kart) {
                (Some((id, _)), _) => id,
                (None, Some(fixed)) => {
                    crate::host::race_equipment::validate_kart_id(client, model, fixed)?;
                    fixed
                }
                (None, None) => {
                    crate::host::bootstrap::kart_item_identity(client, model)?
                        .ok_or_else(|| format!("unknown story kart {kart}"))?
                        .0
                }
            };
            items.bank.select_kart(client, id)?;
        }
        Ok(())
    }
    pub fn story_mission(&mut self, id: &str) -> Result<Mission, String> {
        let mut parts = id.split(':');
        let chapter = token(parts.next().unwrap_or_default())?;
        let step = token(parts.next().ok_or("use --story CHAPTER:STEP[:LEVEL]")?)?;
        let level = token(parts.next().unwrap_or("0"))?;
        if parts.next().is_some() {
            return Err("unexpected story arguments".into());
        }
        let c = self.prepared.as_mut().ok_or("race pack already consumed")?;
        let base = format!("{}/{chapter}", root(c));
        let steps = document(c, &format!("{base}/scenarioSteps.bml"))?;
        let node = rows(&steps, "Step")
            .find(|r| attr(r, "id") == Some(step))
            .ok_or("story step missing")?;
        if matches!(attr(node, "type"), Some("1" | "3" | "15")) {
            return Err(format!(
                "{chapter}:{step} requires multiplayer history and has no standalone race"
            ));
        }
        let stage = token(required(node, "readyStage")?)?;
        let folder = format!("{base}/{stage}");
        let path = if attr(node, "type") == Some("31") {
            "knockout"
        } else if attr(node, "type") == Some("32") {
            "checkPoint"
        } else if matches!(attr(node, "type"), Some("34" | "35")) {
            "aiKart"
        } else {
            "drive"
        };
        let drive = document(c, &format!("{folder}/{path}.bml"))?;
        let mode = drive["children"]
            .as_array()
            .and_then(|a| a.iter().find(|x| x["name"] != "BaseParam"))
            .ok_or("missing story mode")?;
        let kind = mode["name"].as_str().ok_or("invalid mission type")?;
        let row = rows(mode, "LevelContent")
            .find(|r| attr(r, "level") == Some(level))
            .ok_or("story level missing")?;
        let get = |name: &str| attr(row, name).or_else(|| attr(mode, name));
        let num = |name: &str| {
            get(name)
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|v| *v > 0)
                .ok_or_else(|| format!("invalid story {name}"))
        };
        let fixed = |flag, key| -> Result<Option<u16>, String> {
            if get(flag) == Some("true") && get(key) != Some("0") {
                Ok(Some(
                    num(key)?.try_into().map_err(|_| "invalid story actor")?,
                ))
            } else {
                Ok(None)
            }
        };
        let track = token(get("track").ok_or("missing story track")?)?.to_owned();
        let mut opponent = None;
        let mut opponent_delay_ms = 0;
        let limit_ms = match kind {
            "TimeAttack"
            | "MaxSpeed"
            | "Delivery"
            | "ItemAttack"
            | "ItemAttackCheckPoint"
            | "AiKart" => mission_limit(get("timeLimit"))?,
            "Shadow" | "Tracing" | "Escape" | "KnockOut" => {
                let name = required(row, "ksv")?;
                if name.is_empty()
                    || !name
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
                {
                    return Err("invalid recording filename".into());
                }
                let file = c
                    .find_exact(&format!("{folder}/{name}.ksv"))?
                    .ok_or("missing story KSV")?;
                let mut ghost = GhostPlayback::from_ksv_bytes(&file.bytes)?;
                let legacy_village =
                    errata::legacy_village(chapter, step, name, &track, ghost.track());
                if (!legacy_village && ghost.track() != track)
                    || (kind != "KnockOut" && ghost.best_time_ms() <= 0)
                {
                    return Err(format!(
                        "story recording mismatch: expected {track}, got {} ({} ms)",
                        ghost.track(),
                        ghost.best_time_ms()
                    ));
                }
                let time = ghost.best_time_ms().max(0) as u32;
                let offset = get("startOffset")
                    .unwrap_or("0")
                    .parse::<i32>()
                    .map_err(|_| "invalid opponent offset")?;

                opponent_delay_ms = offset.saturating_neg().max(0) as u32;
                ghost.story_offset(offset);
                opponent = Some(ghost);
                (kind != "KnockOut")
                    .then(|| opponent_deadline(time, offset))
                    .transpose()?
            }
            _ => return Err(format!("{kind} requires a separate story objective")),
        };
        let fleet = if kind == "AiKart" {
            let ex = attr(node, "type") == Some("35");
            let drivers = rows(row, "AiKart")
                .enumerate()
                .map(|(i, r)| {
                    let n = |key: &str| {
                        required(r, key)?
                            .parse::<f64>()
                            .map_err(|_| format!("invalid opponent {key}"))
                    };
                    Ok(json!({
                        "ex":ex, "speed": n("speed")?,
                        "accel": n("accel")?,
                        "startTick": if attr(r,"startTick").unwrap_or("").is_empty(){0}else{n("startTick")? as i32},
                        "startSlot": i+1,
                        "mass": 100.,
                        "halfWidth": 0.8,
                        "halfLength": 1.
                    }))
                })
                .collect::<Result<Vec<_>, String>>()?;
            if drivers.is_empty() || drivers.len() > 7 {
                return Err("invalid story fleet size".into());
            }
            let paths = if ex { ai_paths(c, &track)? } else { vec![] };
            Some(json!({"drivers":drivers,"totalLaps":num("laps")?,"paths":paths}))
        } else {
            None
        };
        let mut rivals = Vec::new();
        let knockout = if kind == "KnockOut" {
            let g = opponent.as_ref().ok_or("missing knockout recording")?;
            for (words, _) in g.drivers() {
                rivals.push(GhostSampler::new(words, g.time_offset_ms())?)
            }
            Some(Knockout::new(KnockoutConfig::from_wire(
                &json!({"kind":get("type").unwrap_or("lap"),"count":rivals.len()+1,"laps":num("laps")?}),
            )?))
        } else {
            None
        };
        let mut pilot_cap: f64 = 150.;
        let checkpoint = if path == "checkPoint"
            || kind == "ItemAttackCheckPoint" && get("timeValue").is_some()
        {
            let values = get(if kind == "MaxSpeed" {
                "speedValue"
            } else {
                "timeValue"
            })
            .ok_or("checkpoint values missing")?
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.parse::<u32>().map_err(|_| "invalid checkpoint target"))
            .collect::<Result<Vec<_>, _>>()?;
            if kind == "MaxSpeed" {
                pilot_cap =
                    pilot_cap.max(f64::from(*values.iter().max().ok_or("no speed targets")?) + 5.);
            }
            Some(Checkpoint::new(CheckpointConfig::from_story(
                &json!({"kind":if kind=="ItemAttackCheckPoint"{"TimeAttack"}else{kind},"laps":num("laps")?,"values":values}),
            )?))
        } else {
            None
        };
        let sampler = opponent
            .as_ref()
            .filter(|_| matches!(kind, "Tracing" | "Escape"))
            .map(|g| g.sampler())
            .transpose()?;
        let items = if kind == "AiKart" && get("gameType") == Some("item")
            || kind.starts_with("ItemAttack")
        {
            Some(items::StoryItems::load(
                c,
                row,
                &track,
                kind.starts_with("ItemAttack"),
            )?)
        } else {
            None
        };
        let report = Report {
            zone: None,
            items: items.as_ref().map(|_| items::Stats::default()),
            ai_paths: fleet
                .as_ref()
                .and_then(|f| f["paths"].as_array())
                .map_or(0, Vec::len),
            opponents: fleet
                .as_ref()
                .map_or(opponent.as_ref().map_or(0, |g| g.drivers().len()), |c| {
                    c["drivers"].as_array().unwrap().len()
                }),
            lead_m: None,
            collisions: 0,
            mission: id.into(),
            title: required(node, "title")?.into(),
            goal: attr(node, "howToClear")
                .unwrap_or_default()
                .replace('|', " "),
            kind: if attr(node, "type") == Some("37") {
                "StayZone".into()
            } else if path == "checkPoint" {
                format!("Checkpoint{kind}")
            } else {
                kind.into()
            },
            checkpoints: 0,
            retired: vec![],
            finish_ms: None,
            limit_ms,
            passed: None,
            reason: None,
            distance_m: None,
            checkpoint_speed: None,
            collision_limit: if kind == "Delivery" {
                get("collision")
                    .map(|s| s.parse().map_err(|_| "invalid collision limit"))
                    .transpose()?
            } else {
                None
            },
        };
        let speed = rows(&drive, "BaseParam")
            .next()
            .and_then(|v| attr(v, "gameSpeed"))
            .and_then(|n| n.parse::<u8>().ok())
            .and_then(|id| {
                crate::SpeedGrade::available_for_pack(true)
                    .into_iter()
                    .find(|g| g.speed_type() == id)
            });
        let actors: Vec<_> = rows(row, "AiKart")
            .map(|r| {
                let field = |key: &str| attr(r, key).and_then(|s| s.parse::<u32>().ok());
                json!({"name":attr(r,"characterName"),"equipment":{
                    "kart":field("kartId"),
                    "character":field("characterId"),
                    "kartPaint":field("colorId"),
                    "characterColor":field("dyeId")
                }})
            })
            .collect();
        let devil = if track == errata::DEVIL_TRACK {
            let def = document(c, "item/devil/item.bml")?;
            let life = |key: &str| {
                rows(&def, "state")
                    .find(|r| attr(r, "name") == Some(key))
                    .and_then(|r| attr(r, "life"))
                    .and_then(|s| s.parse::<u32>().ok())
                    .ok_or("missing steering effect lifetime")
            };
            Some((life("Preaffect")?, life("Affect")?))
        } else {
            None
        };
        let check_wrong_way = rows(&drive, "BaseParam")
            .next()
            .and_then(|n| attr(n, "checkWrongway"))
            != Some("false");
        Ok(Mission {
            #[cfg(feature = "desktop")]
            hide_minimap: get("isMinimapHide") == Some("true"),
            #[cfg(feature = "desktop")]
            screen_image: get("isShowScreenImg") == Some("true"),
            check_wrong_way,
            devil,
            was_behind: false,
            test_drive: false,
            test_idle: false,
            pilot_cap,
            opponent_delay_ms,
            bound: false,
            zone: (attr(node, "type") == Some("37")).then(zone::Zone::default),
            checkpoint,
            initial_limit: limit_ms,
            knockout,
            rivals,
            distances: vec![0.; actors.len()],
            rider_results: Vec::new(),
            actors,
            last_tick: None,
            speed,
            report,
            items,
            sampler,
            fleet,
            max_distance: if matches!(kind, "Tracing" | "Escape") {
                Some(num("distance")? as f64)
            } else {
                None
            },
            track: track_asset(&track),
            laps: num("laps")?,
            kart: fixed("isFixedKart", "fixedKartId")?,
            character: fixed("isFixedChar", "fixedCharId")?,
            opponent,
        })
    }
}

// A recording advanced by two seconds reaches its finish two seconds earlier.
fn opponent_deadline(duration: u32, offset: i32) -> Result<u32, String> {
    u32::try_from(i64::from(duration) - i64::from(offset))
        .ok()
        .filter(|t| *t > 0)
        .ok_or_else(|| "invalid opponent deadline".into())
}

fn pursuit(
    was_behind: &mut bool,
    escape: bool,
    lead: f64,
    distance: f64,
    max: f64,
) -> Option<(bool, &'static str)> {
    *was_behind |= lead < 0.;
    if escape && lead < 0. {
        Some((false, "caught"))
    } else if distance > max {
        Some((escape, if escape { "escaped" } else { "lostContact" }))
    } else if !escape && *was_behind && lead > 0. {
        Some((true, "overtook"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn head_start_moves_the_opponent_finish_clock() {
        assert_eq!(opponent_deadline(90000, 2000).unwrap(), 88000);
        assert_eq!(opponent_deadline(90000, -1500).unwrap(), 91500);
        assert!(opponent_deadline(1000, 1000).is_err());
    }

    #[test]
    fn tracing_requires_a_pass_and_contact() {
        let mut behind = false;
        assert_eq!(super::pursuit(&mut behind, false, 0.002, 0.1, 10.), None);
        assert_eq!(super::pursuit(&mut behind, false, -1., 10., 10.), None);
        assert_eq!(
            super::pursuit(&mut behind, false, 1., 1., 10.),
            Some((true, "overtook"))
        );
        assert_eq!(
            super::pursuit(&mut behind, false, 1., 11., 10.),
            Some((false, "lostContact"))
        );
    }
    #[test]
    fn escape_requires_lead_and_distance() {
        let mut behind = false;
        assert_eq!(
            super::pursuit(&mut behind, true, -1., 11., 10.),
            Some((false, "caught"))
        );
        assert_eq!(super::pursuit(&mut behind, true, 1., 10., 10.), None);
        assert_eq!(
            super::pursuit(&mut behind, true, 1., 11., 10.),
            Some((true, "escaped"))
        );
    }
    use super::*;
    #[test]
    fn scenario_paths_reject_traversal() {
        for s in ["", "..", "../item", "a:b", "a/b", r"a\b"] {
            assert!(token(s).is_err())
        }
        assert!(token("Castle_Episode1").is_ok());
    }
    #[test]
    fn story_clock_ignores_post_finish_frames() {
        let mut p = crate::host::ghost::synthetic_ksv(
            "village_R05",
            10000,
            &[(0, 0, 0, 0), (70, 0, 0, 0), (200, 100, 0, 0)],
        )
        .unwrap();
        p.story_offset(2000);
        assert_eq!(p.time_offset_ms(), 9000.);
        let mut sampler = p.sampler().unwrap();
        let position = sampler.sample(0.).unwrap().position;
        sampler.sample(1000.).unwrap();
        sampler.reset().unwrap();
        assert_eq!(position, sampler.sample(0.).unwrap().position);
    }
}

fn route_progress<E: RaceEngine>(
    session: &mut NativeSession<E>,
    index: usize,
    sampler: &mut GhostSampler,
    time: f64,
) -> Result<[f64; 9], String> {
    let (pose, route) = match session.story_routes.get(index).copied() {
        Some(pair) => pair,
        None => {
            let pose = session
                .engine
                .ghost_owner_create(&sampler.words)
                .map_err(|e| e.to_string())?;
            let sections =
                serde_json::from_value::<Vec<String>>(session.scenario_config["sections"].clone())
                    .map_err(|e| e.to_string())?;
            let route = session
                .engine
                .ghost_route_owner_create(session.session, &sections)
                .map_err(|e| e.to_string())?;
            session.story_routes.push((pose, route));
            let [x, y, z] = sampler.sample(0.)?.position;
            session
                .engine
                .ghost_owner_sample(pose, sampler.effective_time_ms(0.))
                .map_err(|e| e.to_string())?;
            session
                .engine
                .ghost_route_owner_seed(route, [x, z, -y], pose)
                .map_err(|e| e.to_string())?;
            (pose, route)
        }
    };
    let clock = sampler.effective_time_ms(time);
    session
        .engine
        .ghost_owner_sample(pose, clock)
        .map_err(|e| e.to_string())?;
    let progress = session
        .engine
        .ghost_route_owner_sample(route, clock)
        .map_err(|e| e.to_string())?;
    Ok(progress)
}
