use super::*;

#[test]
fn synthetic_special_slot_casts_and_resolves_in_story_authority() {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Vector {
        id: String,
        skill: Skill,
        stock: u8,
        opponents: Vec<String>,
        targets: Vec<String>,
        protection_until: Option<u32>,
        impact_at: Option<u32>,
    }
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/classic-item-authority-vectors.json"
    ))
    .unwrap();
    let vectors: Vec<Vector> = serde_json::from_value(fixture["specialSlot"].clone()).unwrap();
    assert!(!vectors.is_empty());
    for vector in vectors {
        let mut o = owner();
        o.config.rules = synthetic_item_rules();
        let drivers = ["local", "guest"]
            .into_iter()
            .chain(vector.opponents.iter().map(String::as_str));
        let players: Vec<Value> = drivers
            .map(|id| {
                json!({
                    "id":id,"position":[0,0,0],"progress":0,"finished":id=="finished"
                })
            })
            .collect();
        o.config.ai_team_special = Some(AiTeamSpecial {
            equipped_kit: Some(vector.skill),
            opponents: vector.opponents,
        });
        let players: Vec<Player> = serde_json::from_value(json!(players)).unwrap();
        o.diagnostic = Some(players.clone());
        o.slots = vec![10, -1];
        request(
            &mut o,
            json!({"action":"layout","kitCount":vector.stock}),
            &[],
        );
        if vector.targets.is_empty() {
            assert!(o.cast_special_kit(&players).is_none(), "{}", vector.id);
            assert_eq!(o.modern.kit_count, Some(vector.stock), "{}", vector.id);
            assert!(o.shots.is_empty(), "{}", vector.id);
            assert!(o.modern.protection_entries().is_empty(), "{}", vector.id);
            continue;
        }
        let check_event = |events: Vec<Value>, action, time: u32, count: Option<u8>| {
            assert_eq!(events.len(), 1, "{}", vector.id);
            let event = &events[0];
            assert_eq!(event["action"], action, "{}", vector.id);
            assert_eq!(event["item"], -1, "{}", vector.id);
            assert_eq!(event["targets"], json!(vector.targets), "{}", vector.id);
            assert_eq!(event["slots"], json!([10, -1]), "{}", vector.id);
            assert_eq!(event["atMs"], time as f64, "{}", vector.id);
            assert_eq!(
                SkillEvent::deserialize(event).unwrap(),
                SkillEvent {
                    special_id: vector.skill,
                    skill_source: SkillSource::Kit,
                    kit_count: count
                },
                "{}",
                vector.id
            );
        };
        update(&mut o, 1000, &[]);
        let balance = Some(vector.stock - 1);
        check_event(
            request(&mut o, json!({"action":"skill"}), &[]),
            "cast",
            1000,
            balance,
        );
        assert_eq!(o.modern.kit_count, balance, "{}", vector.id);
        let expected_protections: Vec<rules::Protection> = vector
            .protection_until
            .into_iter()
            .map(|until| {
                serde_json::from_value(json!({
                    "player":"local","item":40,"instance":2,"until":until
                }))
                .unwrap()
            })
            .collect();
        assert_eq!(
            o.modern.protection_entries(),
            expected_protections,
            "{}",
            vector.id
        );
        if let Some(time) = vector.impact_at {
            assert_eq!(o.shots.len(), 1, "{}", vector.id);
            assert_eq!(o.shots[0].due, time as f64, "{}", vector.id);
            assert!(update(&mut o, time - 1, &[]).is_empty(), "{}", vector.id);
            check_event(update(&mut o, time, &[]), "hit", time, None);
        }
        assert!(o.shots.is_empty(), "{}", vector.id);
        assert_eq!(o.modern.kit_count, balance, "{}", vector.id);
    }
}

#[test]
fn synthetic_cube_collect_publishes_expected_inventory() {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Expected {
        item: i32,
        slots: Vec<i32>,
        slot_ready_at: Vec<f64>,
        cube_ready_at: f64,
        bonus: Option<i32>,
    }
    #[derive(Deserialize)]
    struct Draw {
        limit: u32,
        value: u32,
    }
    #[derive(Deserialize)]
    struct Step {
        time: u32,
        draws: Vec<Draw>,
        expected: Expected,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Vector {
        id: String,
        mode: String,
        track: String,
        level: i32,
        kart: i32,
        #[serde(default)]
        enchant_abilities: Vec<Value>,
        leader_gap: f64,
        position: [f64; 3],
        initial_slots: Vec<i32>,
        steps: Vec<Step>,
    }
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/classic-item-authority-vectors.json"
    ))
    .unwrap();
    let vectors: Vec<Vector> = serde_json::from_value(fixture["cubeCollect"].clone()).unwrap();
    assert!(!vectors.is_empty());
    let rules = synthetic_item_rules();
    for vector in vectors {
        let mut authority = owner();
        authority.config.rules = rules.clone();
        authority.config.team_mode = vector.mode == "team";
        authority.config.cloud_theme = vector.track.split_once('_').unwrap().0.into();
        authority.config.cloud_level = vector.level;
        authority.slots = vector.initial_slots;
        let players = authority.diagnostic.as_mut().unwrap();
        players[0].position = vector.position;
        players[0].equipment = serde_json::from_value(json!({
            "kart": vector.kart,
            "enchantAbilities": vector.enchant_abilities,
        }))
        .unwrap();
        players[1].progress = vector.leader_gap;
        let mut world = TestContext::default();
        for step in vector.steps {
            authority.now = f64::from(step.time);
            let events = run_with_draws(
                &mut authority,
                &mut world,
                "request",
                json!({"roomId":"story","raceId":"story","action":"collect","cube":0}),
                step.draws.iter().map(|draw| {
                    assert!(draw.value < draw.limit, "{}", vector.id);
                    (
                        Some(draw.limit),
                        (f64::from(draw.value) + 0.5) / f64::from(draw.limit),
                    )
                }),
            );
            assert_eq!(events.len(), 1, "{} at {}", vector.id, step.time);
            let event = &events[0];
            let expected = step.expected;
            assert_eq!(event["action"], "collect", "{}", vector.id);
            assert_eq!(event["item"], expected.item, "{}", vector.id);
            assert_eq!(event["playerId"], "local", "{}", vector.id);
            assert_eq!(event["targets"], json!([]), "{}", vector.id);
            assert_eq!(event["position"], json!([0., 0., 0.]), "{}", vector.id);
            assert_eq!(event["eventId"].as_f64(), Some(0.), "{}", vector.id);
            assert_eq!(
                event["atMs"].as_f64(),
                Some(f64::from(step.time)),
                "{}",
                vector.id
            );
            assert_eq!(event["cube"], 0, "{}", vector.id);
            assert_eq!(event["slots"], json!(expected.slots), "{}", vector.id);
            assert_eq!(
                event["slotReadyAt"],
                json!(expected.slot_ready_at),
                "{}",
                vector.id
            );
            assert_eq!(
                event["bonuses"]["local"].as_f64(),
                expected.bonus.map(f64::from),
                "{}",
                vector.id
            );
            assert_eq!(authority.slots, expected.slots, "{}", vector.id);
            assert_eq!(
                authority.snapshot()["eaten"],
                json!([[0, expected.cube_ready_at]]),
                "{}",
                vector.id
            );
        }
    }
}

#[test]
fn synthetic_siren_contacts_publish_expected_events() {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Fixture {
        siren_contact: Vec<Vector>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Vector {
        id: String,
        cast_at: u32,
        target_position: [f64; 3],
        protection: Option<Ward>,
        contacts: Vec<Contact>,
    }

    #[derive(Deserialize)]
    struct Ward {
        item: i32,
        instance: u32,
        life: f64,
    }

    #[derive(Deserialize)]
    struct Contact {
        time: u32,
        event: Value,
        protections: Vec<rules::Protection>,
        until: Option<f64>,
    }

    let fixture: Fixture = serde_json::from_str(include_str!(
        "../../../tests/fixtures/classic-item-authority-vectors.json"
    ))
    .unwrap();
    assert!(!fixture.siren_contact.is_empty());
    let authored = synthetic_item_rules();

    for vector in fixture.siren_contact {
        let mut authority = owner();
        authority.config.rules = authored.clone();
        let players = authority.diagnostic.as_mut().unwrap();
        players[1].position = vector.target_position;
        for player in players {
            let [x, y, z] = player.position;
            player.body = CollisionBody::from_native(
                [x, y, z + 1.],
                [1., 0., 0., 0., 1., 0., 0., 0., 1.],
                [1., 2., 1.],
            );
        }
        assert!(update(&mut authority, vector.cast_at, &[]).is_empty());
        authority.slots[0] = 24;
        let cast = request(&mut authority, json!({"action":"use"}), &[]);
        assert_eq!(cast.len(), 1, "{}", vector.id);
        assert_eq!(cast[0]["action"], "cast", "{}", vector.id);
        assert_eq!(cast[0]["item"], 24, "{}", vector.id);
        if let Some(ward) = vector.protection {
            authority.modern.protect(
                "enemy".into(),
                ward.item,
                f64::from(ward.instance),
                f64::from(vector.cast_at),
                ward.life,
            );
        }
        for contact in vector.contacts {
            assert!(update(&mut authority, contact.time, &[]).is_empty());
            let events = request(
                &mut authority,
                json!({"action":"siren-contact","item":24,"eventId":cast[0]["eventId"],"targetId":"enemy"}),
                &[],
            );
            assert_eq!(events.len(), 1, "{} at {}", vector.id, contact.time);
            let event = &events[0];
            let actual = json!({
                "action": event["action"], "item": event["item"], "playerId": event["playerId"],
                "eventId": n(event, "eventId") as u64, "atMs": n(event, "atMs") as u32,
                "position": event["position"], "targets": event["targets"], "slots": event["slots"],
                "defense": event["defenses"]["enemy"],
                "defenseInstance": event["defenseInstances"]["enemy"].as_f64().map(|v| v as u64),
            });
            assert_eq!(actual, contact.event, "{} at {}", vector.id, contact.time);
            assert_eq!(
                authority.modern.protection_entries(),
                contact.protections,
                "{} at {}",
                vector.id,
                contact.time
            );
            assert_eq!(
                authority.modern.siren_until.get("enemy").copied(),
                contact.until,
                "{} at {}",
                vector.id,
                contact.time
            );
        }
    }
}

#[test]
fn synthetic_timed_casts_publish_expected_events() {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Fixture {
        timed_cast: Vec<Vector>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Vector {
        id: String,
        item: i32,
        time: u32,
        due: Option<u32>,
        #[serde(default)]
        team: bool,
        #[serde(default)]
        finished: Vec<String>,
        defender_kart: i32,
        #[serde(default)]
        defender_character: i32,
        #[serde(default)]
        defender_head_band: i32,
        #[serde(default)]
        bonus_card: bool,
        protections: Vec<i32>,
        draws: Vec<Draw>,
        expected: Value,
        protection_windows: Option<Vec<rules::Protection>>,
    }

    #[derive(Deserialize)]
    struct Draw {
        limit: u32,
        value: u32,
    }

    const VECTORS: &str = include_str!("../../../tests/fixtures/classic-item-authority-vectors.json");
    let fixture: Fixture = serde_json::from_str(VECTORS).unwrap();
    assert!(!fixture.timed_cast.is_empty());
    let authored = synthetic_item_rules();

    for vector in fixture.timed_cast {
        let mut authority = owner();
        authority.config.rules = authored.clone();
        authority.now = vector.time.into();
        authority.slots[0] = vector.item;
        authority.diagnostic.as_mut().unwrap()[1].equipment = Equipment {
            kart: vector.defender_kart,
            character: vector.defender_character,
            head_band: vector.defender_head_band,
            bonus_card: vector.bonus_card,
            present: true,
            ..Equipment::default()
        };
        if vector.team {
            authority.config.team_mode = true;
            let players = authority.diagnostic.as_mut().unwrap();
            players[0].team = Some(0);
            players[1].team = Some(1);
            let mut ally = players[0].clone();
            ally.id = "ally".into();
            players.push(ally);
        }
        for player in authority.diagnostic.as_mut().unwrap() {
            player.finished = vector.finished.contains(&player.id);
        }
        for (index, ward) in vector.protections.iter().copied().enumerate() {
            authority.modern.protect(
                "enemy".into(),
                ward,
                (index + 100) as f64,
                authority.now,
                9000.,
            );
        }
        let mut events = request(&mut authority, json!({"action":"use"}), &[]);
        if let Some(due) = vector.due {
            assert_eq!(authority.shots.len(), 1, "{}", vector.id);
            assert_eq!(authority.shots[0].due, f64::from(due), "{}", vector.id);
            assert!(
                update(&mut authority, due - 1, &[]).is_empty(),
                "{}",
                vector.id
            );
            let draws = vector.draws.iter().map(|draw| {
                assert!(draw.value < draw.limit, "{}", vector.id);
                (
                    Some(draw.limit),
                    (f64::from(draw.value) + 0.5) / f64::from(draw.limit),
                )
            });
            events.extend(run_with_draws(
                &mut authority,
                &mut TestContext::default(),
                "update",
                json!({"time":due}),
                draws,
            ));
        } else {
            assert!(authority.shots.is_empty(), "{}", vector.id);
            assert!(vector.draws.is_empty(), "{} has unused entropy", vector.id);
        }
        if let Some(expected) = &vector.protection_windows {
            assert_eq!(
                authority.modern.protection_entries(),
                expected,
                "{}",
                vector.id
            );
        }
        let events = events
            .into_iter()
            .map(|event| {
                let mut fields = json!({
                    "action":event["action"],"item":event["item"],"targets":event["targets"],
                    "at":n(&event, "atMs") as u32,
                });
                if vector.protection_windows.is_some() {
                    fields["instance"] = json!(n(&event, "eventId") as u64);
                }
                for (field, extra) in [
                    ("defense", "defenses"),
                    ("response", "responses"),
                    ("gear", "gear"),
                    ("bonus", "bonuses"),
                ] {
                    if let Some(value) = event[extra].get("enemy") {
                        fields[field] = value.clone();
                    }
                }
                fields
            })
            .collect::<Vec<_>>();
        assert_eq!(
            json!({"slots":authority.slots,"protections":authority.modern.protection_items(),"events":events}),
            vector.expected,
            "{}",
            vector.id
        );
    }
}

#[test]
fn synthetic_magnet_sequences_preserve_held_items_and_slots() {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Fixture {
        magnet_aim: Vec<Vector>,
    }

    #[derive(Deserialize)]
    struct Vector {
        id: String,
        steps: Vec<AimStep>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct AimStep {
        action: String,
        target_id: Option<String>,
        expected: Value,
    }

    let fixture: Fixture = serde_json::from_str(include_str!(
        "../../../tests/fixtures/classic-item-authority-vectors.json"
    ))
    .unwrap();
    assert!(!fixture.magnet_aim.is_empty());
    for vector in fixture.magnet_aim {
        let mut authority = owner();
        authority.slots = vec![5, 10];
        authority.now = 1000.;
        let mut token = None;
        for (index, step) in vector.steps.into_iter().enumerate() {
            let mut command = json!({"action":step.action});
            if let Some(target) = step.target_id {
                command["targetId"] = json!(target);
            }
            if matches!(s(&command, "action"), "aim-release" | "aim-cancel") {
                command["eventId"] = json!(token.unwrap());
            }
            let events = request(&mut authority, command, &[]);
            assert_eq!(events.len(), 1, "{} step {}", vector.id, index);
            let event = &events[0];
            if event["action"] == "aim" {
                token = Some(n(event, "eventId"));
            }
            let actual = json!({
                "action":event["action"],"item":event["item"],"targets":event["targets"],
                "slots":authority.slots,"held":authority.modern.held.is_some(),"shots":authority.shots.len()
            });
            assert_eq!(actual, step.expected, "{} step {}", vector.id, index);
        }
    }
}

#[test]
fn synthetic_map_contacts_publish_expected_events() {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Fixture {
        map_contact: Vec<Vector>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Vector {
        id: String,
        item: i32,
        at: f64,
        position: [f64; 3],
        radius: f64,
        kart: i32,
        #[serde(default)]
        character: i32,
        #[serde(default)]
        bonus_card: bool,
        shield: Option<i32>,
        draws: Vec<Draw>,
        expected: Value,
    }

    #[derive(Deserialize)]
    struct Draw {
        limit: u32,
        value: u32,
    }

    let fixture: Fixture = serde_json::from_str(include_str!(
        "../../../tests/fixtures/classic-item-authority-vectors.json"
    ))
    .unwrap();
    assert!(!fixture.map_contact.is_empty());
    let authored = synthetic_item_rules();
    for vector in fixture.map_contact {
        let mut authority = owner();
        authority.config.rules = authored.clone();
        authority.now = vector.at;
        authority.slots = vec![10, 7];
        authority.diagnostic.as_mut().unwrap()[0].equipment = Equipment {
            kart: vector.kart,
            character: vector.character,
            bonus_card: vector.bonus_card,
            present: true,
            ..Equipment::default()
        };
        request(
            &mut authority,
            json!({"action":"layout","mapItems":[{
                "item":vector.item,"position":vector.position,"radius":vector.radius
            }]}),
            &[],
        );
        if let Some(shield) = vector.shield {
            authority
                .modern
                .protect("local".into(), shield, 89., authority.now, 3000.);
        }
        let rolls = vector
            .draws
            .iter()
            .map(|draw| {
                assert_eq!(draw.limit, 100, "{}", vector.id);
                assert!(draw.value < draw.limit, "{}", vector.id);
                f64::from(draw.value) / f64::from(draw.limit)
            })
            .collect::<Vec<_>>();
        let events = request(
            &mut authority,
            json!({"action":"map-contact","mapItem":0}),
            &rolls,
        );
        assert_eq!(events.len(), 1, "{}", vector.id);
        let event = &events[0];
        let mut actual = json!({
            "action":event["action"],"item":event["item"],"mapItem":event["mapItem"],
            "position":event["position"],"targets":event["targets"],"slots":authority.slots,
            "ready":authority.modern.map_ready[&0] as u32,
            "protections":authority.modern.protection_items(),
        });
        for (field, extra) in [("defense", "defenses"), ("response", "responses")] {
            if let Some(value) = event[extra].get("local") {
                actual[field] = value.clone();
            }
        }
        if let Some(value) = event["bonuses"].get("local") {
            actual["bonus"] = json!(value.as_f64().unwrap() as i32);
        }
        let mut expected = vector.expected;
        expected["position"] = json!(vector.position);
        assert_eq!(actual, expected, "{}", vector.id);
    }
}

#[test]
fn synthetic_blast_windows_preserve_late_contacts_and_expiry() {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Fixture {
        blast_windows: Vec<Vector>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Vector {
        id: String,
        item: i32,
        cast_at: f64,
        position: [f64; 3],
        source: Option<[f64; 13]>,
        basis: Option<[f64; 9]>,
        #[serde(default)]
        timer: bool,
        #[serde(default)]
        planted: bool,
        due: Option<f64>,
        until: Option<f64>,
        slots: Vec<i32>,
        steps: Vec<BlastStep>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct BlastStep {
        at: u32,
        local: [f64; 3],
        enemy: [f64; 3],
        hits: Vec<String>,
        shots: usize,
        #[serde(default)]
        resolved: bool,
        #[serde(default)]
        explodes: bool,
        locked: Option<bool>,
        next_shield: Option<rules::Protection>,
    }

    let fixture: Fixture = serde_json::from_str(include_str!(
        "../../../tests/fixtures/classic-item-authority-vectors.json"
    ))
    .unwrap();
    assert!(!fixture.blast_windows.is_empty());
    let authored = synthetic_item_rules();
    for vector in fixture.blast_windows {
        let mut authority = owner();
        authority.config.rules = authored.clone();
        authority.now = vector.cast_at;
        authority.slots = vec![vector.item, 10];
        if vector.planted {
            authority.slots = vector.slots.clone();
            authority.shots.push(Shot {
                item: vector.item,
                targets: vec![],
                position: vector.position,
                event_id: 1.,
                due: vector.due.unwrap(),
                until: vector.until.unwrap(),
                owner: None,
                area: false,
                extra: Default::default(),
            });
        } else {
            let mut command = json!({"action":"use"});
            let cast_position = if vector.timer {
                authority.config.team_mode = true;
                for player in authority.diagnostic.as_mut().unwrap() {
                    player.team = Some(0);
                }
                [0.; 3]
            } else if rules::route_bomb(vector.item) {
                authority.diagnostic.as_mut().unwrap()[0].water_bomb_position =
                    Some(vector.position);
                vector.position
            } else {
                command["position"] = json!(vector.position);
                command["rolling"] = json!(vector.source.unwrap());
                command["rollingEnd"] = json!(vector.basis.unwrap());
                vector.position
            };
            let cast = request(&mut authority, command, &[]);
            assert_eq!(cast.len(), 1, "{}", vector.id);
            assert_eq!(cast[0]["action"], "cast", "{}", vector.id);
            assert_eq!(cast[0]["item"], vector.item, "{}", vector.id);
            assert_eq!(cast[0]["position"], json!(cast_position), "{}", vector.id);
        }
        assert_eq!(authority.shots.len(), 1, "{}", vector.id);

        for step in vector.steps {
            let players = authority.diagnostic.as_mut().unwrap();
            players[0].position = step.local;
            players[1].position = step.enemy;
            let events = update(&mut authority, step.at, &[]);
            let mut actual = Vec::new();
            let mut resolved = false;
            let mut exploded = false;
            for event in events {
                if event["action"] == "bomb-resolved" {
                    assert!(!resolved && vector.timer, "{}", vector.id);
                    assert_eq!(event["position"], json!(vector.position), "{}", vector.id);
                    resolved = true;
                    continue;
                }
                if event["action"] == "explode" {
                    assert!(!exploded && vector.item == 37, "{}", vector.id);
                    assert_eq!(event["position"], json!(vector.position), "{}", vector.id);
                    exploded = true;
                    continue;
                }
                assert_eq!(event["action"], "hit", "{} at {}", vector.id, step.at);
                assert_eq!(event["item"], vector.item, "{} at {}", vector.id, step.at);
                assert_eq!(
                    event["position"],
                    json!(vector.position),
                    "{} at {}",
                    vector.id,
                    step.at
                );
                actual.extend(
                    event["targets"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|target| target.as_str().unwrap().to_string()),
                );
            }
            assert_eq!(exploded, step.explodes, "{} at {}", vector.id, step.at);
            assert_eq!(resolved, step.resolved, "{} at {}", vector.id, step.at);
            assert_eq!(actual, step.hits, "{} at {}", vector.id, step.at);
            assert_eq!(
                authority.shots.len(),
                step.shots,
                "{} at {}",
                vector.id,
                step.at
            );
            assert_eq!(
                authority.slots, vector.slots,
                "{} at {}",
                vector.id, step.at
            );
            if let Some(locked) = step.locked {
                assert_eq!(
                    authority.modern.blocked(f64::from(step.at)),
                    locked,
                    "{} at {}",
                    vector.id,
                    step.at
                );
            }
            if let Some(shield) = step.next_shield {
                let cast = request(&mut authority, json!({"action":"use"}), &[]);
                assert_eq!(cast.len(), 1, "{} at {}", vector.id, step.at);
                assert_eq!(cast[0]["action"], "cast", "{}", vector.id);
                assert_eq!(cast[0]["item"], 10, "{}", vector.id);
                assert_eq!(cast[0]["targets"], json!(["local"]), "{}", vector.id);
                assert_eq!(authority.slots, [-1, -1], "{}", vector.id);
                assert_eq!(
                    authority.modern.protection_entries(),
                    &[shield],
                    "{}",
                    vector.id
                );
            }
        }
    }
}

#[test]
fn synthetic_area_ufo_contacts_refresh_and_expire() {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Fixture {
        area_contact: Vec<Vector>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Vector {
        id: String,
        source_until: f64,
        steps: Vec<AreaStep>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct AreaStep {
        at: u32,
        position: [f64; 3],
        active: bool,
        parents: usize,
        child_until: f64,
        hit: bool,
    }

    let fixture: Fixture = serde_json::from_str(include_str!(
        "../../../tests/fixtures/classic-item-authority-vectors.json"
    ))
    .unwrap();
    assert!(!fixture.area_contact.is_empty());
    let authored = synthetic_item_rules();
    for vector in fixture.area_contact {
        let mut authority = owner();
        authority.config.rules = authored.clone();
        authority.modern.areas.push(rules::AreaUfo {
            owner: "local".into(),
            target: "center".into(),
            event: 77.,
            until: vector.source_until,
        });
        let players = authority.diagnostic.as_mut().unwrap();
        players[0].position = [100., 0., 0.];
        players[1].id = "center".into();
        let mut receiver = players[1].clone();
        receiver.id = "receiver".into();
        players.push(receiver);

        for step in vector.steps {
            let receiver = &mut authority.diagnostic.as_mut().unwrap()[2];
            receiver.position = step.position;
            receiver.active = Some(step.active);
            let events = update(&mut authority, step.at, &[]);
            assert_eq!(
                events.len(),
                if step.hit { 1 } else { 0 },
                "{} at {}",
                vector.id,
                step.at
            );
            assert_eq!(
                authority.modern.areas.len(),
                step.parents,
                "{} at {}",
                vector.id,
                step.at
            );
            assert_eq!(
                authority
                    .modern
                    .children
                    .get("receiver")
                    .map_or(0., |child| child.until),
                step.child_until,
                "{} at {}",
                vector.id,
                step.at
            );
            if let Some(event) = events.first() {
                assert_eq!(event["action"], "hit", "{}", vector.id);
                assert_eq!(event["item"], 26, "{}", vector.id);
                assert_eq!(event["playerId"], "local", "{}", vector.id);
                assert_eq!(n(event, "eventId"), 77., "{}", vector.id);
                assert_eq!(event["targets"], json!(["receiver"]), "{}", vector.id);
                assert_eq!(event["position"], json!(step.position), "{}", vector.id);
                assert_eq!(event["areaUfo"], true, "{}", vector.id);
            }
        }
    }
}

#[test]
fn synthetic_ground_mine_uses_first_eligible_racer() {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Fixture {
        ground_contact: Vec<Vector>,
    }

    #[derive(Deserialize)]
    struct Vector {
        id: String,
        item: i32,
        local: [f64; 3],
        enemy: [f64; 3],
        targets: Vec<String>,
    }

    let fixture: Fixture = serde_json::from_str(include_str!(
        "../../../tests/fixtures/classic-item-authority-vectors.json"
    ))
    .unwrap();
    assert!(!fixture.ground_contact.is_empty());
    let authored = synthetic_item_rules();
    for vector in fixture.ground_contact {
        let mut authority = owner();
        authority.config.rules = authored.clone();
        authority.slots = vec![10, -1];
        let players = authority.diagnostic.as_mut().unwrap();
        players[0].position = vector.local;
        players[1].position = vector.enemy;
        authority.shots.push(Shot {
            item: vector.item,
            position: [0.; 3],
            targets: vec![],
            area: false,
            due: 1000.,
            until: 4000.,
            event_id: 5.,
            owner: None,
            extra: Default::default(),
        });
        let events = update(&mut authority, 1000, &[]);
        assert_eq!(events.len(), 1, "{}", vector.id);
        assert_eq!(events[0]["action"], "hit", "{}", vector.id);
        assert_eq!(events[0]["item"], vector.item, "{}", vector.id);
        assert_eq!(events[0]["targets"], json!(vector.targets), "{}", vector.id);
        assert_eq!(authority.slots, [10, -1], "{}", vector.id);
        assert!(authority.shots.is_empty(), "{}", vector.id);
    }
}

/// T3: the synthetic 101..120 tunes reach the production decision functions, not
/// only the shared vector harness. Draws prove the authored chance is consumed
/// once and that an unmodified Equipment stays draw-free.
#[test]
fn synthetic_enchant_tunes_fire_through_the_production_rules() {
    use super::enchant_rules::{self, EnchantContext, GainHook};
    let rules = synthetic_item_rules();
    let context = EnchantContext {
        item_game: true,
        ai_game: false,
        boss: false,
    };
    // Group 101 tier 2: shield against a water bomb (Escape phase).
    let mut shield = Equipment {
        present: true,
        ..Equipment::default()
    };
    shield.enchant[0] = 101 * 10 + 2;
    shield.enchant_count = 1;
    let mut d = rules::Entropy {
        values: &[0],
        cursor: 0,
    };
    let response = rules::defense(9, &rules, &shield, false, context, &mut d).unwrap();
    assert!(response.map(|row| row.phase) == Some(rules::ResponsePhase::Escape));
    assert_eq!(d.cursor, 1);

    // Group 116 Tune id 1: fast escape from the same water bomb.
    let mut escape = Equipment {
        present: true,
        ..Equipment::default()
    };
    escape.enchant[0] = 116 * 10 + 1;
    escape.enchant_count = 1;
    let mut d = rules::Entropy {
        values: &[0],
        cursor: 0,
    };
    let response = rules::defense(9, &rules, &escape, false, context, &mut d).unwrap();
    assert!(response.map(|row| row.phase) == Some(rules::ResponsePhase::EscapeAffect));

    // Group 111 tier 3: rocket becomes a gold rocket on acquire.
    let mut gold = Equipment {
        present: true,
        ..Equipment::default()
    };
    gold.enchant[0] = 111 * 10 + 3;
    gold.enchant_count = 1;
    let mut d = rules::Entropy {
        values: &[0],
        cursor: 0,
    };
    assert_eq!(
        enchant_rules::gain(&rules.enchant, &gold, GainHook::Acquire, 7, context, &mut d).unwrap(),
        Some(32)
    );
    // Group 117 tier 3: two rockets.
    let mut two = Equipment {
        present: true,
        ..Equipment::default()
    };
    two.enchant[0] = 117 * 10 + 3;
    two.enchant_count = 1;
    assert!(enchant_rules::two_rocket(&rules.enchant, &two));

    // A stock kart keeps the pre-T3 behavior and consumes no draws.
    let plain = Equipment {
        present: true,
        ..Equipment::default()
    };
    let mut d = rules::Entropy {
        values: &[],
        cursor: 0,
    };
    assert!(rules::defense(9, &rules, &plain, false, context, &mut d)
        .unwrap()
        .is_none());
    assert_eq!(d.cursor, 0);
    assert!(!enchant_rules::two_rocket(&rules.enchant, &plain));
}
