use super::*;

#[test]
fn m6_event_cursor_across_baseline() -> Outcome<()> {
    let race = RaceId(9);
    let mut cursor = EventCursor::default();
    let base = 23 << 32;
    assert!(cursor.admit(base));
    for (id, event) in [
        (
            base + 1,
            Reliable::Contact {
                id: base + 1,
                slots: [0, 1],
            },
        ),
        (
            base + 2,
            Reliable::Item {
                id: base + 2,
                owner: 0,
                target: 1,
                item: Prize::Rocket,
                outcome: Effect::Hit,
                cast: Some(7 << 32),
            },
        ),
    ] {
        let bytes = encode(race, &event)?;
        assert!(decode::<Reliable>(RaceId(10), &bytes).is_err());
        for first in [true, false] {
            let received = decode::<Reliable>(race, &bytes)?;
            assert_eq!(event, received);
            let (Reliable::Item { id: got, .. } | Reliable::Contact { id: got, .. }) = received
            else {
                unreachable!()
            };
            assert_eq!(got, id);
            assert_eq!(cursor.admit(got), first);
        }
    }
    assert!(!cursor.admit(base));
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn m6_agreement_and_team_journal() -> Outcome<()> {
    let mut p = crate::m3::load()?;
    let race = RaceId(19);
    let mut rules = Rules {
        contact: true,
        teams: Some(vec![1, 2]),
        items: Some(ItemRules {
            seed: 683,
            boxes: vec![[1., 2., 3.]],
        }),
    };
    let mut a = configured(&mut p, 2, race, &rules)?;
    let m = a.manifest().clone();
    assert!(Prediction::new(&mut p, &m, ParticipantId(1)).is_err());
    let wire = Agreement::from(&m);
    decode::<Agreement>(race, &encode(race, &wire)?)?.check(&m)?;
    let mut other = Agreement::from(&m);
    other.dynamic = true;
    assert!(other.check(&m).is_err());
    other.dynamic = false;
    other.teams = Some(vec![2, 1]);
    assert!(other.check(&m).is_err());
    for i in 0..3 {
        match i {
            0 => rules.contact = false,
            1 => {
                rules.contact = true;
                rules.items.as_mut().unwrap().seed += 1;
            }
            _ => {
                let items = rules.items.as_mut().unwrap();
                items.seed -= 1;
                items.boxes[0][0] += 0.01;
            }
        }
        assert!(wire
            .check(configured(&mut p, 2, race, &rules)?.manifest())
            .is_err());
    }
    a.begin_loading(0)?;
    for e in m.roster.entries() {
        a.loaded(0, race, e.participant, &m)?;
    }
    for t in 1..=500 {
        a.advance(race, t, &[])?;
        if a.pending().is_some() {
            break;
        }
    }
    let r = a.pending().unwrap();
    let path = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    let mut wal = wal::Wal::open(&path)?;
    let mut bad = (*r).clone();
    bad.teams[0].points += 1;
    assert!(wal.commit(bad.clone().into()).is_err());
    assert_eq!(std::fs::metadata(&path)?.len(), 0);
    wal.commit(r.clone())?;
    drop(wal);
    let mut recovered = wal::Wal::open(&path)?;
    assert_eq!(
        recovered.receipts().next(),
        Some((race, &Finish::from(r.as_ref())))
    );
    assert!(recovered.commit(bad.into()).is_err());
    drop(recovered);
    let contents = std::fs::read_to_string(&path)?;
    let corrupt = contents.replacen("\"points\":0", "\"points\":1", 1);
    assert_ne!(corrupt, contents);
    std::fs::write(&path, &corrupt)?;
    assert!(wal::Wal::open(&path).is_err());
    assert_eq!(std::fs::read_to_string(&path)?, corrupt);
    std::fs::remove_file(path)?;
    Ok(())
}
