use super::{
    m1_world::{roster, POLICY, RACE},
    *,
};
use crate::{
    session::{trace_action, Action, Observation},
    InputEdge, TICK_MS,
};
use openkart_content::storage::hex;
use openkart_content_tools::pack;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub(crate) fn mixed_fixture() -> (tempfile::TempDir, PathBuf) {
    fixture_with(
        r#"
second=root/"karts/sprint"
shutil.copytree(root/"karts/box",second)
for path,key,value in [(root/"meta/package.json","karts",["box","sprint"]),(second/"kart.json","id","sprint"),(second/"physics.json","forwardForceN",7200),(second/"attachments.json","seat",[0,0.75,-0.2])]:
    doc=json.loads(path.read_text())
    doc[key]=value
    path.write_text(json.dumps(doc))
glb(second/"model.glb",[("body",box(0.7,0.5,1.4),[0.9,0.1,0.1])])
"#,
    )
}

#[test]
fn identical_selections_still_bind_independent_seats() -> Result<(), String> {
    let (_dir, path) = fixture();
    let mut race = load(&path);
    let seats = roster(2).with_teams(vec![2, 1])?;
    let shared = race.authority(seats.clone(), POLICY, LIMITS)?;
    let independent = race.authority_with_peers(
        seats.clone(),
        POLICY,
        LIMITS,
        std::iter::once(Ok(load(&path))),
    )?;
    let primary = race.input_header(seats.clone(), POLICY, "test".into())?;
    assert_eq!(shared.manifest().rules, primary.rules);
    assert!(serde_json::to_value(&primary.rules)
        .unwrap()
        .get("peers")
        .is_none());
    let manifest = independent.manifest();
    assert_eq!(manifest.roster, seats);
    assert_eq!(manifest.track, race.0.selection().0[0]);
    let mut expected = primary.rules;
    expected.peers.push(crate::match_rules::PeerRules {
        kart: expected.kart.clone(),
        source: expected.source.clone(),
        era: expected.era,
        vehicle: shared.manifest().vehicle,
    });
    assert_eq!(manifest.rules, expected);
    let mut local = race.0.frozen_grid()?;
    local.validate(shared.manifest())?;
    assert!(local.validate(manifest).is_err());
    local.push(load(&path).0.frozen_grid()?)?;
    local.validate(manifest)?;
    assert!(local.validate(shared.manifest()).is_err());
    Ok(())
}

#[test]
fn rematch_requires_a_new_grid_for_independent_vehicles() -> Result<(), String> {
    use crate::host::inputs::RaceId;
    let (_tmp, path) = mixed_fixture();
    let mut race = load(&path);
    for independent in [true, false] {
        let peers =
            independent.then(|| PreparedRace::load_content(&path, "ring", "sprint", "pilot", None));
        let mut grid = race.authority_with_peers(
            roster(2).with_teams(vec![1, 2])?,
            POLICY,
            LIMITS,
            peers.into_iter(),
        )?;
        grid.enable_car_contact()?;
        let original = grid.manifest().clone();
        assert_eq!(original.rules.peers.len(), usize::from(independent));
        grid.begin_loading(0)?;
        for id in [1, 2] {
            grid.loaded(0, RACE, ParticipantId(id), &original)?;
        }
        // Both seats time out with no input after the countdown.
        let end =
            original.rules.countdown_ms.div_ceil(original.rules.tick_ms) + LIMITS.grace_steps + 1;
        for step in 1..=end {
            grid.advance(RACE, step.into(), &[])?;
        }
        let receipt = authority::MemoryResults::default().commit(grid.pending().unwrap())?;
        grid.acknowledge(receipt.clone())?;
        let next = RaceId(RACE.0 + 1);
        if !independent {
            let mut invalid = load(&path);
            invalid.0.mode = crate::RaceMode::InfiniteBoost;
            let err = grid.rematch(&mut invalid, next).unwrap_err();
            assert_eq!(err, "Race mode does not match the shared grid");
            assert_eq!(grid.phase(), authority::Phase::Settled);
            assert_eq!(grid.manifest(), &original);
            assert_eq!(grid.receipt(), Some(&receipt));
            assert_eq!(grid.steps(), end);
        }
        let result = grid.rematch(&mut race, next);
        if independent {
            assert!(result.unwrap_err().contains("authority_with_peers"));
            assert_eq!(grid.phase(), authority::Phase::Settled);
            assert_eq!(grid.manifest(), &original);
            assert_eq!(grid.receipt(), Some(&receipt));
        } else {
            result?;
            assert_eq!(grid.phase(), authority::Phase::Preparing);
            assert_eq!(grid.manifest().roster.race(), next);
            assert_eq!(grid.manifest().roster.entries(), original.roster.entries());
            assert_eq!(grid.manifest().roster.teams(), original.roster.teams());
            assert_eq!(grid.manifest().limits, original.limits);
            assert!(grid.pending().is_none());
            assert_eq!(grid.manifest().rules, original.rules);
            assert!(grid.receipt().is_none());
            assert_eq!(grid.steps(), 0);
        }
    }
    Ok(())
}

#[cfg(feature = "desktop")]
pub(crate) fn mixed_grid(path: &Path) -> Result<authority::Authority, String> {
    let mut grid = load(path).authority_with_peers(
        roster(2).with_teams(vec![1, 2])?,
        POLICY,
        LIMITS,
        std::iter::once(PreparedRace::load_content(
            path, "ring", "sprint", "pilot", None,
        )),
    )?;
    grid.enable_car_contact()?;
    let mut binding = load(path).0.frozen_grid()?;
    binding.push(
        PreparedRace::load_content(path, "ring", "sprint", "pilot", None)?
            .0
            .frozen_grid()?,
    )?;
    binding.validate(grid.manifest())?;
    let mut changed = grid.manifest().clone();
    changed.rules.peers[0].vehicle[0] ^= 1;
    assert!(binding.validate(&changed).is_err());
    let manifest = grid.manifest().clone();
    grid.begin_loading(0)?;
    for id in [1, 2] {
        grid.loaded(0, RACE, ParticipantId(id), &manifest)?;
    }
    for step in 0..300u64 {
        let inputs = [1, 2].map(|id| {
            StepInput::from_edges(RACE, ParticipantId(id), step, step, Action::default(), &[])
                .unwrap()
        });
        grid.advance(RACE, step + 1, &inputs)?;
    }
    Ok(grid)
}

pub(crate) fn fixture() -> (tempfile::TempDir, PathBuf) {
    fixture_with("")
}

pub(crate) fn fixture_with(extra: &str) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("loose");
    let script = include_str!("../../../../docs/content-v1/example.md")
        .split("<<'PY'\n")
        .nth(1)
        .unwrap()
        .split("\nPY\n")
        .next()
        .unwrap();
    assert!(Command::new("python3")
        .args(["-c", &format!("{script}\n{extra}")])
        .arg(&src)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()
        .unwrap()
        .status
        .success());
    (tmp, src)
}
fn load(p: &Path) -> PreparedRace {
    PreparedRace::load_content(p, "ring", "box", "pilot", None).unwrap()
}

#[cfg(feature = "desktop")]
pub(crate) fn local_pair(path: &Path) -> Result<WorldSession, String> {
    let mut pair = load(path).world_session(roster(2), POLICY, None)?;
    pair.enable_car_contact()?;
    Ok(pair)
}

#[test]
fn content_tiled_start_holds_the_kart() -> Result<(), String> {
    // Subdivide the first straight around the grid without changing its
    // footprint or the start pose. Each axle starts in a different cell.
    let (_tmp, src) = fixture_with(
        r#"
a,b,c,d = road.pop(0)
cuts = [(a,b)] + [((x,0,-72),(x,0,-48)) for x in range(-8, 9)] + [(d,c)]
for (p,q),(s,r) in zip(cuts, cuts[1:]):
    road.append((p,q,r,s))
glb(track / "collision.glb", [("road", road, None), ("wall", walls, None)])
"#,
    );
    let mut race = load(&src);
    let mut s = race.session()?;
    let (_plain, path) = fixture();
    let mut control = load(&path).session()?;
    let edge = InputEdge {
        action: crate::action::FORWARD,
        down: true,
    };
    for tick in 0..=240 {
        let input = if tick == 1 {
            std::slice::from_ref(&edge)
        } else {
            &[]
        };
        let time = f64::from(tick * TICK_MS);
        let f = s.advance(time, input)?;
        let expected = control.advance(time, input)?;
        assert_eq!(f.wheel_contact, expected.wheel_contact, "tick {tick}");
        assert_eq!(f.position, expected.position, "tick {tick}");
        assert_eq!(f.velocity, expected.velocity, "tick {tick}");
    }
    assert!(s.last.position[0] > 8. && s.last.speed_kmh > 0.);
    Ok(())
}

#[test]
fn content_boundary_ramp_reaches_static_queries() -> Result<(), String> {
    let (_tmp, src) = fixture_with(
        r#"
h = 3.5073885917663574
road.append(((100,0,0.5),(100,h,3.5),(101,h,3.5),(101,0,0.5)))
glb(track / "collision.glb", [("road", road, None), ("wall", walls, None)])
"#,
    );
    let mut race = load(&src);
    let mut s = race.session()?;
    // From half a metre above the middle of the slope, in cell (25, 0).
    let ray = [100.25, 2.2536942958831787, 2., 0., -1., 0., 0.];
    s.engine
        .simulation_write(s.session, 0, 2, 0, 0, &ray)
        .unwrap();
    crate::host::engine::call_sim(&mut s.engine, s.session, "rays", &[1.])?;
    let hit = s.engine.simulation_read(s.session, 0, 3, 0, 0, 2).unwrap();
    assert!(hit[0] >= 0. && (hit[1] - 0.5).abs() < 1e-6);
    Ok(())
}

#[test]
fn content_vectors() {
    let (_tmp, src) = fixture();
    let prepared = load(&src);
    let id = prepared.0.content().unwrap().identity;
    for (key, actual, expected) in [
        (
            "collision",
            id.collision,
            "b6ffe4675901a986aceec16be6c45643d5e5d56e6a8b834697fa17c31cb63fd4",
        ),
        (
            "checkpoints",
            id.checkpoints,
            "33e9816ce747cd662d309df211c98e1a440911e76ed0631c2ab8993352846dc2",
        ),
        (
            "vehicle",
            id.vehicle,
            "945c2333f080563f8f50e23c842847692b8d1ffe94976f44d1b15a9f885c58ee",
        ),
        (
            "rules",
            id.rules,
            "5362badae81a8c468c31885b6424976aa762735fc3b065c5cd9fe685d6e45676",
        ),
        (
            "resources",
            id.resources,
            "384bff99be395fa3c7b49347549719d52070db1027631bb5da65537b77df3eb4",
        ),
        (
            "room",
            id.room_rules,
            "b860f2742a5781c0605a44a402e272fb890529f061128d9766855b7cec6ed953",
        ),
    ] {
        assert_eq!(hex(&actual), expected, "{key}");
    }
}

#[test]
fn content_full_race() -> Result<(), String> {
    // A new process replays only the recorded edges, without running the pilot.
    if let Some(root) = std::env::var_os("OPENKART_C1_TRACE_ROOT") {
        let root = PathBuf::from(root);
        let data = fs::read(root.join("inputs")).unwrap();
        let mut replay = load(&root.join("packed")).session()?;
        let mut trace = Sha256::new();
        let mut bytes = data.as_slice();
        let mut tick = 0;
        while let Some((&count, remaining)) = bytes.split_first() {
            let (row, rest) = remaining.split_at(5 * count as usize);
            let edges = row
                .chunks_exact(5)
                .map(|e| InputEdge {
                    action: u32::from_le_bytes(e[..4].try_into().unwrap()),
                    down: e[4] != 0,
                })
                .collect::<Vec<_>>();
            let f = replay.advance(f64::from(tick * TICK_MS), &edges)?;
            trace.update(format!("{f:?}"));
            tick += 1;
            bytes = rest;
        }
        assert!(replay.last.results_complete);
        assert_eq!(
            fs::read(root.join("expected")).unwrap(),
            trace.finalize().to_vec()
        );
        return Ok(());
    }
    let (tmp, src) = fixture();
    let out = tmp.path().join("packed");
    assert_eq!(pack(&src, &out).unwrap().files.len(), 11);
    let mut loose = load(&src);
    let mut packed = load(&out);
    let mut pilot = loose.rollout()?;
    let mut a = loose.session()?;
    let mut b = packed.session()?;
    let mut ga = loose.world_session(roster(1), POLICY, Some("test".into()))?;
    let mut gb = packed.world_session(roster(1), POLICY, Some("test".into()))?;
    assert_eq!(ga.log().unwrap().0, gb.log().unwrap().0);
    assert!(matches!(
        ga.log().unwrap().0.rules.source,
        crate::match_rules::RuleSource::ContentV1 {
            driving_profile: 1,
            ..
        }
    ));
    let mut held = Action::default();
    let mut edges = [InputEdge::default(); 8];
    let mut gates = vec![];
    let mut recorded = vec![];
    let mut trace = Sha256::new();
    for tick in 0..12000 {
        let obs = Observation::read(&mut pilot)?;
        let next = trace_action(obs, tick);
        let input = next.edges(held, &mut edges);
        recorded.push(input.len() as u8);
        for e in input {
            recorded.extend(e.action.to_le_bytes());
            recorded.push(e.down.into());
        }
        let time = f64::from(tick * TICK_MS);
        let f = a.advance(time, input)?;
        let g = b.advance(time, input)?;
        let r = pilot.advance(time, input)?;
        assert_eq!(
            f.position.map(f64::to_bits),
            r.position.map(f64::to_bits),
            "tick {tick}"
        );
        assert_eq!(
            f.velocity.map(f64::to_bits),
            r.velocity.map(f64::to_bits),
            "tick {tick}"
        );
        assert_eq!((f.phase, f.section, f.lap), (r.phase, r.section, r.lap));
        let encoded = format!("{f:?}");
        assert_eq!(encoded, format!("{g:?}"), "tick {tick}");
        trace.update(encoded);
        if !ga.all_finished() {
            let batch = [StepInput::from_edges(
                RACE,
                ParticipantId(1),
                tick.into(),
                tick.into(),
                next,
                input,
            )?];
            let frame = ga.advance(&batch)?[0];
            assert_eq!(frame, gb.advance(&batch)?[0], "tick {tick}");
            assert_eq!(*r, frame, "grid tick {tick}");
            assert_eq!(ga.gate_events(), gb.gate_events());
            gates.extend(ga.gate_events().iter().map(|e| e.pass.gate));
        }
        if f.finished && f.results_complete {
            assert_eq!(gates, [0, 1, 2, 3, 4, 5, 6, 7, 0]);
            assert_eq!(ga.finishers(), gb.finishers());
            assert_eq!(ga.finishers()[0].rank, Some(1));
            assert_eq!(Some(f.results.unwrap().finish_ms), r.finish_ms);
            let digest = trace.finalize();
            eprintln!(
                "tick={tick} finish={:?} trace={:x} edges={:x}",
                f.results,
                digest,
                Sha256::digest(&recorded)
            );
            fs::write(tmp.path().join("inputs"), recorded).unwrap();
            fs::write(tmp.path().join("expected"), digest).unwrap();
            let child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "world_session::content::content_full_race",
                    "--nocapture",
                ])
                .env("OPENKART_C1_TRACE_ROOT", tmp.path())
                .output()
                .unwrap();
            assert!(
                child.status.success()
                    && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
                "{child:?}"
            );
            return Ok(());
        }
        held = next;
    }
    Err(format!("Pilot failed {:?}", pilot.last()))
}

const LIMITS: authority::Limits = authority::Limits {
    loading_steps: 10,
    grace_steps: 10,
    first_finish_steps: Some(12000),
    finish_steps: 500,
};

#[test]
fn reconnect_grace_is_per_seat_and_cannot_override_settlement() -> Result<(), String> {
    let (_tmp, src) = fixture();
    let mut race = load(&src);
    let rules = race
        .authority(roster(2), POLICY, LIMITS)?
        .manifest()
        .rules
        .clone();
    let countdown = rules.countdown_ms.div_ceil(rules.tick_ms);
    let grace = LIMITS.grace_steps;
    let cap = LIMITS.reconnect_steps();
    for duration in [cap + 1, grace + 2] {
        let end = countdown + duration;
        let limits = authority::Limits {
            first_finish_steps: (duration < cap).then_some(end),
            ..LIMITS
        };
        let mut a = race.authority(roster(2), POLICY, limits)?;
        let manifest = a.manifest().clone();
        a.begin_loading(0)?;
        for id in [1, 2] {
            a.loaded(0, RACE, ParticipantId(id), &manifest)?;
        }
        assert!(a.advance_reconnecting(RACE, 1, &[], 4).is_err());
        for step in 0..countdown {
            let inputs = [1, 2].map(|id| {
                StepInput::from_edges(
                    RACE,
                    ParticipantId(id),
                    step.into(),
                    step.into(),
                    Action::default(),
                    &[],
                )
                .unwrap()
            });
            a.advance(RACE, u64::from(step) + 1, &inputs)?;
        }
        for missed in 1..=duration {
            let now = u64::from(countdown + missed);
            a.advance_reconnecting(RACE, now, &[], 2)?;
            assert_eq!(a.is_dnf(ParticipantId(1))?, missed > grace);
            assert_eq!(
                a.is_dnf(ParticipantId(2))?,
                missed > cap || missed == duration
            );
            assert_eq!(a.pending().is_some(), missed == duration);
        }
    }
    Ok(())
}

#[test]
fn content_two_driver_settlement() -> Result<(), String> {
    let (tmp, src) = fixture();
    let out = tmp.path().join("packed");
    pack(&src, &out).unwrap();
    pair_trace(&src, &out, |_| {})
}

pub(crate) fn pair_trace(
    src: &Path,
    out: &Path,
    mut sample: impl FnMut(&authority::Authority),
) -> Result<(), String> {
    let mut a = load(src).authority(roster(2), POLICY, LIMITS)?;
    let mut b = load(out).authority(roster(2), POLICY, LIMITS)?;
    let manifest = a.manifest().clone();
    assert_eq!(&manifest, b.manifest());
    for race in [&mut a, &mut b] {
        race.begin_loading(0)?;
        for id in [1, 2] {
            race.loaded(0, RACE, ParticipantId(id), &manifest)?;
        }
    }
    let mut held = [Action::default(); 2];
    for tick in 0..12000u64 {
        let mut batch = vec![];
        for (index, prev) in held.iter_mut().enumerate() {
            let id = ParticipantId(index as u64 + 1);
            let x = if tick == 0 {
                0.
            } else {
                let obs = a.observe(id)?;
                obs.ahead[1]
                    .or(obs.ahead[0])
                    .or(obs.ahead[2])
                    .unwrap_or_default()[0]
            };
            let next = Action {
                forward: tick > 0,
                left: x > 2.,
                right: x < -2.,
                ..Default::default()
            };
            let mut edges = [InputEdge::default(); 8];
            batch.push(StepInput::from_edges(
                RACE,
                id,
                tick,
                tick,
                next,
                next.edges(*prev, &mut edges),
            )?);
            *prev = next;
        }
        a.advance(RACE, tick + 1, &batch)?;
        b.advance(RACE, tick + 1, &batch)?;
        assert_eq!(a.frames(), b.frames(), "tick {tick}");
        assert_eq!(a.events(), b.events());
        assert!(a.contact_events().is_empty());
        sample(&a);
        if tick == 0 {
            assert_eq!(a.frames()[0].position, [-4., 0., -57.]);
            assert_eq!(a.frames()[1].position, [-4., 0., -63.]);
        }
        if let Some(result) = a.pending() {
            assert_eq!(Some(&result), b.pending().as_ref());
            assert!(result.dnf.is_empty());
            assert_eq!(result.finishers.len(), 2);
            let mut store = authority::MemoryResults::default();
            eprintln!("pair {:?}", result.finishers);
            for race in [&mut a, &mut b] {
                race.acknowledge(store.commit(race.pending().unwrap())?)?;
                assert_eq!(race.phase(), authority::Phase::Settled);
            }
            return Ok(());
        }
    }
    Err("Missing grid settlement".into())
}

fn replace(path: &Path, from: &[u8], to: &[u8]) {
    let mut bytes = fs::read(path).unwrap();
    let at = bytes.windows(from.len()).position(|w| w == from).unwrap();
    bytes.splice(at..at + from.len(), to.iter().copied());
    fs::write(path, bytes).unwrap();
}

#[test]
fn content_peers_require_matching_laps_and_contact() -> Result<(), String> {
    let (tmp, loose) = fixture();
    let packed = tmp.path().join("packed");
    pack(&loose, &packed).unwrap();
    for (a, b) in [(&loose, &packed), (&packed, &loose)] {
        let mut server = load(a).authority(roster(2), POLICY, LIMITS)?;
        server.enable_car_contact()?;
        server.begin_loading(0)?;
        let mut old = server.manifest().clone();
        old.rules.physics = 1;
        assert_ne!(old.rules.digest(), server.manifest().rules.digest());
        assert!(server
            .loaded(1, RACE, ParticipantId(1), &old)
            .unwrap_err()
            .contains("rules.physics"));
        assert_eq!(server.steps(), 0);
        for (laps, contact, field) in [(1, false, "rules.contact"), (2, true, "rules.laps")] {
            let mut peer = PreparedRace::load_content(b, "ring", "box", "pilot", Some(laps))?
                .authority(roster(2), POLICY, LIMITS)?;
            if contact {
                peer.enable_car_contact()?;
            }
            peer.begin_loading(0)?;
            let local = server.manifest().clone();
            let other = peer.manifest().clone();
            for (receiver, remote) in [(&mut server, &other), (&mut peer, &local)] {
                let error = receiver
                    .loaded(1, RACE, ParticipantId(1), remote)
                    .unwrap_err();
                assert!(error.contains(field), "{error}");
                assert_eq!(receiver.steps(), 0);
            }
        }
        let mut peer = load(b).authority(roster(2), POLICY, LIMITS)?;
        peer.enable_car_contact()?;
        assert!(server
            .loaded(2, RACE, ParticipantId(1), peer.manifest())?
            .is_none());
        assert!(server
            .loaded(2, RACE, ParticipantId(2), peer.manifest())?
            .is_some());
    }
    Ok(())
}

#[test]
fn content_agreement_and_lazy_media() -> Result<(), String> {
    let (tmp, src) = fixture();
    let mut original = load(&src);
    let base = original
        .authority(roster(1), POLICY, LIMITS)?
        .manifest()
        .clone();
    let journal = original.input_header(roster(1), POLICY, "test".into())?;
    let mut empty = original.session()?;
    empty.bind_inputs(journal.clone(), true)?;
    let empty = empty.take_input_log().unwrap();
    let mut recorded = original.session()?;
    recorded.bind_inputs(journal.clone(), true)?;
    recorded.advance(0., &[])?;
    let log = recorded.take_input_log().unwrap();
    let mut pair = original.authority(roster(2), POLICY, LIMITS)?;
    let no_contact = pair.manifest().clone();
    pair.enable_car_contact()?;
    assert_eq!(pair.manifest().rules.contact, Some(3));
    assert_ne!(pair.manifest().rules.digest(), no_contact.rules.digest());
    assert!(pair
        .manifest()
        .validate(&no_contact)
        .unwrap_err()
        .contains("rules.contact"));
    assert_eq!(base.rules, journal.rules);
    assert!(pair.enable_items(42, vec![]).is_err());
    let first = pack(&src, tmp.path().join("initial")).unwrap().report;
    let track = src.join("tracks/ring");
    replace(
        &track.join("track.json"),
        b"\"laps\": 1",
        b"\"laps\": 1, \"music\":\"tone.wav\", \"preview\":\"preview.png\"",
    );
    let media = r#"
import wave,sys,zlib,struct
from pathlib import Path
p=Path(sys.argv[1])
with wave.open(str(p/'tone.wav'),'wb') as w:
    w.setparams((1,2,44100,1,'NONE',''))
    w.writeframes(bytes(2))
def chunk(key,b):
    return struct.pack('>I',len(b))+key+b+struct.pack('>I',zlib.crc32(key+b))
(p/'preview.png').write_bytes(b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR',struct.pack('>IIBBBBB',1,1,8,2,0,0,0))+chunk(b'IDAT',zlib.compress(bytes(4)))+chunk(b'IEND',b''))
"#;
    assert!(Command::new("python3")
        .args(["-c", media])
        .arg(&track)
        .status()
        .unwrap()
        .success());
    let rider = src.join("characters/pilot/model.glb");
    replace(&rider, b"0.9,0.8", b"0.7,0.6");
    replace(&track.join("scene.glb"), b"0.3,0.3", b"0.1,0.3");
    let out = tmp.path().join("media");
    let changed = pack(&src, &out).unwrap().report;
    assert_ne!(first.package_sha256, changed.package_sha256);
    assert_ne!(first.manifest_sha256, changed.manifest_sha256);
    for path in [&src, &out] {
        let mut race = load(path);
        assert_eq!(race.authority(roster(1), POLICY, LIMITS)?.manifest(), &base);
        assert_eq!(
            race.input_header(roster(1), POLICY, "test".into())?,
            journal
        );
    }
    for (i, (path, from, to, field)) in [
        (
            track.join("collision.glb"),
            [
                (-48f32).to_le_bytes(),
                3f32.to_le_bytes(),
                (-72f32).to_le_bytes(),
            ]
            .concat(),
            [
                (-48f32).to_le_bytes(),
                2f32.to_le_bytes(),
                (-72f32).to_le_bytes(),
            ]
            .concat(),
            "collision",
        ),
        (
            track.join("route.json"),
            b"[-4, 0, -57]".to_vec(),
            b"[-5, 0, -57]".to_vec(),
            "checkpoints",
        ),
        (
            src.join("karts/box/physics.json"),
            b"6000".to_vec(),
            b"5900".to_vec(),
            "vehicle",
        ),
        (
            src.join("karts/box/physics.json"),
            b"standard/1".to_vec(),
            b"standard/2".to_vec(),
            "rules.source.content_v1.driving_profile",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let saved = fs::read(&path).unwrap();
        replace(&path, &from, &to);
        let out = tmp.path().join(i.to_string());
        pack(&src, &out).unwrap();
        for root in [&src, &out] {
            let mut race = load(root);
            let mut authority = race.authority(roster(1), POLICY, LIMITS)?;
            let changed = race.input_header(roster(1), POLICY, "test".into())?;
            // Supply the original header twice. The actual destination must still match.
            let mut other = race.session()?;
            assert!(empty.replay(&mut other, &journal).is_err());
            assert!(log.replay(&mut other, &journal).is_err());
            other.bind_inputs(changed.clone(), true)?;
            if from == b"standard/1" {
                let reason = journal.validate(&changed).unwrap_err();
                assert!(reason.contains("driving_profile"), "{reason}");
                assert_ne!(changed.rules.digest(), journal.rules.digest());
            }
            assert!(log
                .replay(&mut race.session()?, &changed)
                .unwrap_err()
                .contains("manifest mismatch"));
            assert_ne!(
                race.input_header(roster(1), POLICY, "test".into())?
                    .resources,
                journal.resources
            );
            authority.begin_loading(0)?;
            assert!(authority
                .loaded(0, RACE, ParticipantId(1), &base)
                .unwrap_err()
                .contains(field));
            assert_eq!(authority.steps(), 0);
        }
        fs::write(path, saved).unwrap();
    }
    // A CPU race must never fetch presentation files or the stage-3 packlets.
    for path in [
        rider,
        track.join("scene.glb"),
        track.join("tone.wav"),
        track.join("preview.png"),
        src.join("karts/box/model.glb"),
        src.join("karts/box/attachments.json"),
    ] {
        fs::remove_file(path).unwrap();
    }
    let manifest = fs::read(out.join("manifest.okrm")).unwrap();
    for id in [4, 5] {
        let start = 24 + 80 * id + 32;
        let hash = manifest[start..start + 32].try_into().unwrap();
        let p = out.join(openkart_content::storage::filename(hash));
        assert!(p.exists());
        fs::write(p, b"unreadable visual packlet").unwrap();
    }
    assert!(openkart_content_tools::verify(&out).is_err());
    for root in [&src, &out] {
        load(root).session()?.advance(0., &[])?;
    }
    fs::remove_dir_all(src).unwrap();
    original.session()?.advance(0., &[])?;
    Ok(())
}

#[test]
fn content_physics_reaches_driver() -> Result<(), String> {
    let (_tmp, src) = fixture();
    let path = src.join("karts/box/physics.json");
    let base = load(&src).0.content().unwrap().identity;
    let mut doc: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for (key, n) in [
        ("boostMs", 3000),
        ("boostSlots", 2),
        ("brakeForceN", 2070),
        ("reverseForceN", 1725),
    ] {
        doc[key] = n.into();
    }
    fs::write(&path, doc.to_string()).unwrap();
    assert_eq!(load(&src).0.content().unwrap().identity, base);
    for (key, word, value) in [
        ("massKg", 256, 105.),
        ("halfWidthM", 257, 0.75),
        ("halfLengthM", 258, 1.5),
        ("forwardForceN", 72, 5500.),
        ("dragFactor", 73, 0.55),
        ("maxSteerDeg", 282, 20.),
        ("brakeForceN", 279, 2100.),
        ("reverseForceN", 278, 1800.),
        ("boostSlots", 308, 3.),
        ("boostMs", 309, 1234.),
    ] {
        let mut changed = doc.clone();
        changed[key] = value.into();
        fs::write(&path, changed.to_string()).unwrap();
        let mut prepared = load(&src);
        assert_ne!(prepared.0.content().unwrap().identity.vehicle, base.vehicle);
        let mut s = prepared.session()?;
        let id = s.session;
        let values = s
            .engine
            .simulation_read(id, 1, 0, 0, 0, 512)
            .map_err(|e| e.to_string())?;
        assert_eq!(values[word], value, "{key}");
        if key == "boostMs" {
            for tick in 0..230 {
                let edge = InputEdge {
                    action: crate::action::FORWARD,
                    down: true,
                };
                s.advance(
                    f64::from(tick * TICK_MS),
                    if tick == 1 {
                        std::slice::from_ref(&edge)
                    } else {
                        &[]
                    },
                )?;
            }
            assert!(s.last.wheel_contact && s.last.speed_kmh > 0.);
            s.engine
                .simulation_write(id, 1, 0, 0, 240, &[6.])
                .map_err(|e| e.to_string())?;
            s.advance(
                f64::from(230 * TICK_MS),
                &[InputEdge {
                    action: crate::action::BOOST,
                    down: true,
                }],
            )?;
            assert_eq!(
                s.engine.simulation_read(id, 1, 0, 0, 413, 1).unwrap(),
                [value]
            );
        }
    }
    Ok(())
}

#[test]
fn content_leaf_pins_and_identity() {
    let (tmp, src) = fixture();
    assert!(Command::new("python3")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tools/content-test-leaves.py"
        ))
        .arg(&src)
        .status()
        .unwrap()
        .success());
    let packed = tmp.path().join("packed");
    pack(&src, &packed).unwrap();
    let loose = load(&src);
    let release = load(&packed);
    let direct = crate::Race::load_content(
        &packed,
        "example.ring/ring",
        "example.vehicle/box",
        "example.rider/pilot",
        None,
    )
    .unwrap();
    assert_eq!(loose.content_identity().unwrap().0.len(), 2);
    assert_eq!(loose.content_identity(), release.content_identity());
    assert_eq!(direct.content_identity(), release.content_identity());
}

#[test]
fn content_profile_controls_boost_and_countersteering() -> Result<(), String> {
    let (_tmp, src) = fixture();
    let path = src.join("karts/box/physics.json");
    let original = load(&src);
    let reference = original.0.content().unwrap();
    let first = reference.identity;
    for (profile, restored) in [("standard/1", false), ("standard/2", true)] {
        let mut doc: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        doc["profile"] = profile.into();
        fs::write(&path, doc.to_string()).unwrap();
        let mut race = load(&src);
        let content = race.0.content().unwrap();
        let id = content.identity;
        let mut expected_words = reference.inputs.vehicle.values;
        if restored {
            expected_words[269] = 1.5;
            expected_words[283] = 24.2;
        }
        assert_eq!(content.inputs.vehicle.values, expected_words);
        assert_eq!(content.inputs.vehicle.flags, reference.inputs.vehicle.flags);
        assert_eq!(
            content.inputs.vehicle.packet,
            reference.inputs.vehicle.packet
        );
        assert_eq!(first.collision, id.collision);
        assert_eq!(first.checkpoints, id.checkpoints);
        assert_eq!(first.vehicle != id.vehicle, restored);
        assert_eq!(first.rules != id.rules, restored);
        assert_eq!(first.room_rules != id.room_rules, restored);
        let mut session = race.session()?;
        let mut held = Action::default();
        let mut edges = [InputEdge::default(); 8];
        // Press, countersteer, release the newer key, then release both.
        // Repeat in the opposite direction with drift held.
        let resume = f64::from(restored);
        let expected = [1., -1., resume, 0., -1., 1., -resume, 0.];
        for tick in 0..=217 {
            // Press throttle just after green to exercise the start boost.
            let next = Action {
                forward: tick >= 190,
                left: matches!(tick, 210..=212 | 215),
                right: matches!(tick, 211 | 214..=216),
                drift: (214..217).contains(&tick),
                ..Default::default()
            };
            let frame = session.advance(f64::from(tick * TICK_MS), next.edges(held, &mut edges))?;
            held = next;
            if tick == 209 {
                assert_eq!(frame.booster_state, 1);
                assert_eq!(frame.speed_kmh > 1., restored);
            }
            if tick >= 210 {
                let raw = session
                    .engine
                    .simulation_read(session.session, 1, 0, 0, 387, 1)
                    .unwrap();
                assert_eq!(
                    raw,
                    [expected[(tick - 210) as usize]],
                    "{profile} tick {tick}"
                );
            }
        }
    }
    Ok(())
}

pub(crate) fn suncoast() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("suncoast");
    assert!(Command::new("python3")
        .args(["-B", "tools/content-demo/generate.py"])
        .arg(&src)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap()
        .success());
    (tmp, src)
}

#[test]
fn content_suncoast_steering_drift_and_boosts() -> Result<(), String> {
    let (_tmp, src) = suncoast();
    let mut race = PreparedRace::load_content(&src, "suncoast", "pebble", "mochi", None)?;
    let mut pair = race.world_session(roster(2), POLICY, None)?;
    let grid = pair.advance(&[])?;
    assert_eq!(grid[0].position, [50., 0., -257.]);
    assert_eq!(grid[1].position, [53., 0., -257.]);
    check_suncoast_boosts(&mut race)?;
    for drift in [false, true] {
        let mut session = race.rollout()?;
        let mut held = Action::default();
        let mut edges = [InputEdge::default(); 8];
        // On the flat start straight, steer for 400 ms, optionally tapping
        // drift for the first 96 ms. Measure before any wall contact.
        for tick in 0..275 {
            let next = Action {
                forward: tick > 0,
                left: tick >= 250,
                drift: drift && (250..256).contains(&tick),
                ..Default::default()
            };
            let frame = session.advance(f64::from(tick * TICK_MS), next.edges(held, &mut edges))?;
            held = next;
            if tick == 249 {
                assert!((73.0..78.0).contains(&frame.speed_kmh));
            }
            if tick >= 250 {
                assert!(frame.wheel_contact && frame.crashes == 0);
            }
        }
        let frame = session.last();
        assert_eq!(frame.drifting, drift);
        let yaw = frame.forward[0].atan2(frame.forward[2]).to_degrees();
        let expected = if drift { 32.0..34.0 } else { 27.0..30.0 };
        assert!(expected.contains(&yaw), "drift={drift}, yaw={yaw}");
    }
    Ok(())
}

fn check_suncoast_boosts(race: &mut PreparedRace) -> Result<(), String> {
    // Grant one inventory boost without changing the gauge or the boost duration.
    let mut session = race.session()?;
    let mut held = Action::default();
    let mut edges = [InputEdge::default(); 8];
    for tick in 0..=249 {
        if tick == 230 {
            session
                .engine
                .simulation_write(session.session, 1, 0, 0, 240, &[6.])
                .unwrap();
        }
        let next = Action {
            forward: tick > 0,
            boost: tick == 230,
            ..Default::default()
        };
        session.advance(f64::from(tick * TICK_MS), next.edges(held, &mut edges))?;
        held = next;
    }
    assert_eq!(session.last.booster_state, 3);
    assert_eq!(session.last.slots[0], -1.);
    assert!((86.0..89.0).contains(&session.last.speed_kmh));

    // Earn a small boost by drifting and countersteering. Compare reapplying
    // the throttle with holding it through the same turn, before the wall.
    let mut speeds = [0.; 2];
    for tap in [false, true] {
        let mut session = race.session()?;
        held = Action::default();
        for tick in 0..=314 {
            let next = Action {
                forward: tick > 0 && !(tap && tick == 309),
                left: (250..290).contains(&tick),
                drift: (250..275).contains(&tick),
                right: (290..314).contains(&tick),
                ..Default::default()
            };
            let frame = session.advance(f64::from(tick * TICK_MS), next.edges(held, &mut edges))?;
            held = next;
            if tick == 308 {
                assert_eq!(frame.small_boost_ready, Some(true));
            }
            if tick == 314 {
                assert_eq!(frame.small_boost_ready, Some(!tap));
                assert_eq!(frame.booster_state, if tap { 2 } else { 0 });
                speeds[tap as usize] = frame.speed_kmh;
            }
        }
    }
    assert!(speeds[1] > speeds[0] + 1., "{speeds:?}");
    Ok(())
}

#[test]
fn infinite_boost_changes_the_earned_slot_on_the_same_drift() -> Result<(), String> {
    let (_tmp, src) = suncoast();
    let data = openkart_content::Collection::open(&src).unwrap();
    for (mode, expected) in [(RaceMode::TimeAttack, -1.), (RaceMode::InfiniteBoost, 6.)] {
        let mut session = crate::Race::prepare_static(
            &data,
            None,
            None,
            None,
            None,
            crate::RaceOptions {
                mode,
                ..crate::RaceOptions::new(1)
            },
            crate::Records::Disabled,
        )?
        .into_headless_session()?;
        let mut held = Action::default();
        let mut edges = [InputEdge::default(); 8];
        for tick in 0..=314 {
            let next = Action {
                forward: tick > 0,
                left: (250..290).contains(&tick),
                drift: (250..275).contains(&tick),
                right: (290..314).contains(&tick),
                ..Default::default()
            };
            session.advance(f64::from(tick * TICK_MS), next.edges(held, &mut edges))?;
            held = next;
        }
        assert_eq!(session.last.slots[0], expected, "{mode:?}");
    }
    Ok(())
}
