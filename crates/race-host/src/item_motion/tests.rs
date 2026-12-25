use super::*;
use openkart_simulation::race_driver::RecoveryGrades;

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn motion_changes_reject_admission_but_scene_ids_do_not() -> Result<(), String> {
    use crate::{
        authority::Limits,
        host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, VehicleId},
        item_media::RaceItems,
        PreparedRace, RaceOptions, Region,
    };
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut prepared = PreparedRace::load(
        data.as_ref(),
        "village_R01",
        "dragonSaberX",
        "bazzi",
        RaceOptions::new(1),
        Region::Cn,
    )?;
    let session = prepared.session()?;
    let parameters = session.item_parameters.unwrap();
    let roster = Roster::new(
        RaceId(7),
        vec![Entry {
            slot: 0,
            participant: ParticipantId(1),
            vehicle: VehicleId(1),
        }],
    )?;
    let mut authority = prepared.authority(
        roster,
        Policy {
            ahead: 2,
            hold_steps: 1,
        },
        Limits {
            loading_steps: 10,
            grace_steps: 50,
            first_finish_steps: None,
            finish_steps: 250,
        },
    )?;
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let mut bank = RaceItems::field(
        &mut client,
        "village_R01",
        "dragonSaberX",
        1,
        &[[1e5; 3]],
        false,
    )?;
    authority.enable_items(7, vec![[1e5; 3]])?;

    // Rebuild both digests outside Rust, using only local runtime data.
    // Pass the exact table bytes on stdin to preserve their float encoding.
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let script = r#"
import hashlib, json, struct, sys
def digest(data):
    return hashlib.sha256(data).digest()
def encode(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':')).encode()
rules, expected, boxes, start, params = json.loads(sys.stdin.buffer.readline())
tables = sys.stdin.buffer.read()
layout = digest(b'openkart.layout/1\0' + b''.join(struct.pack('<3d', *xyz) for xyz in boxes))
assert list(layout) == rules['items']['layout']
item = digest(b'openkart.items/1\0' + layout + struct.pack('<2d', *start) + encode(params) + digest(tables))
assert list(item) == rules['items']['digest']
assert list(digest(b'openkart.match/1\0' + encode(rules))) == expected
"#;
    let rules = &authority.manifest().rules;
    let start = session.item_start;
    let mut vector = serde_json::to_vec(&(
        rules,
        rules.digest(),
        &bank.rules.cubes,
        [start.duration_ms, start.forward_accel],
        parameters,
    ))
    .map_err(|e| e.to_string())?;
    vector.push(b'\n');
    vector.extend(crate::item_digest::rules_fingerprint(
        &bank.rules,
        &bank.motion,
    )?);
    let mut child = Command::new("python3")
        .args(["-c", script])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&vector)
        .map_err(|e| e.to_string())?;
    assert!(child.wait().map_err(|e| e.to_string())?.success());

    let check = |bank: &RaceItems| -> Result<(), String> {
        let mut candidate = authority.manifest().clone();
        candidate.rules.items.as_mut().unwrap().digest =
            crate::item_digest::digest(&bank.rules, &bank.motion, parameters, session.item_start)?;
        authority.manifest().validate(&candidate)
    };
    let original = bank.motion.0["rocket"].clone();
    check(&bank)?;
    for change in 0..4 {
        let motion = bank.motion.0.get_mut("rocket").unwrap();
        *motion = original.clone();
        let t = motion.tracks.get_mut("hit").unwrap();
        match change {
            0 => t.scene = Some(91),
            1 => t.node += 1,
            2 => Arc::make_mut(&mut t.bytes)[0] ^= 1,
            _ => motion.after_boost_ms = Some(741),
        }
        if change == 0 {
            check(&bank)?;
        } else {
            assert!(check(&bank).unwrap_err().contains("rules.items.digest"));
        }
    }
    Ok(())
}

#[test]
fn fly_payload_escape_uses_the_attached_bomb_window() {
    let bank = Reactions::default();
    for (name, presses, delay) in [
        ("waterFly", 7, 500),
        ("snowWaterFly", 7, 500),
        ("waterbombFly", 11, 750),
        ("waterBomb", 11, 500),
    ] {
        let ItemReaction::Hit {
            escape: Some(rule), ..
        } = bank.command(name, "hit", 0, 1000)
        else {
            panic!("missing escape for {name}");
        };
        assert_eq!(
            (rule.presses(), rule.delay_ms(1000)),
            (presses, delay),
            "{name}"
        );
    }
    assert!(matches!(
        bank.command("waterbombFly", "escape", 0, 1000),
        ItemReaction::Hit { escape: None, .. }
    ));
}

#[test]
#[ignore = "requires all six OPENKART_TEST_P*_DATA fixtures"]
fn pack_hit_recovery_rows() -> Result<(), String> {
    use crate::item_tables::{table, variant};
    for version in [872, 1141, 1243, 1616, 2626, 3563] {
        let data =
            std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).ok_or("missing fixture")?;
        let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
        for name in ["waterMine", "timeBomb", "infectedBomb", "snowBomb"] {
            let (root, index) = variant(name);
            let doc = table(&mut client, root)?;
            let bank = Reactions::load(&mut client, &Profile::new(root, index, &doc));
            assert_eq!(
                bank.after_boost_ms,
                (version != 872 && name != "infectedBomb").then_some(0),
                "{version} {name}"
            );
            let ItemReaction::Hit { recovery, .. } = bank.command(name, "hit", 0, 2000) else {
                panic!("missing hit for {version} {name}");
            };
            if name == "waterMine" {
                assert_eq!(
                    recovery,
                    bank.after_boost_ms
                        .map(|ms| (ms, RecoveryGrades::uniform(1)))
                );
            } else if version != 872 {
                assert_eq!(recovery.unwrap().0, 0, "{version} {name}");
            }
        }
    }
    Ok(())
}

#[test]
fn water_requires_vehicle_recovery_and_a_full_hit() {
    let bank = Reactions {
        after_boost_ms: Some(0),
        ..Default::default()
    };
    for (name, grade) in [
        ("rocket", 0),
        ("waterFly", 1),
        ("waterBomb", 1),
        ("waterMine", 1),
    ] {
        assert!(
            matches!(bank.command(name, "hit", 0, 1000),
            ItemReaction::Hit { recovery: Some((0, grades)), .. } if grades == RecoveryGrades::uniform(grade)),
            "{name}"
        );
    }
    assert!(matches!(
        Reactions::default().command("waterMine", "hit", 0, 1000),
        ItemReaction::Hit { recovery: None, .. }
    ));
    assert!(matches!(
        bank.command("waterMine", "escape", 0, 1000),
        ItemReaction::Hit { recovery: None, .. }
    ));
    assert!(matches!(
        bank.command("rocket", "small", 0, 1000),
        ItemReaction::Hit { recovery: None, .. }
    ));
    assert!(matches!(
        Reactions::default().command("waterBomb", "hit", 0, 1000),
        ItemReaction::Hit { recovery: None, .. }
    ));
    assert!(matches!(
        bank.command("waterFly", "escape", 0, 1000),
        ItemReaction::Hit { recovery: None, .. }
    ));
}

#[test]
fn special_impact_profiles_do_not_inherit_their_base_models_abilities() {
    let bank = Reactions::default();
    let hit = |name, phase| bank.command(name, phase, 100, 400);
    for name in ["timeBomb", "infectedBomb", "snowBomb"] {
        assert!(matches!(
            hit(name, "hit"),
            ItemReaction::Hit {
                recovery: Some((0, RecoveryGrades { early: Some(1), mid, late: Some(2) })),
                ..
            } if mid == (name == "infectedBomb").then_some(1)
        ));
        assert!(matches!(
            hit(name, "escape"),
            ItemReaction::Hit { recovery: None, .. }
        ));
    }
    assert!(matches!(
        hit("areaUfo", "area"),
        ItemReaction::AreaUfo { .. }
    ));
    for phase in ["hit", "bonus"] {
        assert!(matches!(
            hit("areaUfo", phase),
            ItemReaction::Drag { ufo: false, .. }
        ));
    }
    assert!(matches!(hit("ufo", "headband"), ItemReaction::Observe));
    assert!(matches!(
        hit("ufo", "bonus"),
        ItemReaction::Drag { ufo: true, .. }
    ));
    assert!(matches!(hit("mine", "eatBonus"), ItemReaction::Observe));
    assert!(matches!(
        hit("rocket", "hit"),
        ItemReaction::Hit { spin: false, .. }
    ));
    for name in ["lockdownRocket", "blockRocket"] {
        for phase in ["hit", "small"] {
            assert!(matches!(
                hit(name, phase),
                ItemReaction::Hit { spin: false, .. }
            ));
        }
        assert!(matches!(
            hit(name, "sub"),
            ItemReaction::LockdownDrag(Some(500))
        ));
        assert!(matches!(
            hit(name, "empSpecial"),
            ItemReaction::LockdownDrag(None)
        ));
    }
    assert!(matches!(
        hit("ufo", "hit"),
        ItemReaction::Drag {
            ufo: true,
            until: 500
        }
    ));
    assert!(matches!(hit("emp", "hit"), ItemReaction::ClearUfo));
    assert!(matches!(
        hit("lionMaskRocket", "hit"),
        ItemReaction::Hit { spin: true, .. }
    ));
    assert!(matches!(
        hit("waterBomb", "hit"),
        ItemReaction::Hit {
            escape: Some(WaterEscape::Bomb),
            ..
        }
    ));
    assert!(matches!(
        hit("waterBomb", "escape"),
        ItemReaction::Hit { escape: None, .. }
    ));
    assert!(matches!(
        hit("devil", "hit"),
        ItemReaction::Reverse {
            longitudinal: false,
            until: 500
        }
    ));
    assert!(matches!(
        hit("newDevil", "hit"),
        ItemReaction::Reverse {
            longitudinal: true,
            until: 500
        }
    ));
    assert!(matches!(
        hit("forceZone", "hit"),
        ItemReaction::ForceZone {
            at: 100,
            life_ms: 400
        }
    ));
}

#[test]
fn phase_install_falls_back_to_hit_and_preserves_the_scene_on_error() -> Result<(), String> {
    let mut reactions = Reactions::default();
    let track = |path: &str, node| Track {
        path: path.into(),
        bytes: Arc::from(path.as_bytes()),
        node,
        scene: None,
    };
    reactions.tracks.insert("hit", track("main", 4));
    reactions.tracks.insert("small", track("reduced", 5));
    let fingerprint = reactions.fingerprint();
    reactions.install_phase("escape", |path, bytes| {
        assert_eq!((path, bytes), ("main", &b"main"[..]));
        Ok(11)
    })?;
    reactions.install_phase("small", |path, _| {
        assert_eq!(path, "reduced");
        Ok(12)
    })?;
    assert!(reactions
        .install_phase("small", |_, _| Err("unavailable".into()))
        .is_err());
    for (phase, expected) in [("escape", (11, 4)), ("small", (12, 5))] {
        let ItemReaction::Hit { motion, .. } = reactions.command("rocket", phase, 10, 20) else {
            panic!("missing {phase} hit")
        };
        assert_eq!(motion, Some(expected));
    }
    assert_eq!(reactions.fingerprint(), fingerprint);
    Ok(())
}
