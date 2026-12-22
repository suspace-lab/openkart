use super::*;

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
fn presentation_keeps_only_the_latest_frame_but_never_a_predicted_result() -> Outcome<()> {
    let (tx, rx) = watch::channel(None);
    let mut sink = FrameSink::new(tx, 2);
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
        seat: 2,
        count: 2,
        connection: None,
        keys: None,
        frames: Some(rx),
        mask: 0,
        finished: false,
        worker: None,
    };
    assert!(sink.baseline(&snap, 1).is_err());
    snap.frames[0].elapsed_ms = f64::NAN;
    assert!(sink.baseline(&snap, 2).is_err());
    snap.frames[0] = frame;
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
    };
    sink.receipt(result.clone())?;
    drop(sink);
    let last = client.poll()?.unwrap();
    assert_eq!(last.frames[1], frame);
    assert_eq!(last.receipt, Some(result));
    assert!(client.poll()?.is_none());
    Ok(())
}

#[test]
#[ignore = "P3563 and QUIC loopback"]
fn native_drivers_rejoin_and_spectator_receives_the_final_roster() -> Outcome<()> {
    check_room("village_R01", None)
}
#[test]
#[ignore = "P3563 and QUIC loopback"]
fn native_client_and_automatic_driver_agree_through_team_settlement() -> Outcome<()> {
    check_room(
        "desert_I01",
        Some(Rules {
            contact: true,
            teams: Some(vec![1, 2]),
            items: Some(ItemRules {
                seed: 683,
                boxes: vec![[535.3, 30.2, -638.59]],
            }),
        }),
    )
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn check_room(track: &'static str, rules: Option<Rules>) -> Outcome<()> {
    let data = std::env::var("OPENKART_TEST_P3563_DATA")?;
    let root = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    let _scratch = Scratch(root.clone());
    let dir = root.clone();
    let config = rules.clone().unwrap_or_default();
    let pack = data.clone();
    let (tx, rx) = mpsc::channel();
    let server = std::thread::spawn(move || {
        serve(
            &config,
            "127.0.0.1:0",
            2,
            track,
            &pack,
            dir.to_str().unwrap(),
            &|addr| tx.send(addr).unwrap(),
        )
    });
    let addr = rx.recv_timeout(Duration::from_secs(60))?.to_string();
    let path = root.join("rules.json");
    if let Some(config) = &rules {
        std::fs::write(&path, serde_json::to_vec(config)?)?;
    }
    let join = |name: &str| -> Outcome<NativeClient> {
        let file = root.join(format!("{name}.json"));
        let inv: Invite = serde_json::from_slice(&std::fs::read(&file)?)?;
        let pin = transport::fingerprint(&inv.cert);
        let mut client = NativeClient::new(
            &addr,
            track,
            data.as_ref(),
            &file,
            &pin,
            rules.as_ref().map(|_| path.as_path()),
        )?;
        assert_eq!(client.count(), 2);
        client.start()?;
        assert!(client.start().is_err());
        Ok(client)
    };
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
                assert_eq!(f.frames.len(), 2);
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
    if let Some(rules) = rules {
        let file = root.join("2.json");
        let inv: Invite = serde_json::from_slice(&std::fs::read(&file)?)?;
        let connection = Connection::load(
            &addr,
            track,
            &data,
            &file,
            &transport::fingerprint(&inv.cert),
            rules,
        )?;
        let bot = std::thread::spawn(move || run_client(connection, ClientMode::Automatic));
        let final_frame = wait(&mut one, u32::MAX)?;
        let watched = wait(&mut spectator, u32::MAX)?;
        assert_eq!(final_frame.frames, watched.frames);
        assert_eq!(final_frame.receipt, watched.receipt);
        assert_eq!(final_frame.status.team, Some(1));
        assert_eq!(watched.status.scores, final_frame.status.scores);
        let result = final_frame.receipt.unwrap();
        assert_eq!(
            final_frame
                .status
                .scores
                .iter()
                .map(Score::from)
                .collect::<Vec<_>>(),
            result.teams
        );
        assert_eq!(result.dnf, vec![1]);
        assert_eq!(result.teams.len(), 2);
        assert_eq!(result.ranked[0].slot, 1);
        let winner = final_frame.frames[1];
        assert_eq!(winner.finish_ms, Some(winner.elapsed_ms));
        assert!(winner.elapsed_ms < result.ranked[0].time_ms);
        assert!(final_frame.frames[0].finish_ms.is_none());
        bot.join().unwrap()?;
        server.join().unwrap()?;
        return Ok(());
    }
    let mut two = join("2")?;
    two.drive(1)?;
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
    assert!(samples > 10);
    eprintln!("straight-line native samples={samples} last_pose={last_pose}");
    assert!(racing.frames[1].speed_kmh > racing.frames[0].speed_kmh + 1.);
    let watched = wait(&mut spectator, 300)?;
    assert!(watched.frames[1].speed_kmh > watched.frames[0].speed_kmh + 1.);
    two.reset()?;
    // Wait through the input horizon before disconnecting either driver.
    let prior = wait(&mut one, racing.step + 40)?;
    drop(one);
    sleep(Duration::from_millis(120));
    let mut retry = join("1")?;
    let resumed = wait(&mut retry, prior.step + 1)?;
    assert!(resumed.frames[0].elapsed_ms > prior.frames[0].elapsed_ms);
    drop((retry, two));
    let final_frame = wait(&mut spectator, u32::MAX)?;
    assert_eq!(final_frame.receipt.unwrap().dnf, vec![1, 2]);
    assert!(spectator.poll()?.is_none());
    server.join().unwrap()?;
    let replay = root.join("race.okr");
    assert_eq!(record::reset_edges(&replay)?, [(1, true), (1, false)]);
    record::verify(replay.to_str().unwrap(), &data)?;
    Ok(())
}

#[test]
fn straight_line_never_rewinds_at_any_baseline_phase() -> Outcome<()> {
    for delay in 0..16 {
        let (tx, rx) = watch::channel(None);
        let mut sink = FrameSink::new(tx, 2);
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
