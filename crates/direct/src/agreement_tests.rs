use super::*;
use openkart_race_host::authority::Limits;
use serde_json::json;
use transport::Outcome;

pub(super) fn manifest() -> Manifest {
    // Intentionally use different JSON key order than the canonical encoding.
    let rules = serde_json::from_value(json!({
        "items": {"revision":3,"seed":0,"layout":vec![8;32],"digest":vec![7;32]},
        "contact":3,"teams":{"ids":[1,2],"revision":2,"points":[10,8,6,5,4,3,2,1]},
        "policy":{"hold_steps":3,"ahead":20},"laps":1,"countdown_ms":3000,"tick_ms":16,
        "source":{"legacy":{"flying_pet_id":1,"pet_id":87,"balloon":"blue","head_band":null,"goggle":5,
            "character_id":4,"kart_id":3,"character":"driver"}},
        "kart":"kart","era":"modern","speed":"standard","mode":"time-attack",
        "kart_draft":true,"physics":openkart_race_host::match_rules::PHYSICS_REVISION
    }))
    .unwrap();
    let entries = (0..2)
        .map(|slot| Entry {
            participant: ParticipantId(u64::from(slot) + 1),
            vehicle: VehicleId(u64::from(slot) + 21),
            slot,
        })
        .collect();
    Manifest {
        roster: Roster::new(RaceId(7), entries)
            .unwrap()
            .with_teams(vec![1, 2])
            .unwrap(),
        rules,
        track: "track".into(),
        dynamic: false,
        collision: [1; 32],
        checkpoints: [2; 32],
        vehicle: [3; 32],
        limits: Limits {
            loading_steps: 5,
            grace_steps: 5,
            first_finish_steps: Some(10),
            finish_steps: 5,
        },
    }
}

#[test]
fn direct_rule_vector_and_admission_errors() -> Outcome<()> {
    let m = manifest();
    let race = m.roster.race();
    let wire = Agreement::from(&m);
    assert_eq!(
        wire.rules_digest,
        [
            13, 90, 68, 8, 165, 47, 231, 245, 65, 29, 253, 214, 0, 241, 154, 218, 144, 198, 168,
            73, 10, 123, 53, 166, 218, 1, 37, 30, 42, 180, 214, 186
        ]
    );
    let packet = encode(race, &wire)?;
    decode::<Agreement>(race, &packet)?.check(&m)?;
    assert!(decode::<Agreement>(race, br#"[1,7,{}]"#)
        .unwrap_err()
        .contains("protocol 1"));
    assert!(decode::<Agreement>(RaceId(8), &packet)
        .unwrap_err()
        .contains("race"));
    let mut bad = Agreement::from(&m);
    bad.rules_digest[0] ^= 1;
    assert!(bad.check(&m).unwrap_err().contains("rules digest"));
    for (path, value) in [
        ("/physics", json!(1)),
        ("/kart_draft", json!(false)),
        ("/mode", json!("infinite-boost")),
        ("/speed", json!("s1")),
        ("/era", json!("classic")),
        ("/laps", json!(2)),
        ("/countdown_ms", json!(1)),
        ("/tick_ms", json!(17)),
        ("/kart", json!("other")),
        ("/source/legacy/goggle", json!(6)),
        ("/source/legacy/pet_id", json!(110)),
        ("/source/legacy/flying_pet_id", json!(2)),
        ("/policy/hold_steps", json!(4)),
        ("/teams/ids", json!([2, 1])),
        ("/teams/revision", json!(1)),
        ("/teams/points", json!([9, 8, 6, 5, 4, 3, 2, 1])),
        ("/items/layout", json!(vec![9; 32])),
        ("/contact", json!(1)),
        ("/contact", json!(2)),
        ("/items/revision", json!(2)),
        ("/items/seed", json!(1)),
        ("/items/digest", json!(vec![8; 32])),
    ] {
        let mut rules = serde_json::to_value(&wire.rules)?;
        *rules.pointer_mut(path).unwrap() = value;
        let mut peer = m.clone();
        peer.rules = serde_json::from_value(rules)?;
        assert_ne!(m.rules.digest(), peer.rules.digest(), "{path}");
        let reason = Agreement::from(&peer).check(&m).unwrap_err();
        assert!(reason.contains(&path.replace('/', ".")), "{reason}");
    }
    for field in [
        "teams",
        "items",
        "contact",
        "physics",
        "kart_draft",
        "source",
    ] {
        let mut peer = serde_json::to_value(&wire)?;
        peer["rules"].as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<Agreement>(peer).is_err(),
            "{field}"
        );
    }
    let mut missing = serde_json::to_value(&wire)?;
    missing["rules"]["source"]["legacy"]
        .as_object_mut()
        .unwrap()
        .remove("flying_pet_id");
    assert!(serde_json::from_value::<Agreement>(missing).is_err());
    let mut peer = serde_json::to_value(&wire)?;
    peer["rules"]["items"]["unknown"] = json!(1);
    assert!(serde_json::from_value::<Agreement>(peer).is_err());
    Ok(())
}

#[tokio::test]
async fn quic_reports_rule_mismatch_to_driver_and_spectator() -> Outcome<()> {
    let m = manifest();
    let race = m.roster.race();
    let (ep, cert) = transport::server("127.0.0.1:0".parse()?)?;
    let addr = ep.local_addr()?;
    let mut incoming = transport::listen(ep, race);
    let pin = transport::fingerprint(&cert);
    for (seat, reason) in [
        (0, "rules.items.seed"),
        (1, "rules.items.seed"),
        (0, "rules.physics"),
        (1, "rules.physics"),
    ] {
        let mut ticket = transport::Ticket::new(seat)?;
        let mut peer = m.clone();
        if reason == "rules.physics" {
            peer.rules.physics = 1;
        } else {
            peer.rules.items.as_mut().unwrap().seed = 12;
        }
        let hello = transport::Hello {
            seat,
            token: ticket.initial(),
            render_grid: true,
            predict_grid: false,
            loaded: Agreement::from(&peer),
        };
        let server = async {
            let (hello, pending) = incoming.recv().await.unwrap();
            pending.reject(
                &ticket
                    .admit(&hello, false, true, &m)
                    .unwrap_err()
                    .to_string(),
            );
        };
        let (_, result) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(server, transport::connect(addr, &cert, &pin, race, hello))
        })
        .await?;
        let error = result.err().unwrap().to_string();
        assert!(error.contains(reason), "{error}");
    }
    Ok(())
}

#[test]
fn only_authenticated_peers_get_details_and_rejections_preserve_retries() -> Outcome<()> {
    let m = manifest();
    for seat in [0, 1] {
        let mut ticket = transport::Ticket::new(seat)?;
        let mut hello = transport::Hello {
            seat,
            token: ticket.initial(),
            render_grid: false,
            predict_grid: false,
            loaded: Agreement::from(&m),
        };
        let valid = hello.token;
        hello.token[0] ^= 1;
        for laps in [1, 2] {
            hello.loaded.rules.laps = laps;
            assert_eq!(
                ticket
                    .admit(&hello, false, true, &m)
                    .unwrap_err()
                    .to_string(),
                transport::invalid_invitation()
            );
        }
        hello.token = valid;
        assert!(ticket
            .admit(&hello, false, true, &m)
            .unwrap_err()
            .to_string()
            .contains("rules.laps"));
        hello.loaded = Agreement::from(&m);
        let next = ticket.admit(&hello, false, true, &m)?;
        hello.loaded.rules.laps += 1;
        assert!(ticket
            .admit(&hello, false, true, &m)
            .unwrap_err()
            .to_string()
            .contains("rules.laps"));
        hello.loaded = Agreement::from(&m);
        assert_eq!(ticket.admit(&hello, false, true, &m)?, next);
        assert!(ticket.admit(&hello, false, true, &m).is_err());
    }
    Ok(())
}

#[test]
fn lobby_reports_require_the_remaining_loading_budget() -> Outcome<()> {
    let race = RaceId(7);
    let message = Reliable::Lobby {
        ready: 1,
        total: 2,
        remaining_ms: 9_001,
    };
    assert_eq!(decode::<Reliable>(race, &encode(race, &message)?)?, message);
    let missing = json!([VERSION, 7, {"Lobby": {"ready": 1, "total": 2}}]);
    assert!(decode::<Reliable>(race, &serde_json::to_vec(&missing)?)
        .unwrap_err()
        .contains("remaining_ms"));
    Ok(())
}

#[test]
fn python_round_trips_unsigned_ids_and_rule_vector() -> Outcome<()> {
    let race = RaceId(9_007_199_254_740_993);
    let mut m = manifest();
    let mut entries = m.roster.entries().to_vec();
    entries[0].participant = ParticipantId(u64::MAX);
    m.roster = Roster::new(race, entries)?.with_teams(vec![1, 2])?;
    let packet = encode(race, &Agreement::from(&m))?;
    let script = r#"
import hashlib, json, sys
def encode(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':')).encode()
version, race, agreement = json.loads(sys.argv[1])
assert version == 4 and race == 2**53 + 1
assert agreement['roster'][0][0] == 2**64 - 1
digest = hashlib.sha256(b'openkart.match/1\0' + encode(agreement['rules'])).digest()
assert list(digest) == agreement['rules_digest']
sys.stdout.buffer.write(encode([version, race, agreement]))
"#;
    let out = std::process::Command::new("python3")
        .args(["-c", script, std::str::from_utf8(&packet)?])
        .output()?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, packet);
    decode::<Agreement>(race, &out.stdout)?.check(&m)?;
    assert!(decode::<Agreement>(RaceId(1 << 53), &out.stdout).is_err());
    Ok(())
}
