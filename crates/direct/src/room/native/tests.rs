use super::*;

#[test]
fn result_awards_follow_rank_but_guilds_stay_with_the_original_seat() -> Outcome<()> {
    let rules: Rules = serde_json::from_str(
        r#"{"riders":[{"guild":" A "},{},{"guild":"B"}],"awards":[{"rp":0,"lucci":21},{"rp":4}]}"#,
    )?;
    rules.validate_grid(3)?;
    let winner = Event {
        id: 1,
        step: 1,
        slot: 2,
        gate: 0,
        lap: 1,
        time_ms: 2.,
        rank: 1,
    };
    let order = [
        winner,
        Event {
            slot: 1,
            rank: 2,
            ..winner
        },
    ];
    let rows = rules.result_details(3, &order);
    assert_eq!(rows[0].guild.as_deref(), Some("A"));
    assert_eq!(rows[0].rp, None);
    assert_eq!(rows[1].rp, Some(4));
    assert_eq!(rows[1].lucci, None);
    assert_eq!(rows[2].guild.as_deref(), Some("B"));
    assert_eq!((rows[2].rp, rows[2].lucci), (Some(0), Some(21)));
    assert!(Rules::default().result_details(3, &order).is_empty());
    assert!(rules.validate_grid(4).is_err());
    Ok(())
}

#[test]
fn seat_profiles_only_supply_invitation_names() -> Outcome<()> {
    let root = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    std::fs::create_dir(&root)?;
    let _scratch = Scratch(root.clone());
    let path = root.join("private.json");
    let file = path.to_str().unwrap();
    std::fs::write(
        &path,
        r#"{"format":"openkart.profile/1","nickname":"  星星  ","kart":"privateKart","equipment":{"goggleId":123}}"#,
    )?;
    let mut rules: Rules =
        serde_json::from_str(r#"{"riders":[{"nickname":"Host"},{"nickname":" "},{}]}"#)?;
    let public = serde_json::to_value(&rules)?;
    let flags = [
        "--seat-profile",
        "2",
        file,
        "--seat-profile",
        "1",
        file,
        "--rounds",
        "2",
    ]
    .map(String::from);
    let load = |rules: &mut Rules| rules.load_seat_profiles(&mut &flags[..3]);
    let mut args = flags.as_slice();
    rules.load_seat_profiles(&mut args)?;
    assert_eq!(args, ["--rounds", "2"]);
    assert_eq!(rules.nicknames(3)?, ["Host", "星星", "Player 3"]);
    assert_eq!(serde_json::to_value(&rules)?, public);
    assert!(serde_json::from_str::<Rules>(r#"{"profile_names":["injected"]}"#).is_err());
    assert!(serde_json::from_str::<Rules>(r#"{"rider":{"profile":"private.json"}}"#).is_err());

    let mut shared = Rules::default();
    load(&mut shared)?;
    assert_eq!(shared.selection_slots(None).count(), 1);
    assert_eq!(shared.nicknames(2)?, ["Player 1", "星星"]);
    assert!(load(&mut shared).is_err());
    for seat in ["0", "9", "x"] {
        let flags = ["--seat-profile", seat, file].map(String::from);
        assert!(Rules::default()
            .load_seat_profiles(&mut flags.as_slice())
            .is_err());
    }
    let outside = ["--seat-profile", "3", file].map(String::from);
    let mut small = Rules::default();
    small.load_seat_profiles(&mut outside.as_slice())?;
    assert!(small.nicknames(2).is_err());
    for raw in [
        r#"{"format":"openkart.profile/1"}"#,
        r#"{"format":"openkart.profile/1","nickname":"  "}"#,
    ] {
        std::fs::write(&path, raw)?;
        let mut blank = Rules::default();
        load(&mut blank)?;
        assert_eq!(blank.nicknames(2)?, ["Player 1", "Player 2"]);
    }
    for raw in [
        r#"{"format":"other"}"#,
        r#"{"nickname":"secret"}"#,
        r#"{"format":"openkart.profile/1","nickname":12}"#,
    ] {
        std::fs::write(&path, raw)?;
        assert!(load(&mut Rules::default()).is_err());
    }
    std::fs::remove_file(&path)?;
    assert_eq!(rules.nicknames(3)?, ["Host", "星星", "Player 3"]);
    Ok(())
}

#[test]
fn host_invitation_names_follow_grid_order_for_drivers_and_spectators() -> Outcome<()> {
    let shared: Rules = serde_json::from_str(r#"{"rider":{"nickname":"  阿卡  "}}"#)?;
    assert_eq!(shared.nicknames(2)?, ["阿卡", "阿卡"]);
    let hosted: Rules =
        serde_json::from_str(r#"{"riders":[{"nickname":"  北边  "},{},{"nickname":" "}]}"#)?;
    let names = hosted.nicknames(3)?;
    assert_eq!(names, ["北边", "Player 2", "Player 3"]);
    assert_eq!(
        Rules::default().nicknames(3)?,
        ["Player 1", "Player 2", "Player 3"]
    );
    assert!(hosted.nicknames(2).is_err());
    assert!(hosted.nicknames(9).is_err());
    let bad: Rules = serde_json::from_str(r#"{"rider":{"nickname":"ab\ncd"}}"#)?;
    assert!(bad.nicknames(3).is_err());

    let root = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    std::fs::create_dir(&root)?;
    let _scratch = Scratch(root.clone());
    let path = root.join("invite.json");
    let client_override: Rules = serde_json::from_str(r#"{"rider":{"nickname":"local"}}"#)?;
    let mut invite = Invite {
        race: 34,
        count: 3,
        seat: 3,
        cert: vec![1],
        token: [1; 32],
        nicknames: names.clone(),
        reconnect: false,
    };
    for (seat, reconnect) in [(3, false), (3, true), (0, false)] {
        invite.seat = seat;
        invite.reconnect = reconnect;
        invite.save(&path)?;
        let client = NativeClient::with_source(
            "127.0.0.1:0",
            "unused",
            Source::legacy("unused"),
            &path,
            &transport::fingerprint(&invite.cert),
            client_override.clone(),
        )?;
        assert_eq!(client.nicknames(), names);
        assert_eq!(client.seat(), seat);
        assert_eq!(client.reconnecting(), reconnect);
    }
    invite.nicknames.pop();
    invite.save(&path)?;
    assert!(Invite::load(&path).is_err());
    Ok(())
}

#[test]
fn finish_count_follows_accepted_steps_until_the_room_deadline() {
    assert_eq!(finish_count_ms(20, 20), None);
    assert_eq!(finish_count_ms(21, 20), Some(0));
    assert_eq!(finish_count_ms(83, 20), Some(992));
    assert_eq!(finish_count_ms(84, 20), Some(1008));
    assert_eq!(finish_count_ms(620, 20), Some(9584));
    assert_eq!(finish_count_ms(621, 20), None);
    assert_eq!(finish_count_ms(0, u32::MAX), None);
}

#[test]
fn shared_rider_defaults_and_recording_round_trip() -> Outcome<()> {
    for spec in ["{}", r#"{"rider":{}}"#, r#"{"rider":{"balloonId":1}}"#] {
        let rules: Rules = serde_json::from_str(spec)?;
        assert_eq!((rules.kart(), rules.character()), (KART, CHARACTER));
        for focus in [0, 1, 7] {
            assert!(rules
                .other_drivers(&Source::legacy("unused"), "course", focus, true)
                .next()
                .is_none());
        }
    }
    let rules: Rules = serde_json::from_str(
        r#"{"rider":{"kart":"waveX","character":"brodi","headBandId":55,"balloonId":1}}"#,
    )?;
    let restored: Rules = serde_json::from_slice(&serde_json::to_vec(&rules)?)?;
    assert_eq!((restored.kart(), restored.character()), ("waveX", "brodi"));
    let equipment = restored.equipment().unwrap();
    let goggles: Rules = serde_json::from_str(r#"{"rider":{"goggleId":251}}"#)?;
    let restored: Rules = serde_json::from_slice(&serde_json::to_vec(&goggles)?)?;
    assert_eq!(
        restored.equipment().unwrap().goggle_id,
        Some(EquipmentItem::Id(251))
    );
    let pet: Rules = serde_json::from_str(r#"{"rider":{"petId":87}}"#)?;
    let restored: Rules = serde_json::from_slice(&serde_json::to_vec(&pet)?)?;
    assert_eq!(
        restored.equipment().unwrap().pet_id,
        Some(EquipmentItem::Id(87))
    );
    let flight: Rules = serde_json::from_str(r#"{"rider":{"flyingPetId":1}}"#)?;
    let restored: Rules = serde_json::from_slice(&serde_json::to_vec(&flight)?)?;
    assert_eq!(
        restored.equipment().unwrap().flying_pet_id,
        Some(EquipmentItem::Id(1))
    );
    assert!(restored.equipment().unwrap().pet_id.is_none());
    for spec in [
        r#"{"rider":{"flyingPetId":65536}}"#,
        r#"{"rider":{"flyingPetId":-1}}"#,
        r#"{"rider":{"flyingPetId":"file"}}"#,
        r#"{"rider":{"flyingPetStats":{"mass":42}}}"#,
        r#"{"rider":{"petId":65536}}"#,
        r#"{"rider":{"petId":"file"}}"#,
        r#"{"rider":{"kartItemId":19}}"#,
    ] {
        assert!(serde_json::from_str::<Rules>(spec).is_err());
    }
    assert_eq!(equipment.head_band_id, Some(EquipmentItem::Id(55)));
    assert_eq!(equipment.balloon_id, Some(EquipmentItem::Id(1)));
    assert!(serde_json::from_str::<Rules>(r#"{"rider":{"profile":"player.json"}}"#).is_err());
    assert!(serde_json::from_str::<Rules>(r#"{"rider":{"headBandId":65536}}"#).is_err());
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn shared_rider_changes_authoritative_pickup_and_admission() -> Outcome<()> {
    let data = std::env::var("OPENKART_TEST_P3563_DATA")?;
    let race = RaceId(39);
    let start = |rules: &Rules| {
        prepare(rules, Source::legacy(&data), "desert_I01", 2, race).map(|(_, grid)| grid)
    };
    let mut custom: Rules = serde_json::from_str(
        r#"{"rider":{"kart":"waveX","character":"brodi","headBandId":55,"balloonId":1}}"#,
    )?;
    // Use the same item layout from admission, including for the stock car.
    let items = ItemRules {
        seed: 938,
        boxes: vec![[537.298, 30.199, -638.592]],
    };
    custom.items = Some(items.clone());
    let mut grid = start(&custom)?;
    let mut stock = start(&Rules {
        items: Some(items),
        ..Default::default()
    })?;
    let agreement = Agreement::from(grid.manifest());
    assert!(agreement.check(stock.manifest()).is_err());
    custom.rider.as_mut().unwrap().goggle_id = Some(251);
    assert!(agreement.check(start(&custom)?.manifest()).is_err());
    custom.rider.as_mut().unwrap().goggle_id = None;
    custom.rider.as_mut().unwrap().balloon_id = None;
    assert!(agreement.check(start(&custom)?.manifest()).is_err());
    // The same first draw under the second grid slot exercises CN kart 1184's
    // guaranteed waterBomb -> snowBomb conversion, without client cosmetics.
    for (g, expected) in [(&mut stock, Prize::WaterBomb), (&mut grid, Prize::SnowBomb)] {
        assert_eq!(g.manifest().rules.mode, RaceMode::ItemSolo);
        let m = g.manifest().clone();
        g.begin_loading(0)?;
        for car in m.roster.entries() {
            g.loaded(0, race, car.participant, &m)?;
        }
        for t in 1..=220 {
            g.advance(race, t, &[])?;
        }
        assert_eq!(g.items().unwrap().cars[1].slot, Some(expected));
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_pet_agrees_across_peers_and_rejects_other_loadouts() -> Outcome<()> {
    let data = std::env::var("OPENKART_TEST_P3563_DATA")?;
    let start = |rules: &Rules| {
        prepare(rules, Source::legacy(&data), "desert_I01", 2, RaceId(42)).map(|(_, grid)| grid)
    };
    let rules: Rules = serde_json::from_str(r#"{"items":{"seed":938},"rider":{"petId":87}}"#)?;
    let host = start(&rules)?;
    let peer = start(&serde_json::from_slice(&serde_json::to_vec(&rules)?)?)?;
    let agreement = Agreement::from(host.manifest());
    agreement.check(peer.manifest())?;
    for id in [None, Some(110)] {
        let mut different = rules.clone();
        different.rider.as_mut().unwrap().pet_id = id;
        assert!(agreement.check(start(&different)?.manifest()).is_err());
    }
    // The rider selection must also agree before any item digest exists.
    let mut plain = rules.clone();
    plain.items = None;
    let selected = Agreement::from(start(&plain)?.manifest());
    plain.rider.as_mut().unwrap().pet_id = Some(110);
    assert!(selected.check(start(&plain)?.manifest()).is_err());
    let mut invalid = rules;
    invalid.rider.as_mut().unwrap().pet_id = Some(u16::MAX);
    assert!(start(&invalid).is_err());
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn flying_pet_identity_and_applied_stats_reach_room_admission() -> Outcome<()> {
    let data = std::env::var("OPENKART_TEST_P3563_DATA")?;
    let start = |rules: &Rules| {
        prepare(rules, Source::legacy(&data), "desert_I01", 2, RaceId(42)).map(|(_, grid)| grid)
    };
    let mut rules: Rules =
        serde_json::from_str(r#"{"items":{"seed":938},"rider":{"petId":87,"flyingPetId":1}}"#)?;
    let host = start(&rules)?;
    let agreement = Agreement::from(host.manifest());
    agreement.check(start(&serde_json::from_slice(&serde_json::to_vec(&rules)?)?)?.manifest())?;
    let mut wrong_vehicle = host.manifest().clone();
    wrong_vehicle.vehicle[0] ^= 1;
    assert!(agreement.check(&wrong_vehicle).is_err());
    let legacy = &serde_json::to_value(&host.manifest().rules)?["source"]["legacy"];
    assert_eq!(legacy["pet_id"], 87);
    assert_eq!(legacy["flying_pet_id"], 1);
    rules.rider.as_mut().unwrap().flying_pet_id = None;
    let plain = start(&rules)?;
    assert_ne!(host.manifest().vehicle, plain.manifest().vehicle);
    assert!(agreement.check(plain.manifest()).is_err());
    rules.rider.as_mut().unwrap().flying_pet_id = Some(2);
    assert!(agreement.check(start(&rules)?.manifest()).is_err());
    rules.rider.as_mut().unwrap().flying_pet_id = Some(u16::MAX);
    assert!(start(&rules).is_err());
    Ok(())
}

#[test]
fn omitted_box_list_uses_course_markers_and_keeps_item_play_enabled() -> Outcome<()> {
    for spec in [
        r#"{"items":{"seed":8}}"#,
        r#"{"items":{"seed":8,"boxes":[]}}"#,
    ] {
        let rules: Rules = serde_json::from_str(spec)?;
        assert!(rules.items.unwrap().boxes.is_empty());
    }
    assert!(serde_json::from_str::<Rules>("{}")?.items.is_none());
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn item_room_transfers_authoritative_view_with_track_markers() -> Outcome<()> {
    let race = RaceId(38);
    let rules: Rules = serde_json::from_str(r#"{"items":{"seed":1}}"#)?;
    let (_p, mut grid) = prepare(
        &rules,
        Source::legacy(std::env::var("OPENKART_TEST_P3563_DATA")?),
        "desert_I01",
        2,
        race,
    )?;
    let m = grid.manifest().clone();
    assert!(requires_baselines(&m));
    assert_eq!(
        m.rules.items.as_ref().unwrap().revision,
        openkart_race_host::match_rules::ITEM_REVISION
    );
    let count = grid.items().unwrap().ready.len();
    assert!(count > 0);
    let mut wire = serde_json::to_value(Agreement::from(&m))?;
    wire["rules"].as_object_mut().unwrap().remove("items");
    assert!(serde_json::from_value::<Agreement>(wire).is_err());
    let mut old = Agreement::from(&m);
    old.rules.items.as_mut().unwrap().revision -= 1;
    assert!(old.check(&m).unwrap_err().contains("items.revision"));
    grid.begin_loading(0)?;
    let mut seats = vec![];
    for car in m.roster.entries() {
        grid.loaded(0, race, car.participant, &m)?;
        seats.push(Seat::new(&m.roster, car.participant, POLICY)?);
    }
    grid.advance(race, 1, &[])?;
    let mut baseline = NetworkSnapshot::capture(&grid, &seats, 1, 0, true);
    baseline.frames = grid.frames().to_vec();
    let bytes = encode(race, &Reliable::Baseline(Box::new(baseline)))?;
    let Reliable::Baseline(mut snap) = decode::<Reliable>(race, &bytes)? else {
        panic!("expected item world");
    };
    let (tx, rx) = watch::channel(None);
    let mut sink = FrameSink::new(tx, 2, Some(count), None);
    sink.baseline(&snap, 2)?;
    sink.flush()?;
    let published = rx.borrow();
    let frame = published.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(
        frame.status.item_view,
        Some(grid.items().unwrap().presentation())
    );
    drop(published);
    snap.world
        .as_mut()
        .unwrap()
        .items
        .as_mut()
        .unwrap()
        .ready
        .clear();
    assert!(sink.baseline(&snap, 2).is_err());
    snap.world.as_mut().unwrap().items = None;
    assert!(sink.baseline(&snap, 2).is_err());
    Ok(())
}

#[test]
fn reject_invalid_camera_inputs() {
    let mut frame = RolloutFrame {
        camera_mode: 2,
        ..Default::default()
    };
    assert!(finite(&frame));
    frame.camera_mode = 3;
    assert!(!finite(&frame));
    frame.camera_mode = 1;
    frame.average_wheel_hit_normal[1] = f64::NAN;
    assert!(!finite(&frame));
}

#[test]
fn native_rank_feed_preserves_the_live_grid_retirement_mask() -> Outcome<()> {
    let driving = RolloutFrame {
        phase: 2,
        time_ms: 2000.,
        ..Default::default()
    };
    let finished = RolloutFrame {
        phase: 4,
        finish_ms: Some(1000.),
        ..driving
    };
    let frames = vec![driving, finished, driving];
    let cars = [true, false, false]
        .map(|dnf| Remote([0; 3], [0; 3], 0, dnf))
        .to_vec();
    for seat in [0, 1, 2, 3] {
        let snap = NetworkSnapshot {
            end: 125,
            owner: u64::from(seat),
            cursor: 0,
            held: 0,
            history: vec![],
            frames: frames.clone(),
            cars: cars.clone(),
            world: Some(World {
                ranked: vec![Event {
                    id: 1,
                    step: 62,
                    slot: 1,
                    gate: 0,
                    lap: 1,
                    time_ms: 1000.,
                    rank: 1,
                }],
                teams: None,
                team_nitro_pools: None,
                scores: vec![],
                items: None,
                contacts: vec![],
            }),
            ahead: None,
            state: State::from(&driving),
        };
        let (tx, rx) = watch::channel(None);
        let mut sink = FrameSink::new(tx, 3, None, None);
        sink.baseline(&snap, seat)?;
        sink.flush()?;
        let view = rx.borrow();
        let shown = view.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(
            shown.status.dnf,
            [true, false, false, false, false, false, false, false]
        );
        assert_eq!(shown.frames, frames);
        // Spectator and active racer see the same clock. Retired and
        // finished drivers do not, even when the first car is retired.
        assert_eq!(
            shown.status.finish_count_ms,
            matches!(seat, 0 | 3).then_some(992)
        );
        assert!(shown.receipt.is_none());
    }
    Ok(())
}

#[test]
fn presentation_keeps_only_the_latest_frame_but_never_a_predicted_result() -> Outcome<()> {
    let (tx, rx) = watch::channel(None);
    let mut sink = FrameSink::new(tx, 2, None, None);
    let frame = RolloutFrame {
        phase: 2,
        time_ms: 80.,
        ..Default::default()
    };
    let mut snap = NetworkSnapshot {
        owner: 2,
        end: 5,
        cursor: 0,
        held: 0,
        frames: vec![frame; 2],
        cars: vec![Remote([0; 3], [0; 3], 0, false); 2],
        world: None,
        ahead: None,
        state: State::from(&frame),
        history: vec![],
    };
    let mut client = NativeClient {
        lobby_ready: watch::Sender::new(None),
        rules: Default::default(),
        nicknames: Vec::new(),
        manifest: Default::default(),
        seat: 2,
        count: 2,
        connection: None,
        keys: None,
        frames: Some(rx),
        mask: 0,
        finished: false,
        worker: None,
        first_poll: None,
    };
    let lobby = Lobby {
        count: 2,
        published: Some(client.lobby_ready.clone()),
    };
    assert_eq!(client.lobby_ready(), None);
    assert_eq!(client.lobby_remaining(), None);
    lobby.report(1, 2, 37_000)?;
    assert!(client.lobby_remaining().unwrap() <= Duration::from_secs(37));
    assert!(lobby.report(1, 2, u32::MAX).is_err());
    assert_eq!(client.lobby_ready(), Some((1, 2)));
    assert!(lobby.report(3, 2, 1).is_err());
    assert!(lobby.report(1, 4, 1).is_err());
    assert_eq!(client.lobby_ready(), Some((1, 2)));
    lobby.report(1, 2, 0)?;
    assert_eq!(client.lobby_remaining(), Some(Duration::ZERO));
    lobby.started();
    assert_eq!(client.lobby_remaining(), None);
    assert_eq!(client.lobby_ready(), None);
    assert!(sink.baseline(&snap, 1).is_err());
    sink.teams = Some(vec![1, 2]);
    assert!(sink
        .baseline(&snap, 2)
        .unwrap_err()
        .to_string()
        .contains("teams"));
    sink.teams = None;
    snap.frames[0].elapsed_ms = f64::NAN;
    assert!(sink.baseline(&snap, 2).is_err());
    snap.frames[0] = frame;
    sink.baseline(&snap, 2)?;
    assert_eq!(sink.accepted.as_ref().unwrap().status.finish_count_ms, None);
    snap.world = Some(World {
        ranked: vec![Event {
            id: 1,
            step: 4,
            slot: 0,
            gate: 0,
            lap: 1,
            time_ms: 80.,
            rank: 1,
        }],
        teams: None,
        team_nitro_pools: None,
        scores: vec![],
        items: None,
        contacts: vec![],
    });
    sink.baseline(&snap, 2)?;
    sink.flush()?;
    let mut predicted = frame;
    predicted.position = [1., 2., 3.];
    predicted.time_ms = 9999.;
    predicted.booster_state = 2;
    predicted.drifting = true;
    predicted.lap = 42;
    predicted.slots = [1.; 3];
    predicted.elapsed_ms = 123.;
    sink.forecast(2, 13, &[predicted]);
    sink.flush()?;
    let shown = client.poll()?.unwrap();
    assert_eq!(shown.status.finish_count_ms, Some(0));
    assert_eq!(shown.frames[0], frame);
    assert_eq!(shown.frames[1].position, predicted.position);
    assert_eq!(shown.frames[1].time_ms, frame.time_ms);
    assert_eq!(shown.frames[1].pose_clock, Some((13, 9999.)));
    assert_eq!(shown.frames[1].booster_state, 2);
    assert!(shown.frames[1].drifting);
    assert_eq!(shown.frames[1].lap, frame.lap);
    assert_eq!(shown.frames[1].slots, frame.slots);
    assert_eq!(shown.frames[1].elapsed_ms, frame.elapsed_ms);
    assert!(client.poll()?.is_none());
    let result = Finish {
        steps: 5,
        ranked: vec![],
        dnf: vec![1, 2],
        teams: vec![],
        perfect: None,
        details_by_seat: vec![
            openkart_race_host::ResultDetail {
                guild: Some("红".into()),
                ..Default::default()
            },
            Default::default(),
        ],
        winning_team: None,
    };
    sink.receipt(result.clone())?;
    drop(sink);
    let last = client.poll()?.unwrap();
    assert_eq!(last.frames[1], frame);
    assert_eq!(last.status.finish_count_ms, None);
    assert_eq!(last.status.details_by_seat, result.details_by_seat);
    assert_eq!(last.receipt, Some(result));
    assert!(client.poll()?.is_none());
    Ok(())
}

#[test]
#[ignore = "P3563 and QUIC loopback"]
fn native_drivers_rejoin_and_spectator_receives_the_final_roster() -> Outcome<()> {
    check_room("village_R01", None, false)
}
#[test]
#[ignore = "P3563 and QUIC loopback"]
fn opening_slots_survive_native_rejoin_and_recording() -> Outcome<()> {
    check_room(
        "desert_I01",
        Some(serde_json::from_str(
            r#"{"teams":[1,2],"rider":{"kart":"DolphintubeXUN","petId":87,"flyingPetId":1},"items":{"seed":42,"boxes":[[100000,100000,100000]]}}"#,
        )?),
        false,
    )
}

#[test]
#[ignore = "P3563 and QUIC loopback"]
fn mixed_opening_slots_survive_native_rejoin_and_recording() -> Outcome<()> {
    check_room(
        "desert_I01",
        Some(serde_json::from_str(
            r#"{"teams":[1,2],"riders":[{"kart":"DolphintubeXUN","petId":87,"flyingPetId":1},{"kart":"waveX","character":"brodi","petId":178}],"items":{"seed":42,"boxes":[[100000,100000,100000]]}}"#,
        )?),
        false,
    )
}

#[test]
#[ignore = "P3563 and QUIC loopback"]
fn reversed_mixed_opening_slots_survive_native_rejoin_and_recording() -> Outcome<()> {
    check_room(
        "desert_I01",
        Some(serde_json::from_str(
            r#"{"teams":[1,2],"riders":[{"kart":"waveX","character":"brodi","petId":178},{"kart":"DolphintubeXUN","petId":87,"flyingPetId":1}],"items":{"seed":42,"boxes":[[100000,100000,100000]]}}"#,
        )?),
        false,
    )
}

#[test]
#[ignore = "P3563 and QUIC loopback"]
fn distinct_opening_slots_survive_native_rejoin_and_recording() -> Outcome<()> {
    let mut rules: Rules = serde_json::from_str(
        r#"{"teams":[1,2],"riders":[{"kart":"DolphintubeXUN"},{"kart":"protoXUN_item"}],"items":{"seed":44,"boxes":[[100000,100000,100000]]}}"#,
    )?;
    check_room("desert_I01", Some(rules.clone()), false)?;
    rules.riders.as_mut().unwrap().reverse();
    check_room("desert_I01", Some(rules), false)
}

#[test]
#[ignore = "P3563 and QUIC loopback"]
fn native_client_and_automatic_driver_agree_through_team_settlement() -> Outcome<()> {
    check_room(
        "desert_I01",
        Some(Rules {
            awards: vec![],
            profile_names: Vec::new(),
            riders: None,
            rider: Some(serde_json::from_str(r#"{"petId":87}"#)?),
            contact: true,
            teams: Some(vec![1, 2]),
            items: Some(ItemRules {
                seed: 1459, // A water fly when chasing the leader.
                boxes: vec![[535.3, 30.2, -638.59]],
            }),
        }),
        true,
    )
}

#[test]
#[ignore = "P3563 and four QUIC loopback drivers"]
fn c3_four_seat_team_rooms_rejoin_watch_and_replay() -> Outcome<()> {
    for items in [false, true] {
        let mut rules: Rules =
            serde_json::from_str(r#"{"riders":[{},{},{},{}],"teams":[1,1,2,2],"contact":true}"#)?;
        if items {
            rules.riders.as_mut().unwrap()[0].kart = Some("DolphintubeXUN".into());
            rules.items = Some(ItemRules {
                seed: 42,
                boxes: vec![[100_000.; 3]],
            });
        }
        check_room("village_R01", Some(rules), false)?;
    }
    Ok(())
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
#[ignore = "P3563 and eight QUIC loopback drivers"]
fn eight_drivers_accept_input_after_last_seat_rejoins() -> Outcome<()> {
    check_room(
        "village_R01",
        Some(serde_json::from_str(
            r#"{"riders":[{},{"kart":"waveX"},{"kart":"DolphintubeXUN"},{"kart":"protoXUN_item"},{"kart":"protoBikeV1"},{"kart":"fireEngine9"},{"kart":"bear1R"},{"kart":"rudolf4"}],"items":{"seed":42,"boxes":[[100000,100000,100000]]}}"#,
        )?),
        false,
    )
}

fn check_room(track: &'static str, rules: Option<Rules>, automatic: bool) -> Outcome<()> {
    let source = Source::legacy(std::env::var("OPENKART_TEST_P3563_DATA")?);
    check_room_on(track, rules, automatic, source)
}

// Delay *consumption*, independently of the clock, filesystem and QUIC.
// An admitted replacement can still retire before its first valid input.
#[cfg(unix)]
#[test]
fn authority_accepts_input_after_750_misses_and_retires_on_the_next_miss() -> Outcome<()> {
    let (_scratch, source) = ring_fixture()?;
    let race = RaceId(42);
    let cap = LIMITS.reconnect_steps();
    assert_eq!(cap, 750);
    for misses in [cap, cap + 1] {
        let (_, mut authority) = prepare(&Rules::default(), source.clone(), "ring", 2, race)?;
        let manifest = authority.manifest().clone();
        authority.begin_loading(0)?;
        authority.loaded(1, race, ParticipantId(1), &manifest)?;
        let go = authority
            .loaded(2, race, ParticipantId(2), &manifest)?
            .unwrap();
        let mut reload = Reload::default();
        let last = u32::try_from(go - 3)? + LIMITS.grace_steps + 1;
        let mut seat = Seat::new(&manifest.roster, ParticipantId(2), POLICY)?;
        for t in 0..=last + misses + 1 {
            if t == last + 1 || t == last + cap {
                assert!(reload.request(t, seat.missing));
                assert_eq!(reload.until, last + 1 + cap);
                reload.admitted = true;
            }
            let mut inputs = vec![Controls(0, vec![]).input(race, ParticipantId(1), t, 0)?];
            if t <= last || t == last + misses + 1 {
                seat.future.insert(t, Controls(u8::from(t > last), vec![]));
            }
            let due = seat.due()?;
            let protected = reload.active(t, seat.missing, due.is_some());
            inputs.extend(due);
            let batch = authority.advance_reconnecting(
                race,
                3 + u64::from(t),
                &inputs,
                if protected { 2 } else { 0 },
            );
            if t == last + misses + 1 && misses > cap {
                assert!(batch.unwrap_err().contains("Retired participant"));
                break;
            }
            let batch = batch?;
            seat.commit();
            if t == last + cap + 1 {
                assert_eq!(authority.is_dnf(seat.id)?, misses > cap);
                assert_eq!(
                    matches!(batch[1].decision, Decision::Received(_)),
                    misses == cap
                );
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn ring_fixture() -> Outcome<(Scratch, Source)> {
    let root = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    let _scratch = Scratch(root.clone());
    let script = include_str!("../../../../../docs/content-v1/example.md")
        .split("<<'PY'\n")
        .nth(1)
        .unwrap()
        .split("\nPY\n")
        .next()
        .unwrap();
    assert!(std::process::Command::new("python3")
        .args(["-c", script])
        .arg(&root)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()?
        .status
        .success());
    let source = Source::Content {
        root,
        kart: "box".into(),
        character: "pilot".into(),
    };
    Ok((_scratch, source))
}

#[cfg(unix)]
#[test]
fn grid_reader_returns_the_first_failed_selection_in_seat_order() -> Outcome<()> {
    let (_scratch, source) = ring_fixture()?;
    let rules: Rules =
        serde_json::from_str(r#"{"riders":[{},{"kart":"missing"},{"character":"missing"}]}"#)?;
    let expected = GridReader::new(&source, "ring", 1, rules.options())
        .load(&rules.at(1), &source, "ring", false)
        .err()
        .unwrap();
    let err = prepare(&rules, source, "ring", 3, RaceId(42))
        .err()
        .unwrap();
    assert_eq!(err.to_string(), expected);
    Ok(())
}

#[cfg(unix)]
#[test]
fn content_eight_drivers_share_the_reload_budget_and_replay() -> Outcome<()> {
    let (_scratch, source) = ring_fixture()?;
    let rules = serde_json::from_str(r#"{"riders":[{},{},{},{},{},{},{},{}]}"#)?;
    check_room_on("ring", Some(rules), false, source)
}

fn content_driver(
    root: &Path,
    track: &str,
    kart: &str,
    character: &str,
    rules: &Rules,
) -> Outcome<openkart_race_host::Race> {
    let collection = openkart_content::Collection::open(root).map_err(|e| e.to_string())?;
    Ok(openkart_race_host::Race::prepare_static(
        &collection,
        Some(track),
        Some(kart),
        Some(character),
        None,
        rules.options(),
        openkart_race_host::Records::Disabled,
    )?)
}

#[cfg(unix)]
#[test]
fn content_prediction_and_native_rejoin() -> Outcome<()> {
    let (_scratch, source) = ring_fixture()?;
    let Source::Content { root, .. } = &source else {
        unreachable!()
    };
    let frozen = content_driver(root, "ring", "box", "pilot", &Rules::default())?.frozen_grid()?;
    let (_, authority) = prepare(&Rules::default(), source.clone(), "ring", 2, RaceId(42))?;
    let mut changed = authority.manifest().clone();
    frozen.validate(&changed)?;
    changed.vehicle[0] ^= 1;
    assert!(frozen
        .validate(&changed)
        .unwrap_err()
        .contains("changed since desktop preparation"));
    for json in [
        r#"{"contact":true}"#,
        r#"{"riders":[{},{}]}"#,
        r#"{"teams":[1,2]}"#,
    ] {
        let rules = serde_json::from_str(json)?;
        prepare(&rules, source.clone(), "ring", 2, RaceId(42))?;
    }
    for (json, capability) in [
        (r#"{"items":{"seed":1}}"#, "item tables"),
        (r#"{"rider":{"petId":1}}"#, "equipment catalog"),
    ] {
        let rules = serde_json::from_str(json)?;
        let error = prepare(&rules, source.clone(), "ring", 2, RaceId(42))
            .err()
            .unwrap();
        assert!(error.to_string().contains(capability), "{error}");
    }
    let (p, a) = prepare(&Rules::default(), source.clone(), "ring", 2, RaceId(42))?;
    assert!(requires_baselines(a.manifest()));
    let mut p = p;
    assert!(Prediction::new(&mut p, a.manifest(), ParticipantId(1)).is_err());
    // Independent prediction remains valid for the non-interacting training grid.
    crate::m3::prediction_recovery(PreparedRace::load_content(
        root, "ring", "box", "pilot", None,
    )?)?;
    check_room_on("ring", None, false, source.clone())?;
    let Source::Content { root, .. } = &source else {
        unreachable!()
    };
    let second = root.join("karts/sprint");
    std::fs::create_dir(&second)?;
    for file in std::fs::read_dir(root.join("karts/box"))? {
        let file = file?;
        std::fs::copy(file.path(), second.join(file.file_name()))?;
    }
    for (name, key, value) in [
        (
            "meta/package.json",
            "karts",
            serde_json::json!(["box", "sprint"]),
        ),
        ("karts/sprint/kart.json", "id", serde_json::json!("sprint")),
        (
            "karts/sprint/physics.json",
            "forwardForceN",
            serde_json::json!(7200),
        ),
    ] {
        let path = root.join(name);
        let mut doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        doc[key] = value;
        std::fs::write(path, serde_json::to_vec(&doc)?)?;
    }
    let rules =
        serde_json::from_str(r#"{"riders":[{},{"kart":"sprint"}],"teams":[1,2],"contact":true}"#)?;
    let (_, grid) = prepare(&rules, source.clone(), "ring", 2, RaceId(42))?;
    let m = grid.manifest();
    assert!(requires_baselines(m));
    assert!(m.rules.contact.is_some() && m.rules.teams.is_some());
    assert_ne!(m.vehicle, m.rules.peers[0].vehicle);

    // Only the non-focus kart changes between desktop and worker reads.
    // Both a driver and a spectator must fail before dialing or rotating a ticket.
    let mut binding = content_driver(root, "ring", "box", "pilot", &rules)?.frozen_grid()?;
    binding.push(content_driver(root, "ring", "sprint", "pilot", &rules)?.frozen_grid()?)?;
    binding.validate(m)?;
    let physics = second.join("physics.json");
    let original = std::fs::read_to_string(&physics)?;
    std::fs::write(&physics, original.replace("7200", "7100"))?;
    let scratch = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    std::fs::create_dir(&scratch)?;
    let _tickets = Scratch(scratch.clone());
    let file = scratch.join("invite");
    for seat in [0, 1] {
        let invite = Invite {
            race: 42,
            count: 2,
            seat,
            cert: vec![1],
            token: [1; 32],
            nicknames: vec![],
            reconnect: false,
        };
        let bytes = serde_json::to_vec(&invite)?;
        std::fs::write(&file, &bytes)?;
        let mut client = NativeClient::with_source(
            "127.0.0.1:0",
            "ring",
            source.clone(),
            &file,
            &transport::fingerprint(&invite.cert),
            rules.clone(),
        )?;
        client.bind_grid(&binding)?;
        let error =
            run_client(client.connection.take().unwrap(), ClientMode::Automatic).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("changed since desktop preparation"),
            "{error}"
        );
        assert_eq!(std::fs::read(&file)?, bytes);
    }
    std::fs::write(&physics, original)?;
    check_room_on("ring", Some(rules), false, source)
}

// Include discovery and desktop media admission in the live reconnect budget.
// Retain the real binding but leave GPU presentation to desktop integration.
#[cfg(feature = "desktop")]
fn bind_desktop(client: &mut NativeClient) -> Outcome<()> {
    use openkart_race_host::{
        authority::GridBinding,
        session::{
            feed::{FieldUpdate, RaceFeed},
            Action,
        },
        Race, RacePack, Records,
    };
    struct Capture(Arc<OnceLock<GridBinding>>, Arc<Rules>);
    impl RaceFeed for Capture {
        fn bind_grid(&mut self, grid: &GridBinding) -> Result<(), String> {
            self.0
                .set(grid.clone())
                .map_err(|_| "Duplicate binding".into())
        }
        fn item_teams(&self) -> bool {
            self.1.teams.is_some()
        }
        fn item_boxes(&self) -> Option<&[[f64; 3]]> {
            self.1.items.as_ref().map(|i| i.boxes.as_slice())
        }
        fn manifest(&self) -> Option<&Manifest> {
            None
        }
        fn start(&mut self) -> Result<(), String> {
            unreachable!()
        }
        fn drive(&mut self, _: Action) -> Result<(), String> {
            unreachable!()
        }
        fn reset(&mut self) -> Result<(), String> {
            unreachable!()
        }
        fn poll(&mut self) -> Result<Option<FieldUpdate>, String> {
            unreachable!()
        }
    }
    let now = Instant::now();
    let connection = client.connection.as_ref().unwrap();
    let slot = usize::from(client.seat() - 1);
    let source = &connection.source;
    let track = &connection.track;
    let rules = &connection.rules;
    let focus = rules.display_rider(&connection.file)?;
    let (kart, character) = focus.selectors(source);
    let mut race = match source {
        Source::Legacy(data) => {
            let (pack, _) = RacePack::discover_for_race(
                data,
                REGION,
                Some([track, kart, character]),
                &mut |_| {},
            )?;
            Race::load_from_pack(
                pack.with_records(Records::Disabled),
                track,
                kart,
                character,
                rules.options(),
                Some(focus.equipment().unwrap_or_default()),
                None,
                &mut |_| {},
            )?
        }
        Source::Content { root, .. } => {
            let collection = openkart_content::Collection::open(root).map_err(|e| e.to_string())?;
            Race::prepare_static(
                &collection,
                Some(track),
                Some(kart),
                Some(character),
                None,
                rules.options(),
                Records::Disabled,
            )?
            .with_content_scene(&collection)?
        }
    };
    let loaded = now.elapsed();
    let grid = Arc::new(OnceLock::new());
    race.follow_field_with_peers(
        client.count().into(),
        Some(slot),
        Capture(grid.clone(), rules.clone()),
        rules.other_drivers(source, track, slot, true),
    )?;
    client.bind_grid(grid.get().ok_or("Desktop grid not bound")?)?;
    eprintln!(
        "seat={} focus={loaded:?} desktop={:?}",
        client.seat(),
        now.elapsed()
    );
    Ok(())
}

fn check_room_on(
    track: &'static str,
    rules: Option<Rules>,
    automatic: bool,
    source: Source,
) -> Outcome<()> {
    let root = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    let _scratch = Scratch(root.clone());
    let dir = root.clone();
    let config = rules.clone().unwrap_or_default();
    let count = config.riders.as_ref().map_or(2, Vec::len);
    let pack = source.clone();
    let (tx, rx) = mpsc::channel();
    let server = std::thread::spawn(move || {
        serve(
            &config,
            "127.0.0.1:0",
            count.try_into().unwrap(),
            track,
            pack,
            dir.to_str().unwrap(),
            &|addr| tx.send(addr).unwrap(),
        )
    });
    let addr = rx.recv_timeout(Duration::from_secs(60))?.to_string();
    let path = root.join("rules.json");
    if let Some(config) = &rules {
        std::fs::write(&path, serde_json::to_vec(config)?)?;
    }
    let launch = |name: &str,
                  gate: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>|
     -> Outcome<NativeClient> {
        let file = root.join(format!("{name}.json"));
        let inv: Invite = serde_json::from_slice(&std::fs::read(&file)?)?;
        if let Some(config) = rules.as_ref().filter(|r| r.riders.is_some()) {
            let focus = config.display_rider(&file)?;
            assert_eq!(
                focus.kart(),
                config.at(usize::from(inv.seat.saturating_sub(1))).kart()
            );
        }
        let pin = transport::fingerprint(&inv.cert);
        let mut client = match &source {
            Source::Legacy(data) => NativeClient::new(
                &addr,
                track,
                data,
                &file,
                &pin,
                rules.as_ref().map(|_| path.as_path()),
            )?,
            Source::Content { .. } if rules.is_some() => NativeClient::with_source(
                &addr,
                track,
                source.clone(),
                &file,
                &pin,
                rules.clone().unwrap(),
            )?,
            Source::Content {
                root,
                kart,
                character,
                ..
            } => {
                let race = content_driver(root, track, kart, character, &Rules::default())?;
                NativeClient::with_content(&addr, root, &race, &file, &pin)?
            }
        };
        assert_eq!(usize::from(client.count()), count);
        assert_eq!(
            client.item_boxes(),
            rules
                .as_ref()
                .and_then(|r| r.items.as_ref())
                .map(|i| i.boxes.as_slice())
        );
        assert!(client.manifest().is_none());
        #[cfg(feature = "desktop")]
        if count == 8 && gate.is_some() {
            assert!(client.reconnecting());
            prepare_reconnect(&addr, &file, &pin)?;
            bind_desktop(&mut client)?;
        }
        client.connection.as_mut().unwrap().connect_gate = gate;
        client.start()?;
        assert_eq!(
            client.item_teams(),
            rules.as_ref().is_some_and(|r| r.teams.is_some())
        );
        assert_eq!(
            client.item_boxes().is_some(),
            rules.as_ref().is_some_and(|r| r.items.is_some())
        );
        assert!(client.start().is_err());
        Ok(client)
    };
    let join = |name: &str| launch(name, None);
    let mut spectator = join("watch")?;
    assert_eq!(spectator.seat(), 0);
    // Spectators never affect the input, even if controls are held.
    spectator.drive(255)?;
    assert!(spectator.reset().is_err());
    let mut one = join("1")?;
    let until = Instant::now() + Duration::from_secs(125);
    let wait = |client: &mut NativeClient, end: u32| -> Outcome<NativeFrame> {
        while Instant::now() < until {
            if let Some(f) = client.poll()? {
                assert_eq!(f.frames.len(), count);
                for car in &f.frames {
                    assert!(finite(car));
                    for axis in [car.right, car.up, car.forward] {
                        assert!(axis.iter().map(|v| v * v).sum::<f64>() > 0.5);
                    }
                }
                if f.receipt.is_some() || f.step >= end {
                    return Ok(f);
                }
            }
            sleep(Duration::from_millis(8));
        }
        Err("no native room frame".into())
    };
    if count == 4 {
        let rules = rules.as_ref().unwrap();
        let items = rules.items.is_some();
        let two = join("2")?;
        let three = join("3")?;
        let four = join("4")?;
        let before = wait(&mut one, 240)?;
        let check = |frame: &NativeFrame| {
            assert!(frame
                .frames
                .iter()
                .all(|car| car.team_nitro.is_some() == !items));
            assert_eq!(frame.status.scores.len(), 2);
            if items {
                assert_eq!(frame.status.item_view.as_ref().unwrap().slots[0].0[0], 8.);
            } else {
                assert!(frame.status.item_view.is_none());
            }
        };
        check(&before);
        let m = one.manifest().unwrap().clone();
        assert_eq!(m.rules.mode, rules.mode());
        assert_eq!(m.roster.teams(), Some([1, 1, 2, 2].as_slice()));
        drop(two);
        check(&wait(&mut spectator, before.step + 10)?);
        let mut retry = join("2")?;
        let resumed = wait(&mut retry, before.step + 20)?;
        check(&resumed);
        assert_eq!(retry.manifest(), Some(&m));
        assert_eq!(spectator.manifest(), Some(&m));
        check(&wait(&mut spectator, resumed.step + 20)?);
        drop((one, retry, three, four));
        let receipt = wait(&mut spectator, u32::MAX)?.receipt.unwrap();
        assert_eq!(receipt.dnf.len(), count);
        assert_eq!(receipt.winning_team, None);
        server.join().unwrap()?;
        return record::verify(root.join("race.okr").to_str().unwrap(), source.clone());
    }
    if count == 8 {
        let others = (2..7)
            .map(|i| join(&i.to_string()))
            .collect::<Outcome<Vec<_>>>()?;
        let mut seven = join("7")?;
        let mut eight = join("8")?;
        wait(&mut seven, 270)?;
        let prior = wait(&mut eight, 270)?;
        assert!(prior.receipt.is_none());
        drop((seven, eight));

        // Two simultaneous cold restarts. Gate hello past grace even on a
        // fast machine. Real loading consumes the same fixed budget as the
        // delay, so slow machines still have to deliver input before expiry.
        let disconnected = wait(&mut spectator, prior.step)?.step;
        let restart = |name: &str| -> Outcome<_> {
            let file = root.join(format!("{name}.json"));
            let saved = std::fs::read(&file)?;
            let (ready, notified) = mpsc::channel();
            let (resume, gate) = mpsc::channel();
            let client = launch(name, Some((ready, gate)))?;
            notified.recv_timeout(Duration::from_secs(5))?;
            Ok((client, resume, saved, file))
        };
        let mut drivers = std::thread::scope(|scope| -> Outcome<_> {
            let seven = scope.spawn(|| restart("7"));
            let eight = restart("8")?;
            Ok([seven.join().unwrap()?, eight])
        })?;
        let drain = u32::try_from(POLICY.ahead)? + 12;
        let gap = wait(&mut spectator, disconnected + LIMITS.grace_steps + drain)?;
        assert!(gap.receipt.is_none());
        for (_, resume, saved, file) in &drivers {
            assert!(std::fs::read(file)? == *saved);
            resume.send(())?;
        }
        let mut end = gap.step;
        for (client, _, saved, file) in &mut drivers {
            let baseline = wait(client, gap.step)?;
            assert!(baseline.receipt.is_none());
            assert!(std::fs::read(file)? != *saved);
            end = end.max(baseline.step);
            client.drive(
                Action {
                    forward: true,
                    ..Default::default()
                }
                .mask(),
            )?;
        }
        let watched = wait(&mut spectator, end + 70)?;
        for (i, (client, ..)) in drivers.iter_mut().enumerate() {
            let moved = wait(client, watched.step)?;
            for frame in [&moved, &watched] {
                assert!(frame.frames[6 + i].speed_kmh > 5.);
                assert!(frame.frames[0].speed_kmh < 5.);
            }
        }

        // No preparation from 8 this time. Seat 7 requests a restart but
        // never follows through. Repeating the request cannot keep it alive.
        drop(drivers);
        let disconnected = wait(&mut spectator, watched.step)?.step;
        let seven = root.join("7.json");
        let inv: Invite = serde_json::from_slice(&std::fs::read(&seven)?)?;
        let reserve = || prepare_reconnect(&addr, &seven, &transport::fingerprint(&inv.cert));
        // Cancelling the replacement before the first desktop poll must
        // join the worker without connecting or rotating the ticket.
        if cfg!(feature = "desktop") && matches!(source, Source::Content { .. }) {
            let (client, resume, saved, file) = restart("7")?;
            assert!(client.first_poll.is_some());
            resume.send(())?;
            drop(client);
            assert!(std::fs::read(file)? == saved);
        } else {
            reserve()?;
        }
        let expired = |name: &str| -> Outcome<()> {
            let file = root.join(format!("{name}.json"));
            let saved = std::fs::read(&file)?;
            let mut late = join(name)?;
            let error = wait(&mut late, 0).err().ok_or("retired seat rejoined")?;
            assert!(error.to_string().contains("Driver marked DNF"), "{error}");
            assert!(std::fs::read(&file)? == saved);
            Ok(())
        };
        wait(&mut spectator, disconnected + LIMITS.grace_steps + drain)?;
        reserve()?;
        expired("8")?;
        let end = wait(
            &mut spectator,
            disconnected + LIMITS.reconnect_steps() + drain,
        )?;
        assert!(end.receipt.is_none());
        expired("7")?;
        drop((others, one));
        let finish = wait(&mut spectator, u32::MAX)?;
        assert_eq!(finish.receipt.unwrap().dnf.len(), count);
        server.join().unwrap()?;
        let replay = root.join("race.okr");
        record::check_reloads(&replay)?;
        return record::verify(replay.to_str().unwrap(), source.clone());
    }
    if automatic {
        let rules = rules.unwrap();
        let file = root.join("2.json");
        let inv: Invite = serde_json::from_slice(&std::fs::read(&file)?)?;
        let connection = Connection::load(
            &addr,
            track,
            source.clone(),
            &file,
            &transport::fingerprint(&inv.cert),
            rules,
        )?;
        let bot = std::thread::spawn(move || run_client(connection, ClientMode::Automatic));
        // The automatic driver has pulled ahead. Send a short tap through
        // the real input channel and inspect the presentation delivered to
        // the desktop, including snapshots that skipped the launch itself.
        let tap = |one: &mut NativeClient| -> Outcome<()> {
            one.drive(
                Action {
                    swap: true,
                    ..Default::default()
                }
                .mask(),
            )?;
            one.drive(0)?;
            Ok(())
        };
        let mut start = wait(&mut one, 270)?;
        let agreed = &one.manifest().unwrap().rules;
        assert_eq!(agreed.items.as_ref().unwrap().seed, 1459);
        assert_eq!(agreed.teams.as_ref().unwrap().ids, [1, 2]);
        assert_eq!(agreed.contact, Some(3));
        // At the grid tie the stalled driver may have taken the leading
        // place's EMP. Use it, then take the respawning box in last place.
        if start.status.item == Some(Prize::Emp) {
            tap(&mut one)?;
            start = wait(&mut one, 350)?;
        }
        assert_eq!(start.status.item, Some(Prize::WaterFly));
        tap(&mut one)?;
        let mut observed = (false, false, false);
        let mut step = start.step;
        while step < start.step + 250 && !observed.2 {
            let frame = wait(&mut one, step + 1)?;
            step = frame.step;
            let view = serde_json::to_value(frame.status.item_view.as_ref().unwrap())?;
            for row in view["active"].as_array().unwrap() {
                if row["item"] == "WaterFly" && row["target"] == 1 {
                    observed.0 |= row["phase"] == "use" && row["flight"].is_array();
                    observed.2 |= row["phase"] == "hit" && row["ground"].is_array();
                }
            }
            observed.1 |= view["cues"].as_array().unwrap().iter().any(|cue| {
                cue["item"] == "WaterFly" && cue["phase"] == "warn" && cue["target"] == 1
            });
        }
        assert_eq!(observed, (true, true, true), "flight, warning, impact");
        let final_frame = wait(&mut one, u32::MAX)?;
        let watched = wait(&mut spectator, u32::MAX)?;
        assert_eq!(final_frame.frames, watched.frames);
        assert_eq!(final_frame.receipt, watched.receipt);
        assert_eq!(final_frame.status.team, Some(1));
        assert!(final_frame.status.item_view.is_some());
        assert_eq!(final_frame.status.item_view, watched.status.item_view);
        assert_eq!(watched.status.scores, final_frame.status.scores);
        let result = final_frame.receipt.unwrap();
        assert_eq!(final_frame.status.scores, result.teams);
        assert_eq!(result.winning_team, Some(2));
        assert_eq!(result.dnf, vec![1]);
        assert_eq!(result.teams.len(), 2);
        assert_eq!(result.ranked[0].slot, 1);
        let winner = final_frame.frames[1];
        assert_eq!(winner.finish_ms, Some(winner.elapsed_ms));
        assert!(winner.elapsed_ms < result.ranked[0].time_ms);
        assert!(final_frame.frames[0].finish_ms.is_none());
        bot.join().unwrap()?;
        server.join().unwrap()?;
        assert_eq!(one.manifest(), spectator.manifest());
        return record::verify(root.join("race.okr").to_str().unwrap(), source.clone());
    }
    let mut two = join("2")?;
    two.drive(1)?;
    // Spend the dolphin's banana, leaving the other seat untouched.
    let reversed = rules
        .as_ref()
        .is_some_and(|r| r.at(1).kart() == "DolphintubeXUN" && r.riders.is_some());
    let grant = usize::from(reversed);
    let other_slot = match rules
        .as_ref()
        .map(|r| r.at(1 - grant))
        .as_ref()
        .map(Rules::kart)
    {
        Some("waveX") => -1.,
        Some("protoXUN_item") => 7.,
        _ => 6.,
    };
    let has_items = rules.as_ref().is_some_and(|r| r.items.is_some());
    let check_slots = |frame: &NativeFrame| {
        if has_items {
            let slots = &frame.status.item_view.as_ref().unwrap().slots;
            assert_eq!((slots[grant].0[0], slots[1 - grant].0[0]), (8., other_slot));
        } else {
            assert!(frame.status.item_view.is_none());
        }
    };
    let mut last_pose = 0;
    let mut samples = 0;
    let racing = loop {
        let frame = wait(&mut two, 0)?;
        if frame.frames[1].phase == 2 {
            let (pose, _) = frame.frames[1].pose_clock.expect("live native prediction");
            assert!(pose >= last_pose && pose >= frame.step);
            assert!(frame.frames[1].drift_surface.is_some());
            last_pose = pose;
            samples += 1;
        }
        if frame.step >= 300 {
            break frame;
        }
    };
    check_slots(&racing);
    assert!(samples > 10);
    eprintln!("straight-line native samples={samples} last_pose={last_pose}");
    assert!(racing.frames[1].speed_kmh > racing.frames[0].speed_kmh + 1.);
    let watched = wait(&mut spectator, 300)?;
    assert!(watched.frames[1].speed_kmh > watched.frames[0].speed_kmh + 1.);
    let agreed = spectator.manifest().unwrap().clone();
    drop(spectator);
    let mut spectator = join("watch")?;
    check_slots(&wait(&mut spectator, watched.step + 1)?);
    assert_eq!(spectator.manifest(), Some(&agreed));

    if reversed {
        std::mem::swap(&mut one, &mut two);
    }
    two.reset()?;
    // Wait through the input horizon before disconnecting either driver.
    let prior = wait(&mut one, racing.step + 40)?;
    check_slots(&prior);
    let prior = if has_items {
        assert_eq!(prior.status.item, Some(Prize::Banana));
        one.drive(
            Action {
                swap: true,
                ..Default::default()
            }
            .mask(),
        )?;
        one.drive(0)?;
        let spent = wait(&mut one, prior.step + 40)?;
        assert_eq!(spent.status.item, None);
        spent
    } else {
        prior
    };
    drop(one);
    sleep(Duration::from_millis(120));
    if matches!(&source, Source::Content { .. }) {
        // The desktop signals before opening the pack. The second driver's
        // live predictor must follow the authority across the extended gap.
        let file = root.join("1.json");
        let saved = std::fs::read(&file)?;
        let inv: Invite = serde_json::from_slice(&saved)?;
        prepare_reconnect(&addr, &file, &transport::fingerprint(&inv.cert))?;
        let gap = wait(&mut spectator, prior.step + LIMITS.grace_steps + 48)?;
        assert!(gap.receipt.is_none());
        let forecast = wait(&mut two, gap.step)?;
        assert!(forecast.frames[1].pose_clock.is_some());
        assert!(std::fs::read(file)? == saved);
    }
    let mut retry = join(if reversed { "2" } else { "1" })?;
    let resumed = wait(&mut retry, prior.step + 1)?;
    assert!(resumed.frames[grant].drift_surface.is_some());
    assert_eq!(resumed.frames[grant].pose_clock, None);
    if has_items {
        // Rejoining must neither refill a spent slot nor grant the other
        // driver an opening item their own vehicle never received.
        let slots = &resumed.status.item_view.as_ref().unwrap().slots;
        assert_eq!(
            (slots[grant].0[0], slots[1 - grant].0[0]),
            (-1., other_slot)
        );
    } else {
        check_slots(&resumed);
    }
    assert_eq!(resumed.status.item, prior.status.item);
    assert!(resumed.frames[grant].elapsed_ms > prior.frames[grant].elapsed_ms);
    // Wait for accepted input after the baseline before disconnecting again.
    let live = wait(&mut retry, resumed.step + 40)?;
    assert!(live.receipt.is_none());
    assert!(live.frames[grant].drift_surface.is_some());
    assert_eq!(live.frames[grant].pose_clock, None);
    if matches!(&source, Source::Content { .. }) {
        assert!(wait(&mut two, live.step)?.frames[1].pose_clock.is_some());
    }
    drop((retry, two));
    let final_frame = wait(&mut spectator, u32::MAX)?;
    assert_eq!(final_frame.receipt.unwrap().dnf, vec![1, 2]);
    assert!(spectator.poll()?.is_none());
    server.join().unwrap()?;
    let replay = root.join("race.okr");
    assert_eq!(
        record::reset_edges(&replay)?,
        [(1 - grant, true), (1 - grant, false)]
    );
    record::verify(replay.to_str().unwrap(), source.clone())?;
    Ok(())
}

#[test]
fn straight_line_never_rewinds_at_any_baseline_phase() -> Outcome<()> {
    for delay in 0..16 {
        let (tx, rx) = watch::channel(None);
        let mut sink = FrameSink::new(tx, 2, None, None);
        let mut driver = FollowDriver::default();
        let car = |step: u32| RolloutFrame {
            phase: 2,
            position: [step as f64 * 0.8, 0., 0.],
            time_ms: step as f64 * 16.,
            ..Default::default()
        };
        let mut snap = NetworkSnapshot {
            owner: 1,
            end: 297,
            cursor: 0,
            held: 0,
            frames: vec![car(297); 2],
            cars: vec![Remote([0; 3], [0; 3], 0, false); 2],
            world: None,
            ahead: None,
            state: State::from(&car(297)),
            history: vec![],
        };
        sink.baseline(&snap, 1)?;
        let mut last = 0;
        for ms in 0..4800 {
            let prior = snap.end;
            if ms % 48 == delay {
                snap.end = 300 + ms / 16;
                snap.frames.fill(car(snap.end));
                sink.baseline(&snap, 1)?;
            }
            let target = 308 + ms / 16;
            let generated = driver.update(snap.end, 0, target, 0., false, None)?;
            if refresh_pose(generated, true, prior, snap.end) {
                sink.forecast(1, driver.next, &[car(driver.next)]);
            }
            sink.flush()?;
            let shown = rx.borrow();
            let pose = shown.as_ref().unwrap().as_ref().unwrap().frames[0];
            assert_eq!(pose.pose_clock, Some((target, car(target).time_ms)));
            assert!(target >= last);
            assert_eq!(pose.position, car(target).position);
            last = target;
        }
    }
    Ok(())
}

#[test]
fn smooths_revisions_but_snaps_resets_and_teleports() {
    let mut filter = CorrectionOffset::default();
    let car = |x| RolloutFrame {
        phase: 2,
        position: [x, 0., 0.],
        ..Default::default()
    };
    let mut sample = car(2.);
    filter.apply(10, &[sample], &mut sample);
    sample = car(3.);
    filter.apply(10, &[sample], &mut sample);
    assert_eq!(sample.position[0], 2.);
    sample = car(4.);
    filter.apply(11, &[car(3.), sample], &mut sample);
    assert_eq!(sample.position[0], 3.25);
    sample = car(30.);
    filter.apply(11, &[sample], &mut sample);
    assert_eq!(sample.position[0], 30.);
    let mut peer = car(4.);
    interpolate(&car(2.), &mut peer, 0.5);
    assert_eq!(peer.position[0], 3.);
    peer.reset_kart_action = true;
    interpolate(&car(2.), &mut peer, 0.5);
    assert_eq!(peer.position[0], 3.);
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn opening_team_slots_travel_in_the_authoritative_baseline() -> Outcome<()> {
    let race = RaceId(39);
    let rules: Rules = serde_json::from_str(
        r#"{"teams":[1,2],"rider":{"kart":"DolphintubeXUN"},"items":{"seed":42}}"#,
    )?;
    let (_p, mut grid) = prepare(
        &rules,
        Source::legacy(std::env::var("OPENKART_TEST_P3563_DATA")?),
        "desert_I01",
        2,
        race,
    )?;
    let m = grid.manifest().clone();
    grid.begin_loading(0)?;
    let mut seats = vec![];
    for car in m.roster.entries() {
        grid.loaded(0, race, car.participant, &m)?;
        seats.push(Seat::new(&m.roster, car.participant, POLICY)?);
    }
    for tick in 1..=200 {
        grid.advance(race, tick, &[])?;
    }
    let mut baseline = NetworkSnapshot::capture(&grid, &seats, 1, 0, true);
    baseline.frames = grid.frames().to_vec();
    let bytes = encode(race, &Reliable::Baseline(Box::new(baseline)))?;
    let Reliable::Baseline(snap) = decode::<Reliable>(race, &bytes)? else {
        panic!("missing snapshot")
    };
    let (tx, rx) = watch::channel(None);
    let mut sink = FrameSink::new(
        tx,
        2,
        Some(grid.items().unwrap().ready.len()),
        rules.teams.clone(),
    );
    sink.baseline(&snap, 2)?;
    sink.flush()?;
    let published = rx.borrow();
    let view = published
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap()
        .status
        .item_view
        .as_ref()
        .unwrap();
    assert_eq!(view, &grid.items().unwrap().presentation());
    assert_eq!(view.slots[0].0[0], 8.);
    assert_eq!(view.slots[1].0[0], 6.);
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn ordinary_rooms_keep_pet_skills_and_timed_grants_out_of_pickups() -> Outcome<()> {
    let data = std::env::var("OPENKART_TEST_P3563_DATA")?;
    let race = RaceId(43);
    // Pet 86 has a response to an NPC special attack. A regular pickup
    // on the second grid marker is not that event, even in team play.
    for teams in [None, Some(vec![1, 2])] {
        for nearby in [false, true] {
            let mut rules: Rules = serde_json::from_str(
                r#"{"rider":{"petId":86},"items":{"seed":938,"boxes":[[537.298,30.199,-638.592]]}}"#,
            )?;
            rules.teams = teams.clone();
            if !nearby {
                rules.items.as_mut().unwrap().boxes = vec![[100_000.; 3]];
            }
            let (_, mut grid) = prepare(&rules, Source::legacy(&data), "desert_I01", 2, race)?;
            let m = grid.manifest().clone();
            assert!(matches!(
                m.rules.source,
                openkart_race_host::match_rules::RuleSource::Legacy {
                    pet_id: Some(86),
                    ..
                }
            ));
            assert_eq!(m.rules.teams.as_ref().map(|t| &t.ids), teams.as_ref());
            grid.begin_loading(0)?;
            for car in m.roster.entries() {
                grid.loaded(0, race, car.participant, &m)?;
            }
            // Keep both seats connected through countdown and a full timer cycle.
            let ticks = (m.rules.countdown_ms + 13_000).div_ceil(m.rules.tick_ms);
            let mut pickups = [0; 2];
            for step in 0..u64::from(ticks) {
                let idle = Action::default();
                let inputs = m
                    .roster
                    .entries()
                    .iter()
                    .map(|car| {
                        StepInput::from_edges(race, car.participant, step, step + 1, idle, &[])
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                grid.advance(race, step + 1, &inputs)?;
                let state = grid.items().unwrap();
                for event in &state.events {
                    if let openkart_race_host::items::Outcome::Pickup(index) = event.outcome {
                        assert!(nearby, "pickup from an unreachable box at step {step}");
                        assert_eq!(index, 0);
                        pickups[event.owner as usize] += 1;
                    }
                }
                for (car, count) in state.cars.iter().zip(pickups) {
                    assert_eq!(car.names().count(), count, "step {step}");
                    assert_eq!(car.special_shield_until, 0);
                }
            }
            assert_eq!(pickups[1] > 0, nearby);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn mixed_grid_admission_and_pickup() -> Outcome<()> {
    let data = std::env::var("OPENKART_TEST_P3563_DATA")?;
    let race = RaceId(39);
    let start = |rules: &Rules| {
        prepare(rules, Source::legacy(&data), "desert_I01", 2, race).map(|(_, a)| a)
    };
    let mut rules: Rules = serde_json::from_str(
        r#"{"riders":[{},{"kart":"waveX","character":"brodi","petId":178,"flyingPetId":1,"balloonId":1}],"items":{"seed":938,"boxes":[[537.298,30.199,-638.592]]}}"#,
    )?;
    let mut a = start(&rules)?;
    let m = a.manifest().clone();
    let agreement = Agreement::from(&m);
    agreement.check(start(&serde_json::from_slice(&serde_json::to_vec(&rules)?)?)?.manifest())?;
    assert_eq!(m.rules.peers[0].kart, "waveX");
    let mut stale = Agreement::from(&m);
    stale.rules.peers.clear();
    stale.rules_digest = stale.rules.digest();
    assert!(stale.check(&m).is_err());
    let mut changed = rules.clone();
    changed.riders.as_mut().unwrap()[1].pet_id = Some(87);
    let swapped = start(&changed)?;
    assert_ne!(m.rules.items, swapped.manifest().rules.items);
    assert!(agreement.check(swapped.manifest()).is_err());
    let mut other = rules.clone();
    other.riders.as_mut().unwrap()[1].flying_pet_id = None;
    let plain = start(&other)?;
    assert_ne!(
        m.rules.peers[0].vehicle,
        plain.manifest().rules.peers[0].vehicle
    );
    assert!(agreement.check(plain.manifest()).is_err());
    other.riders.as_mut().unwrap()[1].pet_id = Some(u16::MAX);
    assert!(start(&other).is_err());
    rules.riders.as_mut().unwrap().reverse();
    assert!(agreement.check(start(&rules)?.manifest()).is_err());
    a.begin_loading(0)?;
    for entry in m.roster.entries() {
        a.loaded(0, race, entry.participant, &m)?;
    }
    for t in 1..=220 {
        a.advance(race, t, &[])?;
    }
    assert_eq!(a.items().unwrap().cars[1].slot, Some(Prize::SnowBomb));
    Ok(())
}

#[test]
fn invalid_teams_are_rejected_before_opening_the_course() -> Outcome<()> {
    for ids in [vec![1], vec![1, 1], vec![1, 9]] {
        let rules = Rules {
            teams: Some(ids),
            ..Default::default()
        };
        let err = prepare(&rules, Source::legacy("unused"), "unused", 2, RaceId(42))
            .err()
            .expect("invalid teams");
        assert_eq!(
            err.to_string(),
            "Expected at least two teams and one valid ID per racer"
        );
    }
    Ok(())
}

#[test]
fn selection_order_depends_on_rows_not_model_equality() -> Outcome<()> {
    let shared = Rules::default().with_defaults("box", "pilot");
    let separate =
        serde_json::from_str::<Rules>(r#"{"riders":[{"kart":"box"},{"character":"pilot"},{}]}"#)?
            .with_defaults("box", "pilot");
    for rules in [&shared, &separate] {
        rules.validate_grid(3)?;
        for slot in 0..3 {
            let row = rules.at(slot);
            assert_eq!((row.kart(), row.character()), ("box", "pilot"));
        }
    }
    assert_eq!(shared.selection_slots(None).collect::<Vec<_>>(), [0]);
    assert_eq!(shared.selection_slots(Some(1)).count(), 0);
    assert_eq!(
        separate.selection_slots(None).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert_eq!(
        separate.selection_slots(Some(1)).collect::<Vec<_>>(),
        [0, 2]
    );
    let defaults = separate.with_defaults("other", "other");
    assert_eq!(defaults.at(1).kart(), "box");
    assert_eq!(defaults.at(0).character(), "pilot");
    Ok(())
}

#[test]
fn mixed_grid_requires_one_selection_per_slot() -> Outcome<()> {
    for spec in [
        r#"{"riders":[]}"#,
        r#"{"riders":[{}]}"#,
        r#"{"rider":{},"riders":[{},{}]}"#,
    ] {
        assert!(serde_json::from_str::<Rules>(spec)?
            .validate_grid(2)
            .is_err());
    }
    assert!(serde_json::from_str::<Rules>(r#"{"riders":[{},{"tuning":1}]}"#).is_err());
    let rules: Rules = serde_json::from_str(r#"{"riders":[{},{"kart":"waveX"}]}"#)?;
    rules.validate_grid(2)?;
    assert_ne!(rules.at(0).kart(), rules.at(1).kart());
    assert!(rules.validate_grid(3).is_err());
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn mixed_speed_grid_fits_admission_stream() -> Outcome<()> {
    let data = std::env::var("OPENKART_TEST_P3563_DATA")?;
    let race = RaceId(9);
    let rider: Rider = serde_json::from_str(
        r#"{"kart":"waveX","character":"brodi","goggleId":251,"headBandId":55,"balloonId":1,"petId":178,"flyingPetId":1}"#,
    )?;
    let mut rules = Rules {
        riders: Some(vec![rider; 8]),
        ..Default::default()
    };
    rules.riders.as_mut().unwrap()[0] = serde_json::from_str("{}")?;
    let (_, a) = prepare(&rules, Source::legacy(&data), "village_R01", 8, race)?;
    assert!(requires_baselines(a.manifest()));
    let hello = Hello {
        predict_grid: true,
        render_grid: true,
        seat: 8,
        token: [255; 32],
        loaded: Agreement::from(a.manifest()),
    };
    let bytes = encode(race, &hello)?;
    assert!(bytes.len() <= 8192, "{} byte admission", bytes.len());
    decode::<Hello>(race, &bytes)?.loaded.check(a.manifest())?;
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn ordered_room_capacities_and_distinct_starting_pools() -> Outcome<()> {
    let data = std::env::var("OPENKART_TEST_P3563_DATA")?;
    let race = RaceId(82);
    for (a, b) in [
        ("dragonSaberX", "protoBikeV1"),
        ("DolphintubeXUN", "protoXUN_item"),
        ("dragonSaberX", "waveX"),
    ] {
        for reverse in [false, true] {
            let mut rules: Rules = serde_json::from_value(
                serde_json::json!({"riders":[{"kart":a},{"kart":b}],"items":{"seed":42,"boxes":[[100000,100000,100000]]}}),
            )?;
            if reverse {
                rules.riders.as_mut().unwrap().reverse();
            }
            let (_, mut grid) = prepare(&rules, Source::legacy(&data), "village_R01", 2, race)?;
            let m = grid.manifest().clone();
            grid.begin_loading(0)?;
            for car in m.roster.entries() {
                grid.loaded(0, race, car.participant, &m)?;
            }
            for t in 1..=220 {
                grid.advance(race, t, &[])?;
            }
            let view = grid.items().unwrap().presentation();
            let slots = grid
                .frames()
                .iter()
                .map(|frame| frame.slot_count)
                .collect::<Vec<_>>();
            let order = |mut pair: [u32; 2]| {
                if reverse {
                    pair.reverse();
                }
                pair
            };
            assert_eq!(slots, order([2, if b == "protoBikeV1" { 3 } else { 2 }]));
            let capacity = order(match b {
                "protoBikeV1" => [2, 2],
                "waveX" => [2, 3],
                _ => [3, 3],
            });
            assert_eq!(view.capacity[..2], capacity.map(|n| n as u8));
            if b == "protoXUN_item" {
                assert_eq!(
                    [view.slots[0].0[0], view.slots[1].0[0]],
                    if reverse { [7., 6.] } else { [8., 7.] }
                );
                assert_eq!(grid.items().unwrap().rng, 378494188);
            } else {
                assert_eq!(grid.items().unwrap().rng, 42);
            }
        }
    }
    Ok(())
}

// Use the same Suncoast drift as the solo HUD. Forecast a throttle tap,
// then let the authority miss it. No provisional cue may survive a rebase.
#[cfg(unix)]
#[test]
fn content_mini_boost_prediction_and_cold_baseline() -> Outcome<()> {
    let root = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    let _scratch = Scratch(root.clone());
    assert!(std::process::Command::new("python3")
        .args(["-B", "tools/content-demo/generate.py"])
        .arg(&root)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()?
        .status
        .success());
    let race = RaceId(17);
    let source = Source::Content {
        root,
        kart: "pebble".into(),
        character: "mochi".into(),
    };
    let (_, mut grid) = prepare(&Rules::default(), source, "suncoast", 2, race)?;
    let manifest = grid.manifest().clone();
    grid.begin_loading(0)?;
    let mut seats = vec![];
    for entry in manifest.roster.entries() {
        grid.loaded(0, race, entry.participant, &manifest)?;
        seats.push(Seat::new(&manifest.roster, entry.participant, POLICY)?);
    }
    let id = seats[0].id;
    let batch = |t: u32, press: u32| -> Result<Vec<StepInput>, String> {
        let mask = |tick| {
            Action {
                forward: tick > 0 && (tick < 309 || tick >= press),
                left: (250..290).contains(&tick),
                drift: (250..275).contains(&tick),
                right: (290..314).contains(&tick),
                ..Default::default()
            }
            .mask()
        };
        Ok(vec![
            Controls(mask(t), vec![]).input(race, id, t, mask(t.saturating_sub(1)))?,
            Controls::default().input(race, seats[1].id, t, 0)?,
        ])
    };
    let baseline = |grid: &Authority, driver| -> Outcome<NetworkSnapshot> {
        let broadcast = Broadcast::new(grid, &seats, 0, World::capture(grid));
        let mut s = broadcast.snapshot(grid, driver, true, true);
        s.frames.extend_from_slice(grid.frames());
        Ok(decode(race, &encode(race, &s)?)?)
    };
    let (tx, rx) = watch::channel(None);
    let mut driver = FrameSink::new(tx, 2, None, None);
    let shown = || rx.borrow().as_ref().unwrap().as_ref().unwrap().frames[0];
    for t in 0..320 {
        if t == 300 || t == 310 {
            driver.baseline(&baseline(&grid, Some(0))?, 1)?;
            let end = if t == 300 { 310 } else { 315 };
            let inputs = (t..end)
                .map(|step| batch(step, 310))
                .collect::<Result<Vec<_>, _>>()?;
            let before = grid.frames().to_vec();
            let (forecast, _) = grid.forecast(&inputs, id)?;
            assert_eq!(grid.frames(), before);
            driver.forecast(1, end, &forecast);
            driver.flush()?;
            assert_eq!(shown().small_boost_ready, t == 300);
            assert_eq!(shown().booster_state, if t == 300 { 0 } else { 2 });
            assert_ne!(shown().small_boost_ready, before[0].small_boost_ready);
        }
        grid.advance(race, u64::from(t) + 1, &batch(t, 315)?)?;
        if t == 314 || t == 319 {
            let expected = t == 314;
            let snapshot = baseline(&grid, Some(0))?;
            driver.baseline(&snapshot, 1)?;
            driver.flush()?;
            assert_eq!(shown().small_boost_ready, expected);
            assert!(shown().pose_clock.is_none());
            for seat in [0, 1] {
                let (tx, rx) = watch::channel(None);
                let mut cold = FrameSink::new(tx, 2, None, None);
                cold.baseline(&baseline(&grid, (seat == 1).then_some(0))?, seat)?;
                cold.flush()?;
                let frame = rx.borrow();
                let cars = &frame.as_ref().unwrap().as_ref().unwrap().frames;
                assert_eq!(cars[0].small_boost_ready, expected);
                assert_eq!(cars[0].booster_state, if expected { 0 } else { 2 });
                assert!(!cars[1].small_boost_ready);
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn team_nitro_rejoins_from_a_baseline_and_replays_a_drift() -> Outcome<()> {
    let scratch = Scratch(std::env::temp_dir().join(transport::fingerprint(&transport::random()?)));
    let root = scratch.0.join("content");
    assert!(std::process::Command::new("python3")
        .args(["-B", "tools/content-demo/generate.py"])
        .arg(&root)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()?
        .status
        .success());
    let route = root.join("tracks/suncoast/route.json");
    let mut data: serde_json::Value = serde_json::from_slice(&std::fs::read(&route)?)?;
    let spawns = data["spawns"].as_array_mut().unwrap();
    let other_side: [f64; 3] = std::array::from_fn(|axis| {
        2. * spawns[0][axis].as_f64().unwrap() - spawns[1][axis].as_f64().unwrap()
    });
    spawns.push(serde_json::json!(other_side));
    std::fs::write(&route, serde_json::to_vec(&data)?)?;
    let race = RaceId(33);
    let source = Source::Content {
        root: root.clone(),
        kart: "pebble".into(),
        character: "mochi".into(),
    };
    let rules = serde_json::from_str(r#"{"teams":[1,1,2]}"#)?;
    let (_, mut a) = prepare(&rules, source.clone(), "suncoast", 3, race)?;
    let manifest = a.manifest().clone();
    a.begin_loading(0)?;
    let mut seats = Vec::new();
    for entry in manifest.roster.entries() {
        a.loaded(0, race, entry.participant, &manifest)?;
        seats.push(Seat::new(&manifest.roster, entry.participant, POLICY)?);
    }
    let mut steps = Vec::new();
    let mut bytes = Vec::new();
    let mask = |t| {
        Action {
            forward: t > 0,
            left: (250..290).contains(&t),
            drift: (250..275).contains(&t),
            right: (290..314).contains(&t),
            ..Action::default()
        }
        .mask()
    };
    for step in 0u32..350 {
        let input = [
            Controls(mask(step), vec![]).input(
                race,
                seats[0].id,
                step,
                mask(step.saturating_sub(1)),
            )?,
            Controls::default().input(race, seats[1].id, step, 0)?,
            Controls::default().input(race, seats[2].id, step, 0)?,
        ];
        let batch = a.advance_batch(race, u64::from(step) + 1, &input)?;
        steps.push(record::Step::capture(
            &a,
            &batch,
            0,
            &World::capture(&a),
            &mut bytes,
        )?);
    }
    let world = World::capture(&a);
    let pools = world.team_nitro_pools.unwrap();
    assert!(pools[0] > 0. && pools[1] == 0., "{pools:?}");
    assert_eq!(a.frames()[0].team_nitro, a.frames()[1].team_nitro);
    assert!(a.frames()[1].team_nitro.unwrap().ratio > 0.);
    assert_eq!(a.frames()[2].team_nitro.unwrap().ratio, 0.);

    for seat in [0, 2] {
        let broadcast = Broadcast::new(&a, &seats, 0, world.clone());
        let mut snap = broadcast.snapshot(&a, (seat == 2).then_some(1), true, true);
        snap.frames.extend_from_slice(a.frames());
        let Reliable::Baseline(wire) =
            decode(race, &encode(race, &Reliable::Baseline(Box::new(snap)))?)?
        else {
            unreachable!()
        };
        let (tx, rx) = watch::channel(None);
        let mut cold = FrameSink::new(tx, 3, None, Some(vec![1, 1, 2]));
        cold.baseline(&wire, seat)?;
        cold.flush()?;
        let view = rx.borrow();
        let frames = &view.as_ref().unwrap().as_ref().unwrap().frames;
        assert!(frames
            .iter()
            .map(State::from)
            .eq(a.frames().iter().map(State::from)));
        for (remote, authority) in frames.iter().zip(a.frames()) {
            assert!(authority.drift_surface.is_some());
            assert_eq!(remote.drift_surface, authority.drift_surface);
            assert_eq!(remote.pose_clock, None);
        }
    }

    while a.phase() != Phase::Settling {
        let batch = a.advance_batch(race, u64::from(a.steps()) + 1, &[])?;
        steps.push(record::Step::capture(
            &a,
            &batch,
            0,
            &World::capture(&a),
            &mut bytes,
        )?);
    }
    let result = Finish::from(a.pending().ok_or("missing room result")?.as_ref());
    let path = scratch.0.to_str().ok_or("fixture path is not UTF-8")?;
    record::save(path, &manifest, &rules, steps, &result)?;
    record::verify(&scratch.0.join("race.okr").to_string_lossy(), source)?;
    Ok(())
}

#[test]
fn draft_prediction_rebases_and_cold_views_need_no_trail_history() -> Outcome<()> {
    let race = RaceId(31);
    let idle = RolloutFrame {
        phase: 2,
        ..Default::default()
    };
    let mut burst = idle;
    burst.draft = DraftOutput {
        scale: 1.15,
        charging: true,
        hud_active: false,
    };
    burst.speed_kmh = 140.;
    let mut snap = NetworkSnapshot {
        owner: 2,
        end: 368,
        cursor: 0,
        held: 0,
        frames: vec![burst, idle],
        cars: vec![Remote([0; 3], [0; 3], 0, false); 2],
        world: None,
        ahead: None,
        state: State::from(&idle),
        history: vec![],
    };
    let (tx, rx) = watch::channel(None);
    let mut sink = FrameSink::new(tx, 2, None, None);
    let shown = || {
        rx.borrow()
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .frames
            .clone()
    };
    sink.baseline(&snap, 2)?;
    let mut predicted = burst;
    predicted.draft = DraftOutput {
        scale: 1.1,
        charging: false,
        hud_active: true,
    };
    sink.forecast(2, 372, &[predicted]);
    sink.flush()?;
    assert_eq!(shown()[0].draft, burst.draft);
    assert_eq!(shown()[1].draft, predicted.draft);
    assert_eq!(shown()[1].speed_kmh, predicted.speed_kmh);
    assert!(rx
        .borrow()
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap()
        .status
        .draft
        .is_idle());
    // Loss of the accepted input stream cancels an outstanding guess even
    // before another baseline arrives.
    sink.clear_forecast();
    sink.flush()?;
    assert_eq!(shown(), snap.frames);
    sink.forecast(2, 372, &[predicted]);
    snap.end = 371;
    sink.baseline(&snap, 2)?;
    sink.flush()?;
    assert_eq!(shown(), snap.frames);

    // A late join during a burst and the expiry step need distinct feedback.
    for scale in [1.1, 1.] {
        snap.frames[1] = predicted;
        snap.frames[1].draft.scale = scale;
        for seat in [0, 2] {
            snap.owner = seat.into();
            snap.state = State::from(&snap.frames[usize::from(seat.max(1) - 1)]);
            let bytes = encode(race, &Reliable::Baseline(Box::new(snap.clone())))?;
            let Reliable::Baseline(decoded) = decode(race, &bytes)? else {
                unreachable!()
            };
            let (tx, rx) = watch::channel(None);
            let mut cold = FrameSink::new(tx, 2, None, None);
            cold.baseline(&decoded, seat)?;
            cold.flush()?;
            let shown = rx.borrow();
            let shown = shown.as_ref().unwrap().as_ref().unwrap();
            assert_eq!(shown.frames, snap.frames);
            assert_eq!(shown.status.draft, snap.state.draft);
        }
    }
    snap.state.draft = Default::default();
    assert!(sink.baseline(&snap, 2).is_err());
    snap.state = State::from(&snap.frames[1]);
    snap.frames[0].draft.scale = 0.;
    assert!(sink.baseline(&snap, 2).is_err());
    snap.frames[0] = burst;
    snap.frames[0].draft.hud_active = true;
    assert!(sink.baseline(&snap, 2).is_err());
    Ok(())
}
