//! Pack-backed integration checks. Button retries drive physics directly.
//! The other outcome probes script input observations.
//! The session, level data, opponents, item updates and verdict are production code.
use super::*;
use crate::{
    AssetKind, Catalog, EquipmentItem, HeadlessSession, Race, RaceEquipmentSelection, RaceOptions,
    Records, TICK_MS,
};
use std::collections::BTreeMap;

const CASES: &[(&str, &str, &str)] = &[
    ("chapter1:1:0", "TimeAttack", "finishLine"),
    ("chapter1:3:0", "Shadow", "finishLine"),
    ("chapter_olympos:9:0", "Shadow", "finishLine"),
    ("chapter1:7:0", "Delivery", "finishLine"),
    ("chapter1:8:0", "Tracing", "overtook"),
    ("chapter1:11:0", "KnockOut", "survived"),
    ("chapter1:12:0", "CheckpointTimeAttack", "finishLine"),
    ("chapter2:2:0", "CheckpointMaxSpeed", "allSpeedGates"),
    ("chapter2:3:0", "AiKart", "finishLine"),
    ("chapter4:6:0", "Escape", "escaped"),
    ("chapter_NewChina2:8:0", "AiKart", "finishLine"),
    ("chapter_black1:20:0", "ItemAttack", "finishLine"),
    ("chapter_black3:6:0", "StayZone", "heldZone"),
    ("chapter_fengshen:3:0", "ItemAttackCheckPoint", "finishLine"),
    ("extra1:11:0", "CheckpointTimeAttack", "finishLine"),
    (
        "chapter_fengshen2:6:0",
        "CheckpointTimeAttack",
        "finishLine",
    ),
    (
        "chapter_fengshen:9:0",
        "CheckpointMaxSpeed",
        "allSpeedGates",
    ),
    ("chapter_maple:8:0", "StayZone", "heldZone"),
    // Remaining historical losses, deduplicated against the representatives.
    ("Castle_Episode2:3:0", "CheckpointTimeAttack", "finishLine"),
    ("Castle_Episode3:6:0", "CheckpointMaxSpeed", "allSpeedGates"),
    ("chapter_1920y:1:0", "TimeAttack", "finishLine"),
    ("chapter_black2:9:0", "ItemAttack", "finishLine"),
    ("chapter_tomb:15:0", "ItemAttackCheckPoint", "finishLine"),
    ("Castle_Episode1:1:0", "Tracing", "overtook"),
    ("chapter_black2:1:0", "Shadow", "finishLine"),
    ("chapter_fengshen2:1:0", "Tracing", "overtook"),
    ("chapter_northeu:1:0", "Escape", "escaped"),
    ("chapter_world2:1:0", "Tracing", "overtook"),
    ("mecha_3:1:0", "Escape", "escaped"),
    ("Castle_Episode3:4:0", "Escape", "escaped"),
    ("Castle_Episode4:2:0", "TimeAttack", "finishLine"),
    ("chapter_beach:22:0", "Shadow", "finishLine"),
    ("chapter_black2:8:0", "TimeAttack", "finishLine"),
    ("chapter_sword:10:0", "Shadow", "finishLine"),
    ("chapter_themePark:4:0", "TimeAttack", "finishLine"),
    ("chapter_wkc:3:0", "Shadow", "finishLine"),
    ("mecha_1:5:0", "TimeAttack", "finishLine"),
    ("mecha_2:1:0", "TimeAttack", "finishLine"),
    ("mecha_3:6:0", "TimeAttack", "finishLine"),
    ("chapter_black2:17:0", "CheckpointMaxSpeed", "allSpeedGates"),
    ("chapter_flowerBazzi:1:0", "TimeAttack", "finishLine"),
    ("chapter_nemoBlock:5:0", "TimeAttack", "finishLine"),
    ("chapter_tomb:6:0", "Delivery", "finishLine"),
];

fn load(
    mut pack: RacePack,
    catalog: &Catalog,
    id: &str,
    fixture_for: Option<&str>,
) -> Result<Race, String> {
    let mut m = pack.story_mission(id)?;
    if let Some(missing) = fixture_for {
        assert_eq!(m.track, missing);
        // Test-only stand-in for geometry. Keep the original mission data,
        // opponent recording, vehicles and rules. Never count as a real start.
        if catalog.resolve(AssetKind::Track, missing).is_err() {
            m.track = "village_R01".into();
        }
    }
    assert_eq!(m.resolve_track(catalog)?, m.track);
    let mut equipment = RaceEquipmentSelection {
        kart_item_id: m.kart,
        character_id: m.character.map(EquipmentItem::Id),
        ..Default::default()
    };
    let kart = match m.kart {
        Some(k) => catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(k))?,
        None => catalog.resolve(AssetKind::Kart, "cotton_9th")?,
    };
    let actor = match &equipment.character_id {
        Some(c) => catalog.resolve_item(AssetKind::Character, c)?,
        None => catalog.resolve(AssetKind::Character, "dao")?,
    };
    pack.prepare_story_loadout(&mut m, &kart, &mut equipment)?;
    let options = RaceOptions {
        speed: catalog.resolve_speed(m.speed.map(|g| g.as_str()))?,
        ..RaceOptions::new(m.laps)
    };
    let mut race = Race::load_from_pack(
        pack.for_story_sweep().with_records(Records::Disabled),
        &m.track,
        &kart,
        &actor,
        options,
        Some(equipment),
        None,
        &mut |_| {},
    )?;
    race.attach_story(m)?;
    Ok(race)
}

#[test]
#[ignore = "requires the P2626 CN client pack"]
fn story_p2626_fixed_stock_starts_without_admitting_garage_builds() -> Result<(), String> {
    let root = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let id = "chapter_sword:1:0";
    let mut mission = pack.story_mission(id)?;
    let fixed = mission.kart.unwrap();
    let model = catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(fixed))?;
    let mut modified = RaceEquipmentSelection {
        kart_item_id: Some(fixed),
        pet_id: Some(EquipmentItem::Id(1)),
        ..Default::default()
    };
    pack.prepare_story_loadout(&mut mission, &model, &mut modified)?;
    assert_eq!(modified.kart_item_id, Some(fixed));
    assert!(modified.uses_explicit_build());
    let mut race = load(pack, &catalog, id, None)?;
    let mut session = race.start_headless(race.start_slot())?;
    session.advance(0., &[])?;
    session.try_end()
}

fn frame(m: &mut Mission, s: &mut HeadlessSession, delta: u32) -> Result<(), String> {
    if m.report.passed.is_some() {
        return Err(format!("premature verdict {:?}", m.report.reason));
    }
    s.last.revision.simulation += 1;
    s.last.elapsed_ms += f64::from(delta);
    s.last.time_ms += f64::from(delta);
    m.update(s)?;
    Ok(())
}

fn attack(m: &mut Mission, s: &mut HeadlessSession) -> Result<(), String> {
    let targets = m.items.as_ref().unwrap().bank.media.targets.len();
    if targets == 0 {
        s.last.position = m.items.as_ref().unwrap().bank.media.cubes[0].pos;
        frame(m, s, 16)?;
        s.story_use = true;
        frame(m, s, 16)?;
        assert_eq!(m.report.items.as_ref().unwrap().used, 1);
        return Ok(());
    }
    for i in 0..targets {
        if m.report.items.as_ref().unwrap().ammo == 0 {
            let item = m.items.as_ref().unwrap();
            s.last.position = item.bank.media.cubes.get(i).ok_or("missing ammo cube")?.pos;
            frame(m, s, 16)?;
        }
        let [x, y, z] = m.items.as_ref().unwrap().bank.media.positions[i + 1];
        s.last.position = [x, y, z - 10.];
        s.last.forward = [0., 0., 1.];
        let ammo = m.report.items.as_ref().unwrap().ammo;
        s.story_use = true;
        s.story_held = 1;
        frame(m, s, 16)?;
        let items = m.items.as_ref().unwrap();
        assert_eq!(items.bank.media.view.aim(0), Some(Some(i + 1)));
        assert_eq!(m.report.items.as_ref().unwrap().ammo, ammo);
        s.story_held = 0;
        frame(m, s, 16)?;
        assert_eq!(m.items.as_ref().unwrap().bank.media.view.aim(0), None);
        let hit = m
            .items
            .as_ref()
            .unwrap()
            .game
            .casts
            .iter()
            .find(|c| c.target == i + 1 && !c.hit)
            .ok_or("no projectile")?
            .impact;
        frame(m, s, hit.saturating_sub(s.last.elapsed_ms as u32).max(1))?;
        assert_eq!(m.report.items.as_ref().unwrap().destroyed, i + 1);
    }
    Ok(())
}

fn gates(m: &mut Mission, s: &mut HeadlessSession) -> Result<(), String> {
    let sections = &s.story_track.as_ref().unwrap().sections;
    let mut gates = BTreeMap::new();
    for (index, tag) in sections.iter().enumerate() {
        if let Some(n) = tag
            .strip_prefix("checkPoint")
            .and_then(|v| v.parse::<u32>().ok())
        {
            gates.entry(n).or_insert(index as u32);
        }
    }
    let mut count = 0;
    'laps: for lap in 1..=m.laps {
        for &index in gates.values() {
            // Authored speed objectives can end before all physical laps.
            if m.checkpoint.as_ref().unwrap().all_passed() {
                break 'laps;
            }
            s.last.section = index;
            s.last.lap = lap;
            s.last.speed_kmh = m.checkpoint.as_ref().unwrap().next_speed().unwrap_or(180.);
            frame(m, s, 16)?;
            count += 1;
            assert_eq!(m.report.checkpoints, count);
            #[cfg(feature = "desktop")]
            assert_eq!(s.last.map_audio_cues.pop(), Some(CHECKPOINT_CUE));
        }
    }
    assert!(count > 0 && m.checkpoint.as_ref().unwrap().all_passed());
    match m.report.mission.as_str() {
        "chapter1:12:0" => assert_eq!(m.report.limit_ms, Some(110000)),
        "extra1:11:0" => {
            assert_eq!(count, 10);
            assert_eq!(m.report.limit_ms, Some(m.initial_limit.unwrap() + 133000));
        }
        "chapter_fengshen2:6:0" => assert_eq!(count, 10),
        "chapter_fengshen:9:0" => assert_eq!(count, 6),
        _ => {}
    }
    Ok(())
}

fn challenge(
    m: &mut Mission,
    s: &mut HeadlessSession,
    kind: &str,
    reason: &str,
) -> Result<(), String> {
    assert_eq!(m.report.kind, kind);
    for tick in 0..225 {
        s.advance(f64::from(tick * TICK_MS), &[])?;
        m.update(s)?;
        if s.last.elapsed_ms > 0. {
            break;
        }
    }
    assert!(s.last.elapsed_ms > 0. && m.report.passed.is_none());
    match kind {
        "StayZone" => {
            let (goal, other) = m.zone.as_ref().unwrap().test_centers();
            if let Some(p) = other {
                s.last.position = p;
                frame(m, s, 16)?;
                frame(m, s, 3100)?;
                assert!(m.report.zone.as_ref().unwrap().wrong_ring);
            }
            s.last.position = goal;
            frame(m, s, 16)?;
            frame(m, s, 4484)?;
            frame(m, s, 1)?;
        }
        "Tracing" | "Escape" => {
            let pursuit = m.pursuit.as_mut().unwrap();
            let [x, y, z] = pursuit.sampler.sample(s.last.elapsed_ms + 16.)?.position;
            s.last.position = [x, z, -y];
            if kind == "Tracing" {
                // Take first by route progress, even with a negative display lead.
                s.last.continuous_distance = -1000.;
                s.last.route_lap = 1;
                s.last.local_distance = 10000.;
                frame(m, s, 16)?;
                assert!(m.report.lead_m.unwrap() < 0.);
                assert_eq!(m.report.passed, None);
                frame(m, s, 16)?;
            } else {
                // Distance is live before the recording starts moving.
                assert!(s.last.elapsed_ms + 16. < f64::from(-pursuit.rules.start_offset_ms()));
                s.last.position[0] += 8. * (f64::from(pursuit.rules.max_distance_m()) + 1.);
                frame(m, s, 16)?;
            }
        }
        "ItemAttack" | "ItemAttackCheckPoint" => attack(m, s)?,
        "AiKart" => {
            assert!(s.story_fleet.is_some() && m.report.opponents > 0);
            match m.report.mission.as_str() {
                "chapter_NewChina2:8:0" => assert!(m.report.ai_paths > 0),
                "chapter2:3:0" => assert_eq!(m.report.ai_paths, 0),
                _ => {}
            }
        }
        "KnockOut" => assert!(!m.rivals.is_empty()),
        _ => {}
    }
    if m.checkpoint.is_some() {
        gates(m, s)?;
    }
    if reason == "finishLine" || kind == "KnockOut" {
        s.last.lap = m.laps + 1;
        s.last.finished = true;
        frame(m, s, 16)?;
    }
    if m.report.passed != Some(true) || m.report.reason != Some(reason) {
        return Err(format!("{:?}", m.report));
    }
    assert!(m.report.finish_ms.is_some());
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_shadow_clock() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, _) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    // A level with startOffset=-3000 and a control without an offset.
    for (id, duration) in [
        ("chapter_olympos:9:0", 192_240_u32),
        ("chapter1:3:0", 113_550),
    ] {
        let mission = pack.story_mission(id)?;
        let ghost = mission.opponent.as_ref().unwrap();
        assert_eq!(mission.report.kind, "Shadow");
        assert_eq!(ghost.best_time_ms(), i64::from(duration));
        assert_eq!(
            (
                mission.report.limit_ms,
                ghost.sampler()?.effective_time_ms(0.)
            ),
            (Some(duration), 7000.),
            "{id}"
        );
        for time in [duration - 1, duration, duration + 1] {
            for finished in [false, true] {
                let mut report = mission.report.clone();
                report.resolve(f64::from(time), finished, false, None);
                let expected = if time > duration {
                    Some("timeout")
                } else {
                    finished.then_some("finishLine")
                };
                assert_eq!(
                    report.reason, expected,
                    "{id} at {time}, finished={finished}"
                );
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_outcomes() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let extra = std::env::var("OPENKART_STORY_PROBES").unwrap_or_default();
    let mut cases = Vec::new();
    if extra.is_empty() {
        cases.extend_from_slice(CASES);
    } else {
        for row in extra.lines() {
            let (id, kind) = row
                .split_once(' ')
                .ok_or("expected a mission ID and kind")?;
            let reason = CASES
                .iter()
                .find(|c| c.1 == kind)
                .ok_or("unknown story family")?
                .2;
            cases.push((id, kind, reason));
        }
    }
    for (id, kind, reason) in cases {
        eprintln!("START {id} {kind}");
        let mut race = load(pack, &catalog, id, None)?;
        assert!(
            !race.recording_allowed,
            "story must not create a time-trial PB"
        );
        let mut session = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        #[cfg(feature = "desktop")]
        let initial = serde_json::to_value(&m.report).unwrap();
        challenge(m, &mut session, kind, reason)?;
        #[cfg(feature = "desktop")]
        {
            // Retry the same loaded race and compare the *whole* report.
            // The mission owns objectives. The session owns physics, poses,
            // routes and input state. Restart both just like the desktop.
            let first = serde_json::to_value(&m.report).unwrap();
            let generation = session.last.revision.generation;
            m.restart()?;
            session.restart(0.)?;
            assert_eq!(session.last.revision.generation, generation + 1);
            assert!(session.story_fleet.is_none() && session.story_routes.is_empty());
            assert_eq!(
                serde_json::to_value(&m.report).unwrap(),
                initial,
                "reset {id}"
            );
            challenge(m, &mut session, kind, reason)?;
            assert_eq!(
                serde_json::to_value(&m.report).unwrap(),
                first,
                "retry {id}"
            );
        }
        eprintln!("PASS {id} {kind} {reason}");
        session.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    Ok(())
}

#[test]
fn finish_line_does_not_override_unmet_objectives() {
    let mut target = Report {
        items: Some(items::Stats {
            targets: 2,
            destroyed: 1,
            ..Default::default()
        }),
        ..Default::default()
    };
    target.resolve(100., true, false, None);
    assert_eq!(target.reason, Some("remainingTargets"));
    let mut gate = Report::default();
    gate.resolve(100., true, true, None);
    assert_eq!(gate.reason, Some("missedGate"));
    let mut zone = Report {
        zone: Some(zone::Status {
            held_ms: 4500,
            ..Default::default()
        }),
        ..Default::default()
    };
    zone.resolve(100., true, false, None);
    assert_eq!(zone.reason, Some("zoneNotHeld"));
    let mut collision = Report {
        collisions: 2,
        collision_limit: Some(2),
        ..Default::default()
    };
    collision.resolve(100., true, false, None);
    assert_eq!(collision.reason, Some("collisionLimit"));
    for report in [target, gate, zone, collision] {
        assert_eq!(report.passed, Some(false))
    }
}

#[test]
fn only_a_timely_finish_counts_and_the_first_result_sticks() {
    for (time, ok) in [(1000., true), (1001., false)] {
        let mut r = Report {
            limit_ms: Some(1000),
            ..Default::default()
        };
        r.resolve(time, true, false, None);
        r.resolve(time + 1., false, false, Some((!ok, "conflict")));
        assert_eq!(r.passed, Some(ok));
        assert_eq!(r.finish_ms, Some(time as u32));
        assert_eq!(r.reason, Some(if ok { "finishLine" } else { "timeout" }));
    }
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_missing_track_rules_on_fixture() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    for (id, track, kind, reason) in [
        (
            "chapter_themePark:7:0",
            "village_R07",
            "TimeAttack",
            "finishLine",
        ),
        ("xyy_1:1:0", "xyy_I01", "TimeAttack", "finishLine"),
        ("xyy_1:3:0", "xyy_R01", "KnockOut", "survived"),
        ("xyy_1:6:0", "xyy_R01", "TimeAttack", "finishLine"),
        ("xyy_1:7:0", "xyy_I01", "Tracing", "overtook"),
        ("xyy_1:8:0", "xyy_I01", "Shadow", "finishLine"),
        ("xyy_1:9:0", "xyy_I01", "AiKart", "finishLine"),
    ] {
        let mut race = load(pack, &catalog, id, Some(track))?;
        let mut session = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        assert_eq!(m.report.mission, id);
        challenge(m, &mut session, kind, reason)?;
        eprintln!(
            "RULE_ONLY {id} {kind} {reason} required={track} fixture={}",
            m.track
        );
        session.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    Ok(())
}

#[test]
fn ai_optional_deadline() {
    for raw in [None, Some("0"), Some("6000")] {
        let r = Report {
            kind: "AiKart".into(),
            limit_ms: mission_limit(raw).unwrap(),
            ..Default::default()
        };
        assert_eq!(r.limit_ms.is_some(), raw == Some("6000"));
        assert!(!r.expired(6000.));
        assert_eq!(r.expired(6001.), raw == Some("6000"));
    }
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires the P3563 CN client pack"]
fn simultaneous_story_finish_uses_the_local_crossing_only_on_the_verdict_tick() -> Result<(), String>
{
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let mut race = load(pack, &catalog, "chapter2:19", None)?;
    let mut session = race.start_headless(race.start_slot())?;
    let m = race.story.as_mut().unwrap();
    // Let the fleet run without player input. On retry supply only the
    // player's finish observation at the same update as the first NPC.
    let mut crossing = None;
    for retry in [false, true] {
        if retry {
            m.restart()?;
            session.restart(0.)?;
        }
        for tick in 0..=12000 {
            session.advance(f64::from(tick * TICK_MS), &[])?;
            if crossing == Some(tick) {
                session.last.lap = m.laps + 1;
                session.last.finished = true;
            }
            m.update(&mut session)?;
            if m.report.passed.is_some() {
                if retry {
                    assert_eq!(Some(tick), crossing);
                    assert_eq!(m.report.reason, Some("finishLine"));
                    assert_eq!(m.report.passed, Some(true));
                    assert_eq!(
                        m.rider_results,
                        vec![
                            (1, FinishOutcome::MissedTarget),
                            (2, FinishOutcome::MissedTarget),
                            (3, FinishOutcome::MissedTarget),
                        ]
                    );
                } else {
                    crossing = Some(tick);
                    assert_eq!(m.report.reason, Some("opponentFinished"));
                    assert!(!m.rider_results.is_empty());
                    assert!(m
                        .rider_results
                        .iter()
                        .all(|(_, result)| *result == FinishOutcome::BeatTarget));
                    session.last.revision.simulation += 1;
                    session.last.finished = true;
                    m.update(&mut session)?;
                    assert_eq!(m.report.passed, Some(false));
                }
                break;
            }
        }
        assert!(m.report.passed.is_some());
    }
    session.try_end()
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_vehicle_contacts_reach_player_physics() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    for id in ["chapter2:3:0", "chapter_NewChina2:8:0"] {
        let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        // Keep the closing pair isolated. Other starting paths can put the
        // two Ex cars in contact before the player reaches them.
        let fleet = m.fleet.as_mut().unwrap();
        for (i, driver) in fleet.drivers.iter_mut().enumerate() {
            if driver.ex {
                driver.path_override = Some(i);
            }
        }
        for tick in 0..=250 {
            s.advance(f64::from(tick * TICK_MS), &[])?;
            m.update(&mut s)?;
        }
        let observe = |s: &mut HeadlessSession| first_npc(s, ScenarioRequest::observe());
        let npc = observe(&mut s)?;
        assert!(npc.contact_at.is_none(), "{id} already in contact");
        // Set up a closing pair after the player step, before Mission::update.
        // The NPC follows the real course and the impulse must reach the live kart.
        s.advance(f64::from(251 * TICK_MS), &[])?;
        let ahead = |p: f64, v: f64| p + v * f64::from(TICK_MS) / 1000.;
        let p = npc.position;
        let v = npc.velocity;
        let body = [
            ahead(p.x, v.x) - 1.,
            ahead(p.z, v.z),
            -ahead(p.y, v.y),
            80.,
            0.,
            0.,
        ];
        s.engine
            .simulation_write(s.session, 1, 0, 0, 0, &body)
            .map_err(|e| e.to_string())?;
        m.update(&mut s)?;
        assert_eq!(observe(&mut s)?.contact_at, Some(0), "{id}");
        let read =
            |s: &mut HeadlessSession| s.engine.simulation_read(s.session, 1, 0, 0, 3, 3).unwrap();
        let velocity = read(&mut s);
        assert_ne!(velocity, &body[3..], "{id}");
        m.update(&mut s)?;
        assert_eq!(read(&mut s), velocity);
        s.advance(f64::from(252 * TICK_MS), &[])?;
        m.update(&mut s)?;
        assert_eq!(
            observe(&mut s)?.contact_at,
            Some(s.last.elapsed_ms as u32),
            "{id}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_pursuit_launch_and_delayed_failure() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    for (id, reason) in [
        ("chapter1:8:0", "overtook"),
        ("chapter1:8:0", "lostContact"),
        ("chapter4:6:0", "escaped"),
        ("chapter4:6:0", "caught"),
    ] {
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        for tick in 0..225 {
            s.advance(f64::from(tick * TICK_MS), &[])?;
            if s.last.phase == 2 {
                break;
            }
            assert!(!m.update(&mut s)?);
            assert!(m.report.distance_m.is_none() && s.story_routes.is_empty());
        }
        assert_eq!(s.last.phase, 2);
        assert_eq!((s.last.route_lap, s.last.lap), (0, 1));
        assert_eq!(m.report.opponents, 1);
        // Script GO at exactly zero, with no preceding observation of a deficit.
        s.last.elapsed_ms = 0.;
        let sampler = &mut m.pursuit.as_mut().unwrap().sampler;
        let [x, y, z] = sampler.sample(0.)?.position;
        s.last.position = [x, z, -y];
        if matches!(reason, "escaped" | "lostContact") {
            s.last.position[0] += 21. * 8.;
        }
        s.last.route_lap = 1;
        s.last.continuous_distance = -1000.;
        assert_eq!(m.update(&mut s)?, reason == "escaped");
        assert_eq!(s.story_routes.len(), 1);
        assert!(m.report.distance_m.is_some());
        assert!(!m.update(&mut s)?);
        if reason != "escaped" {
            assert_eq!(m.report.passed, None);
            s.last.position = [x, z, -y];
            s.last.route_lap = 0;
            s.last.local_distance = -1000.;
            if reason == "caught" {
                // Losing first at the shared start is safe. One ms later
                // it sticks, even if the driver recovers on the next step.
                s.last.continuous_distance = 1000.;
                frame(m, &mut s, 2000)?;
                frame(m, &mut s, 1)?;
                assert_eq!(m.report.passed, None);
                s.last.route_lap = 1;
            }
            frame(m, &mut s, 1)?;
        }
        assert_eq!(m.report.reason, Some(reason));
        assert_eq!(
            m.report.passed,
            Some(matches!(reason, "overtook" | "escaped"))
        );
        assert_eq!(m.report.finish_ms, Some(s.last.elapsed_ms as u32));
        let report = serde_json::to_value(&m.report).unwrap();
        let expected = match reason {
            "overtook" | "escaped" => json!(
                s.last.elapsed_ms as i64
                    + i64::from(m.pursuit.as_ref().unwrap().rules.start_offset_ms())
            ),
            _ => Value::Null,
        };
        assert_eq!(report["finish_since_base_ms"], expected, "{id} {reason}");
        s.last.revision.simulation += 1;
        s.last.elapsed_ms += 5001.;
        assert!(!m.update(&mut s)?);
        assert_eq!(
            serde_json::to_value(&m.report).unwrap(),
            report,
            "{id} {reason}"
        );
        s.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    Ok(())
}

fn original_story_recording(
    pack: &mut RacePack,
    chapter: &str,
    step_id: &str,
) -> Result<GhostPlayback, String> {
    let client = pack.prepared.as_mut().unwrap();
    let chapter = format!("{}/{chapter}", super::root(client));
    let steps = document(client, &format!("{chapter}/scenarioSteps.bml"))?;
    let step = rows(&steps, "Step")
        .find(|row| attr(row, "id") == Some(step_id))
        .unwrap();
    let folder = format!("{chapter}/{}", required(step, "readyStage")?);
    let drive = document(client, &format!("{folder}/drive.bml"))?;
    let level = rows(mission_mode(&drive)?, "LevelContent")
        .find(|row| attr(row, "level") == Some("0"))
        .unwrap();
    let source_ksv = client
        .find_exact(&format!("{folder}/{}.ksv", required(level, "ksv")?))?
        .unwrap();
    GhostPlayback::from_ksv_bytes(&source_ksv.bytes)
}

#[test]
#[ignore = "requires the P872 CN client pack"]
fn story_p872_pursuit_uses_only_record_zero_on_the_grid() -> Result<(), String> {
    let root = std::env::var("OPENKART_P872_DATA").map_err(|e| e.to_string())?;
    let (mut pack, _) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let original = original_story_recording(&mut pack, "chapter_pirate", "10")?;
    assert_eq!(original.drivers().len(), 3);
    assert_eq!(original.info()["headerVersion"], 8);
    let (original_words, original_player) = original.drivers().next().unwrap();

    let mut mission = pack.story_mission("chapter_pirate:10:0")?;
    let ghost = mission.opponent.take().unwrap();
    assert_eq!(mission.report.kind, "Escape");
    assert_eq!(mission.report.opponents, 1);
    assert_eq!(ghost.drivers().len(), 1);
    let (words, player) = ghost.drivers().next().unwrap();
    assert_eq!(words, original_words);
    assert_eq!(
        ghost.info()["headerVersion"],
        original.info()["headerVersion"]
    );
    assert_eq!(words, mission.pursuit.unwrap().sampler.words);
    assert_eq!(player["equipment"]["kart"], 85);
    assert_eq!(player["equipment"]["kartPaint"], 8);
    let recorded_slot = &original_player["equipment"]["startSlot"];
    assert_eq!(&player["equipment"]["startSlot"], recorded_slot);
    let recorded_slot = recorded_slot.as_u64().unwrap();
    assert_eq!(ghost.vacant_start_slot(), u8::from(recorded_slot == 0));

    let knockout = pack.story_mission("chapter1:11:0")?;
    assert_eq!(knockout.report.kind, "KnockOut");
    assert_eq!(knockout.report.opponents, 2);
    let knockout_ghost = knockout.opponent.unwrap();
    assert_eq!(knockout_ghost.drivers().len(), 2);
    assert_eq!(knockout_ghost.story_opponent_uniform(), None);
    Ok(())
}

#[test]
#[ignore = "requires the P872 CN client pack"]
fn story_p872_shadow_uses_the_authored_appearance() -> Result<(), String> {
    let root = std::env::var("OPENKART_P872_DATA").map_err(|e| e.to_string())?;
    let (mut pack, _) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let mission = pack.story_mission("chapter1:3:0")?;
    assert_eq!(mission.report.kind, "Shadow");
    let ghost = mission.opponent.unwrap();
    let (_, player) = ghost.drivers().next().unwrap();
    for (field, expected) in [("kart", 0), ("character", 3), ("kartPaint", 2)] {
        assert_eq!(player["equipment"][field], expected, "{field}");
    }
    assert_eq!(ghost.story_opponent_uniform(), Some(0));
    assert!(player["equipment"]["characterColor"].is_null());
    Ok(())
}

#[test]
#[ignore = "requires the P1141 and P1616 CN client packs"]
fn story_classic_layout_keeps_recorded_opponents_outside_p872() -> Result<(), String> {
    for version in ["P1141", "P1616"] {
        let root =
            std::env::var(format!("OPENKART_TEST_{version}_DATA")).map_err(|e| e.to_string())?;
        let (mut pack, _) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
        assert_eq!(pack.prepared.as_mut().unwrap().resource_version()?, "p872");
        for (chapter, step) in [("chapter_pirate", "10"), ("chapter1", "3")] {
            let original = original_story_recording(&mut pack, chapter, step)?;
            let id = format!("{chapter}:{step}:0");
            let mission = pack.story_mission(&id)?;
            let ghost = mission.opponent.unwrap();
            assert_eq!(
                ghost.drivers().len(),
                original.drivers().len(),
                "{version} {id}"
            );
            assert!(ghost.drivers().eq(original.drivers()), "{version} {id}");
            assert_eq!(ghost.story_opponent_uniform(), None, "{version} {id}");
        }
    }
    Ok(())
}

#[cfg(feature = "desktop")]
fn drive_attempt(m: &mut Mission, s: &mut HeadlessSession, drive: bool) -> Result<(), String> {
    use crate::{action, session::Action, InputEdge};
    let mut pilot = pilot::Pilot::default();
    let mut held = Action::default();
    let mut edges = Vec::with_capacity(10);
    let (mut next, mut boost) = (0, 0);
    for tick in 0..10_000 {
        let now = s.last.elapsed_ms as u32;
        edges.clear();
        // Tap the accelerator near GO, then hold it and steer every 32 ms.
        // Only ordinary control edges enter the session, including on retry.
        if drive && tick >= 160 && now >= next {
            let buttons = if now == 0 {
                Action {
                    forward: tick % 2 == 0,
                    ..Default::default()
                }
            } else {
                let points = s
                    .engine
                    .sample_ahead(s.session, pilot::Pilot::lookahead(s.last.speed_kmh))
                    .map_err(|e| e.to_string())?;
                next = now + 32;
                Action {
                    forward: true,
                    brake: false,
                    ..pilot.buttons(&s.last, points, 300.)?
                }
            };
            let mut buffer = [InputEdge::default(); 8];
            edges.extend_from_slice(buttons.edges(held, &mut buffer));
            held = buttons;
        }
        if drive && now > 0 && now >= boost {
            for down in [true, false] {
                edges.push(InputEdge {
                    action: action::BOOST,
                    down,
                });
            }
            boost = now + 1000;
        }
        s.advance(f64::from(tick * TICK_MS), &edges)?;
        if m.update(s)? || s.last.finished {
            return Ok(());
        }
    }
    Err(format!("no verdict for {}", m.report.mission))
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_button_retries() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    for (id, kind, win, loss) in [
        ("chapter_olympos:3:0", "TimeAttack", "finishLine", "timeout"),
        (
            "chapter_nemoBlock:18:0",
            "CheckpointTimeAttack",
            "finishLine",
            "timeout",
        ),
        ("chapter_boomhill:7:0", "KnockOut", "survived", "eliminated"),
        ("chapter_NewMoonhill:16:0", "Escape", "escaped", "caught"),
        (
            "chapter_NewChina:17:0",
            "Tracing",
            "overtook",
            "lostContact",
        ),
    ] {
        let mut race = load(pack, &catalog, id, None)?;
        assert!(!race.recording_allowed);
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        assert!(m.items.is_none());
        assert_eq!(m.report.kind, kind);
        let initial = serde_json::to_value(&m.report).unwrap();
        let mut first = None;
        for (attempt, drive) in [true, false, true].into_iter().enumerate() {
            if attempt > 0 {
                let generation = s.last.revision.generation;
                m.restart()?;
                s.restart(0.)?;
                assert_eq!(s.last.revision.generation, generation + 1);
                assert!(s.story_routes.is_empty());
                assert_eq!(serde_json::to_value(&m.report).unwrap(), initial);
            }
            drive_attempt(m, &mut s, drive)?;
            let reason = if drive { win } else { loss };
            assert_eq!(m.report.reason, Some(reason), "{id} attempt {attempt}");
            assert_eq!(m.report.passed, Some(drive));
            let time = m.report.finish_ms.unwrap();
            assert!(time > 0);
            eprintln!("{id} {kind} {reason} {time} ms");
            if drive {
                let report = serde_json::to_value(&m.report).unwrap();
                assert_eq!(first.get_or_insert_with(|| report.clone()), &report, "{id}");
            }
        }
        s.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    Ok(())
}
