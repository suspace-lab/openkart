use super::*;
use openkart_race_host::authority::Limits;
use serde_json::json;
use transport::Outcome;

pub(super) fn manifest() -> Manifest {
    // Intentionally use different JSON key order than the canonical encoding.
    let rules = serde_json::from_value(json!({
        "items": {"revision":3,"seed":0,"digest":vec![7;32]},
        "contact":2,"teams":{"ids":[1,2],"revision":1},
        "policy":{"hold_steps":3,"ahead":20},"laps":1,"countdown_ms":3000,"tick_ms":16,
        "source":{"legacy":{"balloon":"blue","head_band":null,"goggle":5,
            "character_id":4,"kart_id":3,"character":"driver"}},
        "kart":"kart","era":"modern","speed":"standard","mode":"time-attack","physics":1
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
            178, 12, 130, 208, 198, 171, 1, 99, 88, 156, 155, 186, 96, 251, 220, 61, 28, 103, 86,
            163, 67, 36, 214, 119, 40, 161, 113, 40, 254, 161, 240, 25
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
        ("/physics", json!(2)),
        ("/mode", json!("infinite-boost")),
        ("/speed", json!("s1")),
        ("/era", json!("classic")),
        ("/laps", json!(2)),
        ("/countdown_ms", json!(1)),
        ("/tick_ms", json!(17)),
        ("/kart", json!("other")),
        ("/source/legacy/goggle", json!(6)),
        ("/policy/hold_steps", json!(4)),
        ("/teams/ids", json!([2, 1])),
        ("/teams/revision", json!(2)),
        ("/contact", json!(1)),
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
    for field in ["teams", "items", "contact", "physics", "source"] {
        let mut peer = serde_json::to_value(&wire)?;
        peer["rules"].as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<Agreement>(peer).is_err(),
            "{field}"
        );
    }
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
    for seat in [0, 1] {
        let mut peer = m.clone();
        peer.rules.items.as_mut().unwrap().seed = 12;
        let hello = transport::Hello {
            seat,
            token: [0; 32],
            render_grid: true,
            predict_grid: false,
            loaded: Agreement::from(&peer),
        };
        let server = async {
            let (hello, pending) = incoming.recv().await.unwrap();
            pending.reject(&hello.loaded.check(&m).unwrap_err());
        };
        let (_, result) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(server, transport::connect(addr, &cert, &pin, race, hello))
        })
        .await?;
        let error = result.err().unwrap().to_string();
        assert!(error.contains("rules.items.seed"), "{error}");
    }
    Ok(())
}
