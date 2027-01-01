use super::*;
mod contact_sync;
mod item_modes;

// Start from the wire fixture, stripping optional reasons for requiring a
// world so a static, shared grid without drafting or contact is sufficient.
fn room_manifest(rules: &Rules, count: u8) -> Outcome<Manifest> {
    let mut m = crate::agreement_tests::manifest();
    m.roster = rules.roster(count, m.roster.race())?;
    m.dynamic = false;
    m.rules.peers.clear();
    m.rules.mode = rules.options().mode;
    m.rules.kart_draft = false;
    m.rules.contact = None;
    if let Some(ids) = &rules.teams {
        m.rules.teams.as_mut().unwrap().ids.clone_from(ids);
    } else {
        m.rules.teams = None;
    }
    if rules.items.is_none() {
        m.rules.items = None;
    }
    Ok(m)
}

fn headless_hello(m: &Manifest, seat: u8, ticket: &Ticket) -> Hello {
    Hello {
        seat,
        token: ticket.initial(),
        loaded: Agreement::from(m),
        render_grid: false,
        predict_grid: false,
    }
}

#[test]
fn room_admission_requires_extended_snapshots_for_drivers_and_spectators() -> Outcome<()> {
    for (mode, items, teams) in [
        (RaceMode::SpeedSolo, false, false),
        (RaceMode::SpeedTeam, false, true),
        (RaceMode::ItemSolo, true, false),
        (RaceMode::ItemTeam, true, true),
    ] {
        for count in 2..=8 {
            let rules = Rules {
                teams: teams.then(|| (0..count).map(|i| i % 2 + 1).collect()),
                items: items.then(|| ItemRules {
                    seed: 0,
                    boxes: vec![],
                }),
                ..Rules::default()
            };
            let m = room_manifest(&rules, count)?;
            assert_eq!(m.rules.mode, mode);
            for seat in [0, count] {
                let mut ticket = Ticket::new(seat)?;
                let hello = headless_hello(&m, seat, &ticket);
                ticket.admit(&hello, false, true, &m)?;
                let extended = requires_baselines(&m);
                assert!(extended, "{mode:?} count={count} seat={seat}");
            }
        }
    }
    Ok(())
}

fn headless_links(
    rt: &tokio::runtime::Runtime,
    m: &Manifest,
    seat: u8,
) -> Outcome<(Link, quinn::Endpoint, Link)> {
    let race = m.roster.race();
    let (ep, cert) = transport::server("127.0.0.1:0".parse()?)?;
    let addr = ep.local_addr()?;
    let pin = transport::fingerprint(&cert);
    let mut incoming = transport::listen(ep, race);
    let mut ticket = Ticket::new(seat)?;
    let hello = headless_hello(m, seat, &ticket);
    let server = async {
        let (h, pending) = incoming.recv().await.unwrap();
        let token = ticket.admit(&h, false, true, m).unwrap();
        pending.start(race, Some(token))
    };
    let (host, client) = rt.block_on(tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(server, transport::connect(addr, &cert, &pin, race, hello))
    }))?;
    let (ep, client, _) = client?;
    Ok((host, ep, client))
}

fn headless_snapshot(world: Option<World>) -> NetworkSnapshot {
    NetworkSnapshot {
        frames: vec![],
        world,
        ahead: None,
        owner: 0,
        end: 1,
        cursor: 0,
        cars: vec![Remote([0; 3], [0; 3], 0, false); 2],
        state: State::from(&RolloutFrame::default()),
        held: 0,
        history: vec![],
    }
}

#[test]
fn room_follow_rejects_legacy_snapshots_and_unexpected_messages() -> Outcome<()> {
    let m = room_manifest(&Rules::default(), 2)?;
    let race = m.roster.race();
    let rt = runtime()?;
    let _guard = rt.enter();
    let legacy = headless_snapshot(None);
    for (seat, message, expected) in [
        (0, None, "server does not support ordered race frames"),
        (2, None, "server does not support ordered race frames"),
        (
            0,
            Some(Reliable::Baseline(Box::new(legacy.clone()))),
            "unexpected snapshot mode",
        ),
        (2, Some(Reliable::Saved), "unexpected authority message"),
    ] {
        let (host, _ep, client) = headless_links(&rt, &m, seat)?;
        assert!(host.send(Reliable::Start { first: 1, go: 10 }));
        if let Some(message) = message {
            assert!(host.send(message));
        } else {
            host.datagram(legacy.clone().datagram(race)?);
        }
        // Bound the synchronous follow loop even if it accepts a bad packet.
        let conn = host.conn.clone();
        let timeout = rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(5)).await;
            conn.close(1u32.into(), b"follow timeout");
        });
        let lobby = Lobby {
            count: 2,
            published: None,
        };
        let error = follow(&rt, client, &m.roster, seat, None, lobby).unwrap_err();
        timeout.abort();
        assert_eq!(error.to_string(), expected);
    }
    Ok(())
}

#[test]
fn as04_failed_invite_save_removes_only_its_own_temporary_file() -> Outcome<()> {
    let dir = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    let target = dir.join("1.json");
    let stale = dir.join("1.old.tmp");
    std::fs::create_dir(&dir)?;
    std::fs::create_dir(&target)?;
    std::fs::write(&stale, b"interrupted")?;
    let invite = Invite {
        race: 1,
        count: 2,
        seat: 1,
        cert: vec![],
        token: transport::random()?,
        nicknames: vec![],
        choices: None,
        reconnect: true,
    };
    let error = invite.save(&target).unwrap_err();
    assert!(error.is::<std::io::Error>());
    assert!(target.is_dir());
    assert_eq!(std::fs::read(stale)?, b"interrupted");
    let entries = std::fs::read_dir(&dir)?.count();
    std::fs::remove_dir_all(dir)?;
    assert_eq!(entries, 2);
    Ok(())
}

fn check_headless_receipt(details: usize, perfect: Option<bool>, valid: bool) -> Outcome<()> {
    let m = room_manifest(&Rules::default(), 2)?;
    let rt = runtime()?;
    let _guard = rt.enter();
    let (mut host, _ep, client) = headless_links(&rt, &m, 0)?;
    let snapshot = headless_snapshot(Some(World {
        ranked: vec![],
        teams: None,
        team_nitro_pools: None,
        scores: vec![],
        items: None,
        contacts: vec![],
    }));
    let result = Finish {
        steps: snapshot.end,
        ranked: vec![],
        dnf: vec![1, 2],
        teams: vec![],
        winning_team: None,
        perfect,
        details_by_seat: vec![Default::default(); details],
    };
    assert!(host.send(Reliable::Start { first: 1, go: 1 }));
    assert!(host.send(Reliable::Baseline(Box::new(snapshot))));
    assert!(host.send(Reliable::Result(result.clone())));
    assert!(host.send(Reliable::Receipt(result.clone())));
    // Close the host on acknowledgement, or drain to disconnect on rejection.
    let reply = rt.spawn(async move {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match host.try_poll() {
                    Ok(None) => tokio::time::sleep(Duration::from_millis(2)).await,
                    Ok(Some(message)) => return Some(message),
                    Err(_) => return None,
                }
            }
        })
        .await
    });
    let lobby = Lobby {
        count: 2,
        published: None,
    };
    let outcome = follow(&rt, client, &m.roster, 0, None, lobby);
    let reply = rt.block_on(reply)??;
    if valid {
        outcome?;
        assert_eq!(reply, Some(Reliable::Receipt(result)));
    } else {
        assert_eq!(reply, None);
        assert_eq!(
            outcome.unwrap_err().to_string(),
            "Invalid room result details"
        );
    }
    Ok(())
}

#[test]
fn as04_headless_rejects_partial_details_without_ack() -> Outcome<()> {
    check_headless_receipt(1, None, false)
}

#[test]
fn as04_headless_rejects_perfect_without_winner_without_ack() -> Outcome<()> {
    check_headless_receipt(2, Some(true), false)
}

#[test]
fn as04_headless_acknowledges_empty_and_complete_details() -> Outcome<()> {
    check_headless_receipt(0, None, true)?;
    check_headless_receipt(2, None, true)
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn item_grid_preserves_nonzero_receiver_profiles_on_prepared_drivers() -> Outcome<()> {
    use openkart_race_host::Era;
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    // Exercise the grid boundary with explicit policies. Ordinary room
    // invitations select standard speed and therefore the late profile.
    for team in [false, true] {
        let rules = Rules {
            teams: team.then(|| vec![1, 2]),
            items: Some(ItemRules {
                seed: 1,
                boxes: vec![[1e5; 3]],
            }),
            ..Default::default()
        };
        let load = |kart, era| {
            PreparedRace::load_room_driver(
                &data,
                "village_I01",
                kart,
                "bazzi",
                RaceOptions {
                    era,
                    ..rules.options()
                },
                REGION,
                None,
            )
        };
        let mut primary = load("dragonSaberX", Era::Dual)?;
        let mut peer = load("waveX", Era::Wide)?;
        let mut digests = Vec::new();
        for (driver, profiles) in [(&mut primary, [2., 4.]), (&mut peer, [1., 3.])] {
            let mut session = driver.session()?;
            let words = session
                .engine
                .simulation_read(session.session, 1, 0, 0, 0, 357)?;
            assert!(profiles.contains(&words[356]));
            let before = driver.authority(rules.roster(2, RaceId(42))?, POLICY, LIMITS)?;
            digests.push(before.manifest().vehicle);
        }
        let room = admission::configure_grid(
            &mut primary,
            rules.roster(2, RaceId(42))?,
            &rules,
            std::iter::once(Ok(peer)),
        )?;
        let manifest = room.manifest();
        assert!(manifest.rules.items.is_some());
        assert_eq!(manifest.vehicle, digests[0]);
        assert_eq!(manifest.rules.peers[0].vehicle, digests[1]);
    }
    Ok(())
}

#[test]
#[ignore = "requires P2626 and isolated ghost storage"]
fn item_rooms_bind_the_selected_vehicle_before_enabling_items() -> Outcome<()> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
    let race = RaceId(42);
    let track = "village_I01";
    for team in [false, true] {
        let mut previous = None;
        for karts in [
            ["kart/cotton_9th", "kart_/baramX"],
            ["kart_/baramX", "kart/cotton_9th"],
        ] {
            let rules = Rules {
                riders: Some(
                    karts
                        .map(|kart| Rider {
                            kart: Some(kart.into()),
                            character: Some("dao".into()),
                            ..Default::default()
                        })
                        .to_vec(),
                ),
                teams: team.then(|| vec![1, 2]),
                items: Some(ItemRules {
                    seed: 1,
                    boxes: vec![[1e5; 3]],
                }),
                ..Default::default()
            };
            let (mut driver, mut room) = prepare(&rules, Source::legacy(&data), track, 2, race)?;
            let m = room.manifest().clone();
            assert_eq!(m.rules.mode, RaceMode::grid(true, team));
            assert!(m.rules.items.is_some());
            let hashes = [m.vehicle, m.rules.peers[0].vehicle];
            assert_ne!(hashes[0], hashes[1]);
            if let Some(before) = previous {
                assert_eq!(before, [hashes[1], hashes[0]]);
            }
            previous = Some(hashes);
            let mut session = driver.session()?;
            let words = session
                .engine
                .simulation_read(session.session, 1, 0, 0, 0, 357)?;
            assert_eq!((words[267], words[312]), (2300., 1000.));
            // This pack only admits standard Modern rooms.
            assert_eq!(
                [words[269], words[355], words[356]],
                [f64::from(1.494_f32), 0., 0.]
            );
            eprintln!(
                "{:?} {karts:?} {:?} {hashes:02x?}",
                m.rules.mode,
                [267, 312, 269, 355, 356].map(|i| words[i])
            );
            room.begin_loading(0)?;
            for entry in m.roster.entries() {
                room.loaded(0, race, entry.participant, &m)?;
            }
            let drive = |room: &mut Authority, tick: u32| -> Outcome<_> {
                let batch = m
                    .roster
                    .entries()
                    .iter()
                    .map(|entry| {
                        Controls(u8::from(tick >= 200), vec![]).input(
                            race,
                            entry.participant,
                            tick,
                            u8::from(tick > 200),
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                room.advance(race, u64::from(tick) + 1, &batch)?;
                Ok([0, 1].map(|i| room.frames()[i].velocity.map(f64::to_bits)))
            };
            for tick in 0..210 {
                drive(&mut room, tick)?;
            }
            let saved = room.checkpoint()?;
            let trace = (210..240)
                .map(|tick| drive(&mut room, tick))
                .collect::<Outcome<Vec<_>>>()?;
            room.restore(&saved)?;
            for (tick, expected) in (210..240).zip(trace) {
                assert_eq!(drive(&mut room, tick)?, expected);
            }
            m.validate(room.manifest())?;
        }
    }
    Ok(())
}

#[test]
fn preflight_keeps_peer_slot_and_mode_when_skipping_focus() -> Outcome<()> {
    let rules: Rules = serde_json::from_str(
        r#"{"riders":[{},{"character":"second","balloonId":1},{}],"teams":[1,2,1],"items":{"seed":1}}"#,
    )?;
    let source = Source::Content {
        root: PathBuf::new(),
        kart: "base".into(),
        character: "first".into(),
    };
    let mut peers = rules.other_drivers(&source, "course", 0, false);
    let error = peers.next().unwrap().err().unwrap();
    assert!(error.contains("seat=2 source=default-kart/explicit-character kart=base character=second mode=item-team pack=content track=course"), "{error}");
    assert!(error.contains("Missing equipment catalog"), "{error}");
    assert!(peers.next().is_none());
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_room_short_name_matches_frozen_grid_for_shared_and_peer_seats() -> Outcome<()> {
    use openkart_race_host::{AssetKind, Race, RacePack};

    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
    let track = "village_R01";
    let rider = |kart: &str| Rider {
        kart: Some(kart.into()),
        character: Some("dao".into()),
        ..Default::default()
    };
    let frozen = |kart: &str| -> Result<_, String> {
        let (pack, catalog) =
            RacePack::discover_for_race(&data, REGION, Some([track, kart, "dao"]), &mut |_| {})?;
        let resolved = catalog.resolve(AssetKind::Kart, kart)?;
        if kart == "baramX" {
            assert_eq!(resolved, "kart_/baramX");
        }
        let mut race = Race::load_room_from_pack(
            pack,
            track,
            &resolved,
            "dao",
            Rules::default().options(),
            None,
            &mut |_| {},
        )?;
        race.gameplay_digests()?;
        race.frozen_grid()
    };
    let baram = frozen("baramX")?;
    let mut seats = frozen("kart/cotton_9th")?;
    seats.push(baram.clone())?;
    let shared = Rules::default().with_defaults("baramX", "dao");
    let separate = Rules {
        riders: Some(vec![rider("kart/cotton_9th"), rider("baramX")]),
        ..Default::default()
    };
    let validate =
        |rules: &Rules, grid: openkart_race_host::authority::GridBinding| -> Outcome<_> {
            let (_, room) = prepare(rules, Source::legacy(&data), track, 2, RaceId(42))?;
            Ok(grid.validate(room.manifest()))
        };
    assert_eq!(
        (validate(&shared, baram)?, validate(&separate, seats)?),
        (Ok(()), Ok(()))
    );
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_non_room_loaders_reject_grid_options_with_records_disabled() -> Outcome<()> {
    use openkart_race_host::{Race, RacePack, Records};

    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
    let [track, kart, character] = ["village_R01", "kart/cotton_9th", "dao"];
    let options = RaceOptions {
        mode: RaceMode::SpeedSolo,
        ..RaceOptions::new(LAPS)
    };
    let error = PreparedRace::load(&data, track, kart, character, options.clone(), REGION)
        .err()
        .expect("training must reject P2626 room modes");
    assert!(error.contains("ordinary time attack only"), "{error}");

    let (pack, _) =
        RacePack::discover_for_race(&data, REGION, Some([track, kart, character]), &mut |_| {})?;
    let error = Race::load_from_pack(
        pack.with_records(Records::Disabled),
        track,
        kart,
        character,
        options,
        None,
        None,
        &mut |_| {},
    )
    .err()
    .expect("standalone loading must reject P2626 room modes");
    assert!(error.contains("ordinary time attack only"), "{error}");
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_room_prepares_each_stock_kart_in_all_four_modes() -> Outcome<()> {
    use openkart_race_host::{match_rules::RuleSource, Race, RacePack, SpeedGrade};

    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
    for (kart, id, grade, speed_start_force, boost_times) in [
        ("kart/cotton_9th", 849, 6, 3636.321_f32, (2900., 4300.)),
        ("kart_/baramX", 1202, 7, 3738.788_f32, (2970., 4350.)),
    ] {
        let rider = Rider {
            kart: Some(kart.into()),
            character: Some("dao".into()),
            ..Default::default()
        };
        for (items, team) in [(false, false), (true, false), (false, true), (true, true)] {
            let track = if items { "village_I01" } else { "village_R01" };
            let mode = RaceMode::grid(items, team);
            // Exercise the shared driver loader and the ordered per-seat reader.
            let rules = Rules {
                rider: (!team).then(|| rider.clone()),
                riders: team.then(|| vec![rider.clone(); 2]),
                teams: team.then(|| vec![1, 2]),
                items: items.then(|| ItemRules {
                    seed: 1,
                    boxes: vec![],
                }),
                ..Default::default()
            };
            let (_, room) = prepare(&rules, Source::legacy(&data), track, 2, RaceId(42))
                .map_err(|err| format!("{kart} in {}: {err}", mode.as_str()))?;
            let manifest = &room.manifest().rules;
            assert_eq!(manifest.mode, mode);
            assert_eq!(manifest.speed, SpeedGrade::Standard);
            assert_eq!(manifest.teams.is_some(), team);
            assert_eq!(manifest.items.is_some(), items);
            assert_eq!(manifest.peers.len(), usize::from(team));
            assert_eq!(room.team_nitro_pools().is_some(), team && !items);
            for source in std::iter::once(&manifest.source)
                .chain(manifest.peers.iter().map(|peer| &peer.source))
            {
                assert!(
                    matches!(source, RuleSource::Legacy { kart_id: Some(actual), .. } if *actual == id)
                );
            }

            // The focused driver loads through the same disabled-records entry as run.
            let (mut pack, _) = RacePack::discover_for_race(
                &data,
                REGION,
                Some([track, kart, "dao"]),
                &mut |_| {},
            )?;
            let model = kart.split_once('/').unwrap().1;
            assert_eq!(pack.registered_kart(model)?, Some((id, grade)));
            let race = Race::load_room_from_pack(
                pack,
                track,
                kart,
                "dao",
                rules.options(),
                None,
                &mut |_| {},
            )?;
            assert!(race.recording_disabled_reason().is_some());
            let mut driver = race.into_headless_session()?;
            let words = driver
                .engine
                .simulation_read(driver.session, 1, 0, 0, 0, 313)?;
            let start = if items {
                (2300., 1000.)
            } else {
                (f64::from(speed_start_force), 1500.)
            };
            assert_eq!((words[267], words[312]), start);
            assert_eq!((words[309], words[310]), boost_times);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_time_attack_keeps_each_karts_stock_speed_parameters() -> Outcome<()> {
    use openkart_race_host::SpeedGrade;

    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
    for (kart, standard_force, s2_force) in [
        ("kart/cotton_9th", 3636.321_f32, 3968.4092_f32),
        ("kart_/baramX", 3738.788_f32, 4078.788_f32),
    ] {
        for (speed, forward, start_force) in [
            (SpeedGrade::Standard, 2300., standard_force),
            (SpeedGrade::S2, 2500., s2_force),
        ] {
            let options = RaceOptions {
                speed,
                ..RaceOptions::new(LAPS)
            };
            let mut driver =
                PreparedRace::load(&data, "village_R01", kart, "dao", options, REGION)?
                    .into_headless_session()?;
            let words = driver
                .engine
                .simulation_read(driver.session, 1, 0, 0, 0, 313)?;
            assert_eq!(
                (words[72], words[267], words[312]),
                (forward, f64::from(start_force), 1500.)
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_room_does_not_use_time_attack_speeds_or_wrong_model_owners() {
    use openkart_race_host::SpeedGrade;

    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
    for (kart, speed, reason) in [
        ("kart/cotton_9th", SpeedGrade::S2, "require standard speed"),
        ("kart/baramX", SpeedGrade::Standard, "missing kart asset"),
    ] {
        let options = RaceOptions {
            speed,
            mode: RaceMode::SpeedSolo,
            ..RaceOptions::new(LAPS)
        };
        let error = GridPack::new(&data, REGION, "village_R01", options)
            .driver(kart, "dao", None)
            .err()
            .unwrap();
        assert!(error.contains(reason), "{error}");
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_room_rejects_explicit_builds_before_assembly() {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
    for (kart, id) in [("kart/cotton_9th", 849), ("kart_/baramX", 1202)] {
        for (items, team) in [(false, false), (true, false), (false, true), (true, true)] {
            let track = if items { "village_I01" } else { "village_R01" };
            let options = RaceOptions {
                mode: RaceMode::grid(items, team),
                ..RaceOptions::new(LAPS)
            };
            let error = GridPack::new(&data, REGION, track, options)
                .driver(
                    kart,
                    "dao",
                    Some(RaceEquipmentSelection {
                        kart_item_id: Some(id),
                        factory_abilities: Some(vec![101]),
                        ..Default::default()
                    }),
                )
                .err()
                .unwrap();
            assert!(
                error.contains("P2626 rooms require stock vehicles"),
                "{error}"
            );
        }
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_room_preflight_rejects_item_courses_without_boxes() {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
    let rules = Rules {
        items: Some(ItemRules {
            seed: 1,
            boxes: vec![],
        }),
        ..Rules::default()
    }
    .with_defaults("kart/cotton_9th", "dao");
    let error = preflight(&rules, Source::legacy(data), "village_R01", 2, RaceId(42))
        .err()
        .unwrap()
        .to_string();
    assert!(
        error.contains("item-solo") && error.contains("village_R01"),
        "{error}"
    );
    assert!(error.contains("item boxes"), "{error}");
}

#[test]
fn reload_is_bounded_and_rearms_only_after_input() {
    let mut seat = Reload::default();
    let grace = LIMITS.grace_steps;
    let until = LIMITS.reconnect_steps();
    assert!(!seat.active(0, grace.into(), false));
    assert!(seat.request(0, 0));
    assert!(!seat.active(grace - 1, (grace - 1).into(), false));
    assert!(seat.active(grace, grace.into(), false));
    // The original link recovers briefly, then goes quiet near expiry.
    assert!(!seat.active(until - 101, 0, true));
    assert!(seat.request(until - 1, 99));
    assert!(!seat.request(until, 100));
    assert!(!seat.request(until + 1, 101));
    let last = until + grace - 100;
    let mut abandoned = seat;
    assert!(!abandoned.active(last, grace.into(), false));
    seat.on_admission();
    assert!(!seat.request(last, grace.into()));
    assert!(!seat.active(last, grace.into(), true));
    assert!(seat.request(last + 1, 0));
    assert!(seat.active(last + 1 + grace, grace.into(), false));
}

#[test]
fn admission_does_not_renew_the_reconnect_window() {
    let mut seat = Reload::default();
    let until = LIMITS.reconnect_steps();
    seat.on_admission();
    assert!(seat.request(0, 0));
    assert!(!seat.active(1, 0, true)); // Original link still driving.
    seat.on_admission();
    assert!(seat.request(until - 1, 0));
    assert!(!seat.request(until, 0));

    let mut resumed = Reload::default();
    assert!(resumed.request(0, 0));
    resumed.on_admission();
    assert!(!resumed.active(1, 0, true)); // New link actually drove.
    assert!(resumed.request(2, 0));
    assert!(resumed.request(until, 0));
}

#[test]
fn late_preparation_cannot_acknowledge_an_exhausted_missing_input_budget() {
    let mut seat = Reload::default();
    let cap = LIMITS.reconnect_steps();
    assert!(seat.request(100, 100));
    assert!(seat.request(cap - 1, (cap - 1).into()));
    assert!(seat.active(cap - 1, (cap - 1).into(), false));
    assert!(!seat.request(cap, cap.into()));
    assert!(!seat.active(cap, cap.into(), false));
}

// Keep the authority at one step while the real client and server exchange
// the hello. A transport timeout must never count as a DNF response.
pub(super) async fn reconnect_at_step(
    a: &mut Authority,
    seats: &[Seat],
    seat: u8,
) -> Outcome<Option<NetworkSnapshot>> {
    let race = a.manifest().roster.race();
    let driver = seat.checked_sub(1).map(usize::from);
    let retired = match driver {
        Some(i) => a.is_dnf(seats[i].id)?,
        None => false,
    };
    let (ep, cert) = transport::server("127.0.0.1:0".parse()?)?;
    let addr = ep.local_addr()?;
    let pin = transport::fingerprint(&cert);
    let mut incoming = transport::listen(ep, race);
    let mut ticket = Ticket::new(seat)?;
    let token = ticket.rotate(seat, &ticket.initial(), false)?;
    ticket.saved();
    for old in [true, false] {
        let mut peer = a.manifest().clone();
        if old {
            let Some(items) = &mut peer.rules.items else {
                continue;
            };
            assert_eq!(
                items.revision,
                openkart_race_host::match_rules::ITEM_REVISION
            );
            items.revision = 50;
        }
        let hello = Hello {
            seat,
            token,
            loaded: Agreement::from(&peer),
            render_grid: true,
            predict_grid: false,
        };
        let server = async {
            let (h, pending) = incoming.recv().await.unwrap();
            match ticket.admit(&h, retired, true, a.manifest()) {
                Ok(next) => Some(pending.start(race, Some(next))),
                Err(reason) => {
                    pending.reject(&reason.to_string());
                    None
                }
            }
        };
        let (host, client) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(server, transport::connect(addr, &cert, &pin, race, hello))
        })
        .await?;
        if retired || old {
            let expected = if retired {
                "Room rejected: Driver marked DNF, reconnect window closed"
            } else {
                "Room rejected: Incompatible rules.items.revision"
            };
            assert_eq!(client.err().unwrap().to_string(), expected);
            assert!(host.is_none());
            assert_eq!(ticket.initial(), token);
            continue;
        }
        let (_endpoint, mut client, next) = client?;
        assert_ne!(token, next);
        let host = host.unwrap();
        baseline(&host, a, seats, driver, 0, true)?;
        let message = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(message) = client.poll() {
                    return message;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await?;
        let Reliable::Baseline(snap) = message else {
            panic!("missing reconnect baseline")
        };
        return Ok(Some(*snap));
    }
    Ok(None)
}

#[test]
#[ignore = "P3563 and QUIC loopback"]
fn m5_spectator_cannot_drive() -> Outcome<()> {
    spectator_room().map(drop)
}

#[test]
#[ignore = "P3563"]
fn spectator_never_inherits_a_driver_input_stream() -> Outcome<()> {
    let race = RaceId(42);
    let a = build(&mut crate::m3::load()?, 2, race)?;
    let mut seats = (1..=2)
        .map(|i| Seat::new(&a.manifest().roster, ParticipantId(i), POLICY))
        .collect::<Result<Vec<_>, _>>()?;
    seats[0].held = 1;
    seats[0].ack = 42;
    seats[0].tape.push(Some(Controls(1, vec![1])));
    let update = Broadcast::new(&a, &seats, 0, World::capture(&a));
    for full in [false, true] {
        let own = update.snapshot(&a, Some(0), full, false);
        assert_eq!((own.owner, own.held, own.cars[0].2), (1, 1, 42));
        assert_eq!(own.history, seats[0].tape);
        for render in [false, true] {
            let snapshot = update.snapshot(&a, None, full, render);
            let public: NetworkSnapshot = decode(race, &encode(race, &snapshot)?)?;
            assert_eq!((public.owner, public.held, public.cars[0].2), (0, 0, 0));
            assert!(public.history.is_empty() && public.ahead.is_none());
        }
    }
    Ok(())
}

pub(super) fn spectator_room() -> Outcome<(u64, usize)> {
    let data = std::env::var("OPENKART_TEST_P3563_DATA")?;
    let dir = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    let path = dir.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let source = Source::legacy(&data);
    let server = std::thread::spawn(move || {
        serve(
            &Rules::default(),
            "127.0.0.1:0",
            2,
            "village_R01",
            Source::legacy(&data),
            path.to_str().unwrap(),
            &|addr| tx.send(addr).unwrap(),
        )
    });
    let addr = rx.recv_timeout(Duration::from_secs(60))?;
    let rt = runtime()?;
    let watch = Invite::load(&dir.join("watch.json"))?;
    let race = RaceId(watch.race);
    let (_, a) = prepare(&Rules::default(), source, "village_R01", watch.count, race)?;
    let mut peers = vec![];
    for name in ["1", "2", "watch"] {
        let inv = Invite::load(&dir.join(format!("{name}.json")))?;
        assert_eq!(inv.race, race.0);
        let h = Hello {
            predict_grid: false,
            render_grid: false,
            seat: inv.seat,
            token: inv.token,
            loaded: Agreement::from(a.manifest()),
        };
        peers.push(rt.block_on(transport::connect(
            addr,
            &inv.cert,
            &transport::fingerprint(&inv.cert),
            race,
            h,
        ))?);
    }
    let mut baseline = false;
    let mut attempted = false;
    let mut inspect = |i: usize, link: &Link, s: &NetworkSnapshot| -> Outcome<()> {
        assert!(s.world.is_some());
        assert_eq!(s.cars.len(), 2);
        assert!(s.cars.iter().all(|c| c.2 == 0));
        if i == 2 {
            assert_eq!((s.owner, s.held), (0, 0));
            assert!(s.history.is_empty() && s.ahead.is_none());
            if baseline {
                let t = s.end + 5;
                link.datagram(encode(
                    race,
                    &Inputs {
                        participant: 1,
                        rows: vec![(t, u64::from(t) + 1, Controls::default())],
                    },
                )?);
                attempted = true;
            }
            baseline = true;
        }
        Ok(())
    };
    let mut results = vec![None; 3];
    let until = Instant::now() + Duration::from_secs(20);
    while results.iter().any(Option::is_none) {
        assert!(Instant::now() < until);
        for (i, (_, link, _)) in peers.iter_mut().enumerate() {
            while let Some(m) = link.poll() {
                match m {
                    Reliable::Baseline(s) => inspect(i, link, &s)?,
                    Reliable::Result(r) => results[i] = Some(r),
                    _ => (),
                }
            }
            assert!(link.packet().is_none(), "unexpected server datagram");
        }
        sleep(Duration::from_millis(2));
    }
    assert!(attempted);
    assert!(results.iter().all(|r| r == &results[0]));
    assert_eq!(results[0].as_ref().unwrap().dnf, [1, 2]);
    for (_, link, _) in &peers {
        assert!(link.send(Reliable::Receipt(results[0].clone().unwrap())));
    }
    server.join().unwrap()?;
    let queued = peers
        .iter()
        .map(|(_, link, _)| link.queued())
        .sum::<usize>();
    assert_eq!(queued, 0);
    drop(peers);
    let wal = wal::Wal::open(&dir.join("results.wal"))?;
    assert_eq!(
        wal.receipts().collect::<Vec<_>>(),
        [(race, results[0].as_ref().unwrap())]
    );
    drop(wal);
    std::fs::remove_dir_all(dir)?;
    Ok((race.0, queued))
}

#[test]
fn room_files_explain_failed_reads_and_preserve_existing_directories() -> Outcome<()> {
    let dir = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    let path = dir.to_str().unwrap();
    create_invitation_directory(path)?;
    let invite = dir.join("driver 2.json");
    let rules = dir.join("room settings.json");
    let message = Invite::load(&invite).err().unwrap();
    assert!(message.contains("--invite") && message.contains("driver 2.json"));
    let message = Rules::load(Some(&rules)).err().unwrap();
    assert!(message.contains("--rules") && message.contains("room settings.json"));
    std::fs::write(&invite, br#"{"seat":"private-value"}"#)?;
    let message = Invite::load(&invite).err().unwrap();
    assert!(!message.contains("private-value") && message.contains("driver 2.json"));
    let message = create_invitation_directory(path).unwrap_err().to_string();
    assert!(message.contains("new path") && message.contains(path));
    assert_eq!(std::fs::read(&invite)?, br#"{"seat":"private-value"}"#);
    std::fs::remove_file(invite)?;
    std::fs::remove_dir(dir)?;
    Ok(())
}

#[test]
fn invitation_paths_handle_terminal_paste_without_shell_expansion() -> Outcome<()> {
    let home = std::env::home_dir().unwrap();
    for path in ["~/tmp_kart2", r"\~/tmp_kart2"] {
        assert_eq!(Path::new(&expand_home(path)?), home.join("tmp_kart2"));
    }
    for path in ["~other/example", "./~/literal", r"my\folder", "$HOME/room"] {
        assert_eq!(expand_home(path)?, path);
    }
    let auto = new_invitation_path()?;
    assert!(Path::new(&auto).starts_with(home.join(".openkart/rooms")));
    assert_ne!(auto, new_invitation_path()?);
    Ok(())
}

#[test]
fn create_private_parents_but_never_reuse_a_room() -> Outcome<()> {
    let root = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    let room = root.join("my rooms").join("round-1");
    let path = room.to_str().unwrap();
    create_invitation_directory(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for dir in [&root, room.parent().unwrap(), &room] {
            assert_eq!(dir.metadata()?.permissions().mode() & 0o077, 0);
        }
    }
    std::fs::write(room.join("race.okr"), b"prior race")?;
    assert!(create_invitation_directory(path).is_err());
    assert_eq!(std::fs::read(room.join("race.okr"))?, b"prior race");
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn placed_item_speed_rooms_reach_racing() -> Outcome<()> {
    let p3563 = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for track in [
        "tomb_I09",
        "brodi_I02",
        "factory_I01",
        "factory_I04",
        "factory_I05",
        "ice_S02",
        "abyss_I02",
        "desert_I08",
        "gold_I06",
        "factory_D01",
        "factory_I02",
        "factory_I03",
        "ice_I10",
        "pirate_I05",
        "factory_I01:track_rvs",
        "factory_I02:track_rvs",
        "factory_I03:track_rvs",
        "factory_I04:track_crz",
    ] {
        check_placed_item_room(&Rules::default(), &p3563, track)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires P872 and isolated ghost storage"]
fn early_placed_item_speed_rooms_reach_racing() -> Outcome<()> {
    let p872 = std::env::var_os("OPENKART_TEST_P872_DATA").unwrap();
    let rules = Rules::default().with_defaults("practiceR4", "bazzi");
    for track in [
        "desert_I08",
        "factory_A04",
        "factory_A04:track_rvs_d",
        "factory_C001",
        "factory_I01",
        "factory_I01:track_rvs",
        "factory_I02",
        "factory_I02:track_rvs",
        "factory_I03",
        "factory_I03:track_rvs",
        "factory_I04",
        "factory_I04:track_rvs",
        "factory_I05",
        "gold_I06",
        "pirate_I05",
    ] {
        check_placed_item_room(&rules, &p872, track)?;
    }
    Ok(())
}

fn check_placed_item_room(rules: &Rules, data: &std::ffi::OsStr, track: &str) -> Outcome<()> {
    let race = RaceId(42);
    let (_, mut room) = preflight(rules, Source::legacy(data), track, 2, race)?;
    let manifest = room.manifest().clone();
    assert_eq!(manifest.rules.mode, RaceMode::SpeedSolo);
    assert_eq!(manifest.track, track);
    record::start_loaded(&mut room, &manifest)?;
    let Phase::Countdown { go } = room.phase() else {
        panic!("expected countdown")
    };
    for now in 1..=go + 1 {
        room.advance(race, now, &[])?;
    }
    assert_eq!(room.phase(), Phase::Racing);
    assert!(room.frames().iter().all(|f| f.phase == 2));
    Ok(())
}
