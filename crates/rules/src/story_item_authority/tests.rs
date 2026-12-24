//! Independent main-contract examples, never an executable reference engine.
use super::context::TestContext;
use super::*;

fn n(v: &Value, k: &str) -> f64 {
    v[k].as_f64().unwrap_or(0.)
}
fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn b(v: &Value, k: &str) -> bool {
    v[k].as_bool().unwrap_or(false)
}

fn rules() -> Value {
    let mut definitions =
        json!({"cube":{"states":[{"name":"Stay","size":10},{"name":"Eaten","life":3000}]}});
    for id in 0..48 {
        definitions[id.to_string()] = json!({"id":id,"name":if id==5{"magnet"}else if id==11{"angel"}else{"item"},"states":[{"name":"Use","life":100},{"name":"Preaffect","life":40},{"name":"Set","life":1000,"size":10},{"name":"Explode","life":200,"size":10},{"name":"Affect","life":1000,"size":20},{"name":"PostAffect","life":5000},{"name":"Shield","life":500},{"name":"AfterBoost","life":300},{"name":"AreaAffect","life":300}]});
    }
    json!({"definitions":definitions,"weights":{"individual":[{"id":7,"highrank":1,"midrank":1,"lowrank":1}],"team":[{"id":10,"highrank":1,"midrank":1,"lowrank":1}]}})
}
fn owner() -> Owner {
    let mut o=Owner::new(StorySetup::from_wire(&json!({"rules":rules(),"cubes":[[0,0,0]],"players":[{"id":"local"},{"id":"enemy"}],"slots":2,"phase":2,"cloudLevel":1})).unwrap());
    o.diagnostic=Some(serde_json::from_value(json!([
 {"id":"local","position":[0,0,0],"progress":0,"finished":false,"equipment":{},"waterBombPosition":[200.,0.,0.],"right":[1,0,0],"up":[0,0,1],"body":{"position":[0,0,0],"matrix":[1,0,0,0,1,0,0,0,1],"half":[1,2,1]}},
 {"id":"enemy","position":[0,0,0],"progress":100,"finished":false,"equipment":{},"waterBombPosition":[220,0,0],"right":[1,0,0],"up":[0,0,1],"body":{"position":[0,0,0],"matrix":[1,0,0,0,1,0,0,0,1],"half":[1,2,1]}}
 ])).unwrap());
    o
}
fn run(o: &mut Owner, kind: &str, args: Value, rolls: &[f64]) -> Vec<Value> {
    run_with_world(o, &mut TestContext::default(), kind, args, rolls)
}
fn run_with_world(
    o: &mut Owner,
    world: &mut TestContext,
    kind: &str,
    args: Value,
    rolls: &[f64],
) -> Vec<Value> {
    run_with_draws(o, world, kind, args, rolls.iter().map(|&roll| (None, roll)))
}

fn run_with_draws(
    o: &mut Owner,
    world: &mut TestContext,
    kind: &str,
    args: Value,
    mut draws: impl Iterator<Item = (Option<u32>, f64)>,
) -> Vec<Value> {
    let mut effect = o
        .command(world, &json!({"op":"begin","kind":kind,"args":args}))
        .unwrap();
    let mut events: Vec<Value> = vec![];
    for _ in 0..2048 {
        if b(&effect, "done") {
            assert!(draws.next().is_none(), "unused entropy");
            if kind == "request" && args["action"] == "map-contact" {
                assert_eq!(
                    effect["result"]["action"], events[0]["action"],
                    "map request must return its contact, not its later gift"
                );
            }
            return events;
        }
        let value = if s(&effect, "call") == "random" {
            let (limit, roll) = draws.next().expect("unexpected entropy draw");
            if let Some(limit) = limit {
                assert_eq!(effect["total"], limit, "entropy draw limit");
            }
            json!(roll)
        } else {
            let mut command = effect["args"].clone();
            command["op"] = json!("event");
            let event = o.command(world, &command).unwrap();
            if event["action"] == "bomb-resolved" {
                assert_eq!(
                    json!(
                        o.shots
                            .iter()
                            .find(|v| v.event_id == n(&event, "eventId"))
                            .unwrap()
                            .position
                    ),
                    event["position"],
                    "listeners observe the resolved authority shot"
                );
            }
            if event["action"] == "explode" {
                assert!(
                    b(
                        &json!(
                            o.shots
                                .iter()
                                .find(|v| v.event_id == n(&event, "eventId"))
                                .unwrap()
                                .extra
                        ),
                        "waterExploded"
                    ),
                    "listeners observe the explosion transition"
                );
            }
            events.push(event.clone());
            event
        };
        effect = o
            .command(
                world,
                &json!({"op":"next","context":effect["context"],"value":value}),
            )
            .unwrap();
    }
    panic!("continuation did not finish");
}
fn request(o: &mut Owner, mut value: Value, rolls: &[f64]) -> Vec<Value> {
    value["roomId"] = json!("story");
    value["raceId"] = json!("story");
    run(o, "request", value, rolls)
}
fn update(o: &mut Owner, now: u32, rolls: &[f64]) -> Vec<Value> {
    run(o, "update", json!({"time":now}), rolls)
}

#[test]
fn story_configuration_edits_are_atomic_and_keep_public_scopes() {
    let mut o = owner();
    o.config.license_exam = serde_json::from_value(json!({"id":"42","type":4})).unwrap();
    let invalid = json!({"cloudTheme":"factory","ruleHandle":"invalid"});
    let changes = invalid
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, value)| (key.as_str(), value));
    let Err(error) = StoryConfigEdit::decode(changes) else {
        panic!("invalid binding supplied a partial set of edits");
    };
    let expected = serde_json::from_value::<u32>(json!("invalid")).unwrap_err();
    assert_eq!(error.to_string(), expected.to_string());
    assert_eq!(o.config.cloud_theme, "");
    assert_eq!(o.config.rule_handle, 0);
    assert_eq!(o.config.exam_id(), "42");

    let mut world = TestContext::default();
    o.command(
        &mut world,
        &json!({"op":"configure","settings":{
            "cloudTheme":"factory","teamMode":true,"rules":null,"phase":3,"licenseExam":null
        }}),
    )
    .unwrap();
    assert_eq!(o.config.cloud_theme, "factory");
    assert!(o.config.team_mode);
    assert_eq!(o.config.phase, 2);
    assert_eq!(o.config.exam_id(), "42");
    assert!(o.config.rules.definitions.contains_key("cube"));

    o.command(
        &mut world,
        &json!({"op":"bind","config":{
            "licenseExam":null,"phase":1,"ruleHandle":9,"futureBindingField":true
        }}),
    )
    .unwrap();
    assert_eq!(o.config.rule_handle, 9);
    assert_eq!(o.config.phase, 1);
    assert!(o.config.license_exam.is_none());
    assert_eq!(o.config.cloud_theme, "factory");
}

#[test]
fn reset_slots_keeps_legacy_integer_and_capacity_boundaries() {
    for invalid in [
        json!([1, 256]),
        json!([1.0]),
        json!([-1]),
        json!([0, 1, 2]),
        json!(null),
    ] {
        assert!(
            InitialSlots::read(&invalid, 2).is_err(),
            "accepted {invalid}"
        );
    }
    let mut authority =
        Owner::new(StorySetup::from_wire(&json!({"rules":rules(),"slots":3})).unwrap());
    authority.slots.fill(1);
    authority.modern.ready.fill(99.);
    authority.modern.held = Some(rules::HeldAim { item: 5, event: 3. });
    authority
        .command(
            &mut TestContext::default(),
            &json!({"op":"reset-slots","initial":[255,0]}),
        )
        .unwrap();
    assert_eq!(authority.slots, [255, 0, -1]);
    assert_eq!(authority.modern.ready, [0.; 3]);
    assert!(authority.modern.held.is_none());
}

#[test]
fn collected_inventory_has_main_deadline_and_team_weights() {
    let mut o = owner();
    o.config.team_mode = true;
    update(&mut o, 1000, &[]);
    let e = request(&mut o, json!({"action":"collect","cube":0}), &[0.]);
    assert_eq!(e[0]["item"], 10);
    assert_eq!(e[0]["slotReadyAt"], json!([1500., 0.]));
    assert!(!o.ready(0));
    o.now = 1500.;
    assert!(o.ready(0));
}
#[test]
fn full_inventory_still_eats_cube() {
    let mut o = owner();
    o.slots = vec![7, 10];
    let e = request(&mut o, json!({"action":"collect","cube":0}), &[]);
    assert_eq!(e[0]["item"], -1);
    assert_eq!(e[0]["slots"], json!([7, 10]));
    assert_eq!(o.snapshot()["eaten"], json!([[0, 3000.]]));
}

#[test]
fn deadline_snapshot_keeps_legacy_rows_and_refresh_order() {
    let mut o = owner();
    o.now = 500.;
    o.slots.copy_from_slice(&[10, 11]);
    request(&mut o, json!({"action":"collect","cube":0}), &[]);
    request(&mut o, json!({"action":"use"}), &[]);
    request(&mut o, json!({"action":"use"}), &[]);
    run(
        &mut o,
        "npc",
        json!({"actorId":"enemy","targetId":"enemy","item":10}),
        &[],
    );
    o.now = 550.;
    o.slots[0] = 10;
    request(&mut o, json!({"action":"use"}), &[]);

    let mut world = TestContext::default();
    let snapshot = o.command(&mut world, &json!({"op":"snapshot"})).unwrap();
    assert_eq!(snapshot["eaten"], json!([[0, 3500.]]));
    assert_eq!(
        snapshot["shields"],
        json!([["local", 650.], ["enemy", 600.]])
    );
    assert_eq!(snapshot["angels"], json!([["local", 1500.]]));

    o.command(&mut world, &json!({"op":"license-reset"}))
        .unwrap();
    let snapshot = o.command(&mut world, &json!({"op":"snapshot"})).unwrap();
    for field in ["eaten", "shields", "angels"] {
        assert_eq!(snapshot[field], json!([]));
    }
}

#[test]
fn l2_countdown_collects_with_stay_radius_only_for_moving_ai() {
    let mut o = owner();
    o.config
        .rules
        .definitions
        .get_mut(&"cube".to_string())
        .unwrap()
        .states[0]
        .size = 2.0;
    o.config.license_exam = serde_json::from_value(json!({"id":"34","type":1})).unwrap();
    o.config.phase = 1;
    o.config.cube_radius = 4.;
    o.config.scenario_handle = 9;
    o.config.cubes = serde_json::from_value(json!([[50, 50, 0], [0, 0, 0]])).unwrap();
    o.config.cube_ordinals = serde_json::from_value(json!([1, 2])).unwrap(); // First row, center ic72.
    o.config.players = serde_json::from_value(json!([
        {"id":"local"},{"id":"target","targetHandle":1},{"id":"ai-0","actor":1}
    ]))
    .unwrap();
    let players = o.diagnostic.as_mut().unwrap();
    players[1].id = "ai-0".into();
    players[1].active = Some(true);
    let mut target = players[1].clone();
    target.id = "target".into();
    target.moving = true;
    players.push(target);
    assert!(
        update(&mut o, 4000, &[]).is_empty(),
        "parked AI and static target"
    );
    let ai = &mut o.diagnostic.as_mut().unwrap()[1];
    ai.moving = true;
    ai.position = [0., 0., 3.];
    assert!(
        update(&mut o, 5300, &[]).is_empty(),
        "AI does not use the 4m player radius"
    );
    o.diagnostic.as_mut().unwrap()[1].position[2] = 2.;
    let events = update(&mut o, 5400, &[]);
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert_eq!(event["action"], "collect");
    assert_eq!(event["playerId"], "ai-0");
    assert_eq!(event["item"], -1);
    assert_eq!(event["cube"], 1);
    assert_eq!(event["slots"], json!([-1, -1]));
    assert_eq!(o.snapshot()["eaten"], json!([[1, 8400.]]));
    assert!(update(&mut o, 8399, &[]).is_empty());
    assert_eq!(update(&mut o, 8400, &[])[0]["cube"], 1);
}

#[test]
fn l1_pacers_leave_fixed_cubes_for_the_local_four_meter_collect() {
    for (ordinal, item) in [(3, 7), (2, 11), (1, 9), (5, 9)] {
        let mut o = owner();
        o.config.license_exam = serde_json::from_value(json!({"id":"42","type":4})).unwrap();
        o.config.scenario_handle = 9;
        o.config.players[1].actor = 1;
        o.config.cube_radius = 4.;
        o.config.cube_ordinals = serde_json::from_value(json!([ordinal])).unwrap();
        for (id, name) in [(7, "rocket"), (11, "angel"), (9, "waterbomb")] {
            o.config
                .rules
                .definitions
                .get_mut(&id.to_string())
                .unwrap()
                .name = Some(name.into());
        }
        let players = o.diagnostic.as_mut().unwrap();
        players[0].position = [0., 0., 4.];
        players[1].active = Some(true);
        players[1].moving = true;
        o.config.phase = 1;
        assert!(update(&mut o, 5400, &[]).is_empty());
        o.config.phase = 2;
        assert!(update(&mut o, 7001, &[]).is_empty());
        assert!(o.eaten.is_empty(), "L1 pacers cannot reserve a player cube");
        let events = request(&mut o, json!({"action":"collect","cube":0}), &[]);
        assert_eq!(events[0]["item"], item);
        assert_eq!(events[0]["playerId"], "local");
    }
}
#[test]
fn reorder_keeps_slot_deadlines() {
    let mut o = owner();
    request(&mut o, json!({"action":"layout","slotChangerCount":1}), &[]);
    o.slots = vec![7, 10];
    o.modern.ready = vec![20., 40.];
    let e = request(&mut o, json!({"action":"reorder"}), &[]);
    assert_eq!(e[0]["action"], "sync");
    o.now = 40.;
    let e = request(&mut o, json!({"action":"reorder"}), &[]);
    assert_eq!(e[0]["slots"], json!([10, 7]));
    assert_eq!(e[0]["slotReadyAt"], json!([40., 20.]));
    assert_eq!(o.slot_changer_count, Some(0));
}
#[test]
fn aim_identity_release_and_cancel_preserve_inventory() {
    let mut o = owner();
    o.slots[0] = 32;
    let e = request(&mut o, json!({"action":"aim-begin"}), &[]);
    assert_eq!(e[0]["action"], "aim");
    assert_eq!(e[0]["slots"], json!([-1, -1]));
    let id = n(&e[0], "eventId");
    let e = request(
        &mut o,
        json!({"action":"aim-release","eventId":id,"targetId":"enemy"}),
        &[],
    );
    assert_eq!(e[0]["item"], 32);
    assert_eq!(e[0]["action"], "cast");
    assert!(o.modern.held.is_none());
    o.slots[0] = 5;
    let e = request(&mut o, json!({"action":"aim-begin"}), &[]);
    request(
        &mut o,
        json!({"action":"aim-cancel","eventId":e[0]["eventId"]}),
        &[],
    );
    assert!(o.shots.iter().all(|s| s.item != 5));
}

#[test]
fn school_non_limit_item_keeps_the_missile_after_aim_cancel_and_cast() {
    let mut o = owner();
    o.config.license_exam = serde_json::from_value(json!({
        "id":"04", "type":1, "parameters":{"nonLimitItem":"true"}
    }))
    .unwrap();
    o.slots[0] = 7;
    let aim = request(&mut o, json!({"action":"aim-begin"}), &[]);
    assert_eq!(aim[0]["action"], "aim");
    assert_eq!(aim[0]["slots"], json!([7, -1]));
    request(
        &mut o,
        json!({"action":"aim-cancel","eventId":aim[0]["eventId"]}),
        &[],
    );
    assert_eq!(o.slots, [7, -1]);
    let aim = request(&mut o, json!({"action":"aim-begin"}), &[]);
    let cast = request(
        &mut o,
        json!({"action":"aim-release","eventId":aim[0]["eventId"],"targetId":"enemy"}),
        &[],
    );
    assert_eq!(cast[0]["action"], "cast");
    assert_eq!(cast[0]["item"], 7);
    assert_eq!(cast[0]["slots"], json!([7, -1]));
    assert_eq!(o.shots.len(), 1);
}
#[test]
fn equipment_conversions_and_coins_keep_draw_order() {
    let mut o = owner();
    o.diagnostic.as_mut().unwrap()[0].equipment =
        serde_json::from_value(json!({"kart":2})).unwrap();
    o.config.rules.weights.insert(
        "individual".into(),
        serde_json::from_value(json!([{"id":0,"highrank":1}])).unwrap(),
    );
    o.config.rules.acquisition = serde_json::from_value(json!({
        "cloudTransforms": {
            "themes":{"ice":{"1":{"item":1,"probability":100}}},
            "karts":{"2":{"item":43,"probability":100}}
        },
        "transforms":{"karts":{"1":{"2":{"item":8,"probability":100}}}}
    }))
    .unwrap();
    o.config.rules.capabilities =
        serde_json::from_value(json!({"kart":{"2":{"lucciItemCube":100}}})).unwrap();
    o.config.rules.coins = serde_json::from_value(json!({"amounts":{"cube":5}})).unwrap();
    o.config.cloud_theme = "ice".into();
    let e = request(
        &mut o,
        json!({"action":"collect","cube":0}),
        &[0., 0., 0., 0.],
    );
    assert_eq!(e[0]["item"], 8);
    assert_eq!(n(&e[0]["bonuses"], "local"), 5.);
}
#[test]
fn authored_cube_ordinals_are_not_vector_indices() {
    let mut o = owner();
    o.config.license_exam = serde_json::from_value(json!({"id":"31"})).unwrap();
    o.config.cube_ordinals = serde_json::from_value(json!([5])).unwrap();
    assert_eq!(o.weights(0).unwrap().0[0].id, 5);
    o.config.license_exam = serde_json::from_value(json!({"id":"34"})).unwrap();
    o.config.cube_ordinals = serde_json::from_value(json!([3, 9])).unwrap();
    assert_eq!(o.weights(0).unwrap().0[0].id, 11);
    assert_eq!(o.weights(1).unwrap().0[0].id, 7);
    let mut world = TestContext::default();
    for (cube, ordinal) in [
        (0, json!(3)),
        (1, json!(9)),
        (2, Value::Null),
        (-1, Value::Null),
    ] {
        assert_eq!(
            o.command(&mut world, &json!({"op":"cube-ordinal","cube":cube}))
                .unwrap(),
            ordinal
        );
    }
}
#[test]
fn multiple_mine_placements_skip_only_missed_rays() {
    let mut o = owner();
    o.slots[0] = 17;
    let e = request(
        &mut o,
        json!({"action":"use","placements":[[6.,0.,0.],null,[-6.,0.,0.]]}),
        &[],
    );
    assert_eq!(e.len(), 2);
    assert_eq!(e[0]["position"], json!([6., 0., 0.]));
    assert_eq!(e[1]["position"], json!([-6., 0., 0.]));
    assert_eq!(o.shots.len(), 2);
}
#[test]
fn trap_placement_rejects_the_whole_batch_before_consumption() {
    let mut world = TestContext::default();
    for (item, placements) in [
        (17, json!([[1, 0, 0], null, [163, 0, 0]])),
        (45, json!([null, null])),
        (45, json!([null, [1, 2], null])),
        (37, json!([null, [105, 0, 0]])),
        (46, json!([[102, 0, 0]])),
    ] {
        let mut o = owner();
        o.slots[0] = item;
        let result = o.command(
            &mut world,
            &json!({"op":"begin","kind":"request","args":{
                "roomId":"story","raceId":"story","action":"use","placements":placements,
                "placementBasis":[1,0,0,0,1,0,0,0,1]
            }}),
        );
        assert_eq!(result.unwrap_err(), "INVALID_ITEM_POSITION", "{item}");
        assert_eq!(o.slots[0], item);
        assert!(o.shots.is_empty());
    }
}

#[test]
fn oil_placement_keeps_radius_boundary_and_missed_ray_event() {
    for (site, action, count) in [(json!([101, 0, 0]), "cast", 1), (Value::Null, "misfire", 0)] {
        let mut o = owner();
        o.slots[0] = 46;
        let events = request(
            &mut o,
            json!({"action":"use", "placements":[site],
            "placementBasis":[1,0,0,0,1,0,0,0,1]}),
            &[],
        );
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["action"], action);
        assert_eq!(
            events[0]["position"][0].as_f64(),
            Some(if count == 1 { 101. } else { 0. })
        );
        assert_eq!(o.shots.len(), count);
        assert_eq!(o.slots[0], -1);
    }
}

#[test]
fn license_mines_arm_separately_and_keep_player_team_contact_scope() {
    let mut o = owner();
    o.config.license_exam = serde_json::from_value(json!({"id":"42"})).unwrap();
    o.config.scenario_handle = 1;
    o.modern.license_traps_initialized = true;
    o.config.players =
        serde_json::from_value(json!([{"id":"local"},{"id":"enemy","team":1,"actor":2}])).unwrap();
    o.config
        .rules
        .definitions
        .get_mut(&"17".to_string())
        .unwrap()
        .states[2]
        .size = 2.0;
    let players = o.diagnostic.as_mut().unwrap();
    players[0].team = Some(0);
    players[0].position = [6., 0., 0.];
    players[1].team = Some(1);
    let mut partner = players[0].clone();
    partner.id = "ai-0".into();
    partner.position = [-6., 0., 0.];
    players.push(partner);
    let mut task = NativeTask::Roads(Roads {
        cursor: 1,
        phase: RoadPhase::Emit {
            item: 17,
            positions: [[6., 0., 0.], [0., 0., 0.], [-6., 0., 0.]].into(),
        },
    });
    let mut world = TestContext::default();
    let context = &mut world;
    for (index, x) in [6., 0., -6.].into_iter().enumerate() {
        let mut entropy = rules::Entropy {
            values: &[],
            cursor: 0,
        };
        let modern::Step::Event(args) = o
            .native_step(
                context,
                &mut task,
                &mut entropy,
                &OpaqueReply::retain(&Value::Null),
            )
            .unwrap()
        else {
            panic!("expected a mine cast")
        };
        assert_eq!(args.action, StoryAction::Cast);
        assert_eq!(args.position, [x, 0., 0.]);
        assert_eq!(args.event_id, (index + 1) as f64);
        o.sequence += 1;
    }
    assert!(update(&mut o, 99, &[]).is_empty());
    let hits = update(&mut o, 100, &[]);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0]["targets"], json!(["local"]));
    assert_eq!(hits[0]["eventId"], json!(1.));
    assert_eq!(hits[1]["targets"], json!(["ai-0"]));
    assert_eq!(hits[1]["eventId"], json!(3.));
    assert_eq!(o.shots.len(), 1);
    assert!(update(&mut o, 1100, &[]).is_empty());
    assert!(o.shots.is_empty());
}
#[test]
fn a_single_mine_cannot_hit_two_karts_in_the_same_frame() {
    for (item, active, target) in [
        (17, true, "local"),
        (45, true, "local"),
        (17, false, "enemy"),
    ] {
        let mut o = owner();
        o.slots[0] = item;
        o.diagnostic.as_mut().unwrap()[0].active = Some(active);
        let cast = request(
            &mut o,
            json!({"action":"use","placements":[null,[0.,0.,0.],null]}),
            &[],
        );
        assert_eq!(cast.len(), 1);
        let hit = update(&mut o, 100, &[]);
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0]["eventId"], cast[0]["eventId"]);
        assert_eq!(hit[0]["targets"], json!([target]));
        assert!(update(&mut o, 101, &[]).is_empty());
    }
}
fn license_trap_world(tag: &str) -> (Owner, TestContext) {
    let mut world = TestContext::default();
    let fleet = crate::scenario_ai::test_fixtures::license_trap_fixture(&mut world.world, tag);
    world.scenario = Some(fleet);
    let mut o = owner();
    o.config.license_exam = serde_json::from_value(json!({"id":"42"})).unwrap();
    o.config.scenario_handle = 1;
    o.config.players = serde_json::from_value(json!([{"id":"local"},{"id":"ai-0","team":0,"actor":1},{"id":"ai-1","team":1,"actor":2},{"id":"ai-2","team":1,"actor":3}])).unwrap();
    for (id, name) in [
        (1, "darkCloud"),
        (8, "banana"),
        (17, "mine"),
        (25, "forceZone"),
    ] {
        o.config
            .rules
            .definitions
            .get_mut(&id.to_string())
            .unwrap()
            .name = Some(name.into());
        o.config
            .rules
            .definitions
            .get_mut(&id.to_string())
            .unwrap()
            .states[0]
            .life = 500.0;
    }
    (o, world)
}
#[test]
fn p3563_school_team_admits_teammate_routes_without_casting_for_the_local_driver() {
    let (mut owner, mut world) = license_trap_world("event:trap1");
    let command = json!({"op":"license-accepts-surface","surface":"event:trap1"});
    assert_eq!(owner.command(&mut world, &command).unwrap(), json!(false));
    owner.config.license_exam =
        serde_json::from_value(json!({"id":"42","recordId":"school-26"})).unwrap();
    for tag in ["event:trap1", "event:banana1", "event:boostAI1", "boostAI2"] {
        let admission = json!({"op":"license-accepts-surface","surface":tag});
        assert_eq!(owner.command(&mut world, &admission).unwrap(), json!(true));
        let local_event = json!({"op":"license-surface","tag":format!("{tag}:in:next"),"phase":2});
        assert_eq!(
            owner.command(&mut world, &local_event).unwrap(),
            json!({"accepted":true,"events":[]})
        );
    }
    assert!(owner.shots.is_empty());
}

#[test]
fn p3563_school_team_cube_weights_follow_the_authored_box_ordinals() {
    let (mut owner, _) = license_trap_world("event:trap1");
    for (id, name) in [(7, "rocket"), (9, "waterbomb"), (11, "angel"), (12, "emp")] {
        owner
            .config
            .rules
            .definitions
            .get_mut(&id.to_string())
            .unwrap()
            .name = Some(name.into());
    }
    owner.config.cube_ordinals = vec![Some(5), Some(2), Some(3), Some(6)];
    owner.config.license_exam =
        serde_json::from_value(json!({"id":"42","recordId":"school-26"})).unwrap();
    for (index, item) in [7, 11, 9, 7].into_iter().enumerate() {
        assert_eq!(
            json!(owner.weights(index).unwrap().0),
            json!([CubeWeight::authored(item, true)])
        );
    }
    owner.config.license_exam =
        serde_json::from_value(json!({"id":"34","recordId":"school-15"})).unwrap();
    assert_eq!(
        json!(owner.weights(0).unwrap().0),
        json!([CubeWeight::authored(11, true)])
    );
    assert_eq!(owner.weights(3).unwrap().fixed_item(), Some(12));
}

#[test]
fn license_traps_draw_four_owners_and_use_projected_item_states() {
    let (mut o, mut world) = license_trap_world("trap1");
    for (roll, item, count) in [(0., 8, 1), (0.4, 25, 1), (0.8, 17, 3)] {
        let cast = run_with_world(
            &mut o,
            &mut world,
            "roads",
            json!({}),
            &[0.9, 0., 0., 0., roll],
        );
        assert_eq!(cast.len(), count);
        assert!(cast
            .iter()
            .all(|event| event["item"] == item && event["playerId"] == "ai-2"));
        assert!(o
            .shots
            .iter()
            .all(|shot| shot.due == 500. && shot.until == 1500.));
        assert!(o.shots.iter().all(|shot| shot.position[2].abs() < 1e-5));
        assert!(run_with_world(&mut o, &mut world, "roads", json!({}), &[]).is_empty());
        o.command(&mut world, &json!({"op":"license-reset"}))
            .unwrap();
        world.scenario_command(&json!({"op":"reset"})).unwrap();
        world.scenario_command(&json!({"op":"initialize"})).unwrap();
    }
}
#[test]
fn story_npc_uses_its_route_owner_for_ground_placements() {
    let (mut o, mut world) = license_trap_world("trap1");
    o.config.license_exam = None;
    let actor = &mut o.diagnostic.as_mut().unwrap()[1];
    actor.id = "ai-2".into();
    actor.route_actor = Some(3);
    actor.position = [70., 70., 70.];
    for (item, count) in [(8, 1), (17, 3)] {
        let events = run_with_world(
            &mut o,
            &mut world,
            "npc",
            json!({
                "actorId":"ai-2","targetId":"local","item":item
            }),
            &[],
        );
        assert_eq!(events.len(), count);
        assert!(events
            .iter()
            .all(|event| event["item"] == item
                && finite3(&event["position"]).unwrap()[2].abs() < 1e-5));
    }
}
#[test]
fn license_scripted_black_clouds_cast_and_cloud70_is_once_per_attempt() {
    let (mut o, mut world) = license_trap_world("trap4");
    let cast = run_with_world(
        &mut o,
        &mut world,
        "roads",
        json!({}),
        &[0., 0., 0., 0.9, 0.99],
    );
    assert_eq!(cast.len(), 1);
    assert_eq!(cast[0]["item"], 1);
    assert_eq!(cast[0]["playerId"], "ai-2");
    assert!(
        o.shots.is_empty(),
        "visibility-only cloud never becomes a ground hit"
    );

    o.config.license_exam = serde_json::from_value(json!({"id":"41"})).unwrap();
    let tag =
        json!({"op":"license-surface","tag":"cloud70:in:next","phase":2,"position":[100,100,100]});
    let cloud = o.command(&mut world, &tag).unwrap();
    let event = &cloud["events"][0];
    assert_eq!(event["action"], "cast");
    assert_eq!(event["item"], 1);
    let frame = core::in_world(&mut world.world, || core::route::sample_ahead(0, 0., 0))
        .unwrap()
        .unwrap();
    let origin = [frame[0], -frame[2], frame[1]];
    assert!((distance(finite3(&event["position"]).unwrap(), origin) - 70.).abs() < 1e-4);
    o.now += 1.;
    assert_eq!(o.command(&mut world, &tag).unwrap()["events"], json!([]));
    o.command(&mut world, &json!({"op":"license-reset"}))
        .unwrap();
    assert_eq!(o.command(&mut world, &tag).unwrap()["events"][0]["item"], 1);
}
#[test]
fn water_bombs_use_route_and_devils_only_preaffect() {
    let mut o = owner();
    o.slots[0] = 9;
    let e = request(&mut o, json!({"action":"use"}), &[]);
    assert_eq!(e[0]["position"], json!([200., 0., 0.]));
    o.slots[0] = 2;
    request(&mut o, json!({"action":"use"}), &[]);
    assert_eq!(o.shots.last().unwrap().due, 40.);
}
#[test]
fn expired_spatial_shots_cannot_hit_on_late_update() {
    let mut o = owner();
    o.slots[0] = 8;
    request(&mut o, json!({"action":"use","position":[0,0,0]}), &[]);
    assert!(update(&mut o, 1100, &[]).is_empty());
    assert!(o.shots.is_empty());
}
#[test]
fn protection_summary_follows_live_instances_after_hits_and_expiry() {
    let mut o = owner();
    o.modern.protect("enemy".into(), 10, 41., 0., 1000.);
    o.modern.protect("enemy".into(), 18, 42., 0., 500.);
    o.modern.protect("enemy".into(), 11, 43., 0., 800.);
    assert_eq!(o.snapshot()["shields"], json!([["enemy", 1000.]]));
    assert_eq!(&o.stats()[2..4], &[1., 1.]);

    o.slots[0] = 7;
    request(&mut o, json!({"action":"use","targetId":"enemy"}), &[]);
    let events = update(&mut o, 100, &[]);
    assert_eq!(n(&events[0]["defenseInstances"], "enemy"), 41.);
    assert_eq!(o.snapshot()["shields"], json!([["enemy", 500.]]));
    assert_eq!(o.snapshot()["angels"], json!([["enemy", 800.]]));
    assert!(update(&mut o, 500, &[]).is_empty());
    assert_eq!(o.snapshot()["shields"], json!([]));
    assert_eq!(&o.stats()[2..4], &[0., 1.]);
    assert!(update(&mut o, 800, &[]).is_empty());
    assert_eq!(o.snapshot()["angels"], json!([]));
    assert_eq!(&o.stats()[2..4], &[0., 0.]);
}

#[test]
fn protections_consume_registered_instance_in_order() {
    let mut o = owner();
    o.modern.protect("enemy".into(), 18, 44., 0., 1000.);
    o.modern.protect("enemy".into(), 11, 45., 0., 1000.);
    o.slots[0] = 7;
    request(&mut o, json!({"action":"use","targetId":"enemy"}), &[]);
    let e = update(&mut o, 100, &[]);
    assert_eq!(e[0]["action"], "blocked");
    assert_eq!(e[0]["defenses"]["enemy"], 18);
    assert_eq!(n(&e[0]["defenseInstances"], "enemy"), 44.);
    assert_eq!(o.modern.protection_count(), 1);
}
#[test]
fn ufo_does_not_consume_ordinary_shield() {
    let mut o = owner();
    o.modern.protect("enemy".into(), 10, 2., 0., 1000.);
    o.slots[0] = 3;
    request(&mut o, json!({"action":"use"}), &[]);
    let e = update(&mut o, 100, &[]);
    assert_eq!(e[0]["action"], "hit");
    assert_eq!(o.modern.protection_count(), 1);
}
#[test]
fn map_contact_emits_instance_and_coin_phase() {
    let mut o = owner();
    request(
        &mut o,
        json!({"action":"layout","mapItems":[{"item":17,"position":[0,0,0],"radius":5}]}),
        &[],
    );
    o.modern.protect("local".into(), 10, 9., 0., 1000.);
    let e = request(&mut o, json!({"action":"map-contact","mapItem":0}), &[]);
    assert_eq!(e[0]["mapItem"], 0);
    assert_eq!(e[0]["action"], "blocked");
    assert_eq!(n(&e[0]["defenseInstances"], "local"), 9.);
    assert!(o.modern.protection_count() == 0);
}
#[test]
fn map_layout_decodes_integral_ids_and_checks_full_distance_before_defense() {
    let mut o = owner();
    request(
        &mut o,
        json!({"action":"layout","mapItems":[
            {"item":25.0,"position":[0,0,0],"radius":8}
        ]}),
        &[],
    );
    o.modern.protect("local".into(), 10, 9., 0., 1000.);
    let args = json!({"roomId":"story","raceId":"story","action":"map-contact","mapItem":0});
    o.diagnostic.as_mut().unwrap()[0].position = [8., 0., 1.];
    let rejected = o.command(
        &mut TestContext::default(),
        &json!({"op":"begin","kind":"request","args":args}),
    );
    assert_eq!(rejected.unwrap_err(), "ITEM_MAP_UNAVAILABLE");
    assert!(o.modern.map_ready.is_empty());
    o.diagnostic.as_mut().unwrap()[0].position = [8., 0., 0.];
    let events = request(&mut o, args, &[]);
    assert_eq!(events[0]["defenseInstances"]["local"], 9.);
}

#[test]
fn map_contact_reads_the_resident_scene_position() {
    use openkart_simulation::app_runtime as core;

    let mut world = TestContext::default();
    let scene = core::in_world(&mut world.world, || {
        let scene = core::batch(&[39], &[1., 0., 0., 0., 0., 1.]).unwrap()[0] as u32;
        let matrix = [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 20., 0., 0., 1.,
        ];
        core::buffer(4, 6, scene, 0, 16, Some(&matrix)).unwrap();
        scene
    });
    let mut o = owner();
    run_with_world(
        &mut o,
        &mut world,
        "request",
        json!({
            "roomId":"story", "raceId":"story", "action":"layout", "mapItems":[{"item":25,"position":[0,0,0],"radius":3}]
        }),
        &[],
    );
    o.config.map_sources = vec![Some(MapItemBinding { scene, node: 0 })];
    let contact = json!({"roomId":"story","raceId":"story","action":"map-contact","mapItem":0});
    o.diagnostic.as_mut().unwrap()[0].position = [20., 0., 0.];
    let events = run_with_world(&mut o, &mut world, "request", contact, &[]);
    assert_eq!(events[0]["action"], "hit");
    assert_eq!(events[0]["position"], json!([20., 0., 0.]));
}
#[test]
fn early_escape_retains_map_identity_and_infection_lock() {
    let mut o = owner();
    o.remember_hit("local", 29, 7., Some(2));
    update(&mut o, 500, &[]);
    let e = request(
        &mut o,
        json!({"action":"escape","item":29,"eventId":7,"strokes":11}),
        &[],
    );
    assert_eq!(e[0]["mapItem"], 2);
    assert_eq!(n(&e[0], "eventId"), 7.);
    assert!(o.modern.hits.is_empty());
    assert!(o.modern.blocked(3499.));
    assert!(!o.modern.blocked(3500.));
}
#[test]
fn balloon_and_received_gift_events_are_authoritative() {
    let mut o = owner();
    o.diagnostic.as_mut().unwrap()[0].equipment =
        serde_json::from_value(json!({"balloon":1,"kart":2})).unwrap();
    o.config.rules.gear =
        serde_json::from_value(json!({"balloon":{"1":{"probability":100,"effect":1}}})).unwrap();
    o.config.rules.gear_definitions = serde_json::from_value(
        json!({"balloon":{"states":[{"name":"Affect","life":10},{"name":"Reborn","life":20}]}}),
    )
    .unwrap();
    o.config.rules.fired_gains =
        serde_json::from_value(json!({"7":{"2":{"item":10,"probability":100}}})).unwrap();
    run(
        &mut o,
        "npc",
        json!({"actorId":"enemy","targetId":"local","item":7}),
        &[],
    );
    let e = update(&mut o, 100, &[0., 0.5, 0.]);
    assert_eq!(e[0]["gear"]["local"]["lucci"], 3);
    assert_eq!(e[1]["action"], "gain");
    assert_eq!(e[1]["slotReadyAt"], json!([600., 0.]));
}
#[test]
fn rolling_events_keep_basis_and_hit_each_actor_once() {
    let mut o = owner();
    o.slots[0] = 19;
    let e = request(
        &mut o,
        json!({"action":"use","position":[0,0,0],"rolling":[0,0,0,1,0,0,0,1,0,0,0,1,0],"rollingEnd":[1,0,0,0,1,0,0,0,1]}),
        &[],
    );
    assert_eq!(e[0]["rolling"].as_array().unwrap().len(), 13);
    assert_eq!(e[0]["rollingEnd"].as_array().unwrap().len(), 9);
    assert_eq!(
        update(&mut o, 100, &[])[0]["targets"],
        json!(["local", "enemy"])
    );
    assert!(update(&mut o, 101, &[]).is_empty());
}
#[test]
fn rolling_gift_resumes_before_the_next_shot_and_keeps_contact_history() {
    let mut o = owner();
    o.slots[0] = 19;
    o.diagnostic.as_mut().unwrap()[0].equipment =
        serde_json::from_value(json!({"kart":3})).unwrap();
    o.config.rules.fired_gains =
        serde_json::from_value(json!({"19":{"3":{"probability":100,"item":10}}})).unwrap();
    request(
        &mut o,
        json!({"action":"use","position":[0,0,0],
        "rolling":[0,0,0,1,0,0,0,1,0,0,0,1,0],"rollingEnd":[1,0,0,0,1,0,0,0,1]}),
        &[],
    );
    run(
        &mut o,
        "npc",
        json!({"actorId":"enemy","targetId":"local","item":7}),
        &[],
    );
    let events = update(&mut o, 100, &[0.]);
    let actions: Vec<_> = events.iter().map(|e| s(e, "action")).collect();
    assert_eq!(actions, ["hit", "gain", "hit"]);
    assert_eq!(events[1]["slotReadyAt"], json!([600., 0.]));
    assert_eq!(events[2]["item"], 7);
    assert_eq!(o.shots.len(), 1);
    assert_eq!(o.shots[0].item, 19);
    assert!(update(&mut o, 101, &[]).is_empty());
    assert!(update(&mut o, 1100, &[]).is_empty());
    assert!(o.shots.is_empty());
}

#[test]
fn siren_contact_uses_real_boxes_and_instance() {
    let mut o = owner();
    o.slots[0] = 24;
    request(&mut o, json!({"action":"use"}), &[]);
    o.modern.protect("enemy".into(), 18, 88., 0., 1000.);
    let e = request(
        &mut o,
        json!({"action":"siren-contact","eventId":1,"targetId":"enemy"}),
        &[],
    );
    assert_eq!(e[0]["action"], "blocked");
    assert_eq!(n(&e[0]["defenseInstances"], "enemy"), 88.);
}
#[test]
fn water_mine_explodes_then_remembers_each_contact() {
    let mut o = owner();
    o.slots[0] = 37;
    request(
        &mut o,
        json!({"action":"use","placements":[[0,0,0],null]}),
        &[],
    );
    let e = update(&mut o, 100, &[]);
    assert_eq!(e[0]["action"], "explode");
    assert_eq!(e[1]["targets"], json!(["local", "enemy"]));
    assert!(update(&mut o, 101, &[]).is_empty());
    assert!(update(&mut o, 300, &[]).is_empty());
    assert!(o.shots.is_empty());
}
#[test]
fn area_ufo_refreshes_child_at_transport_cadence_and_emp_cancels() {
    let mut o = owner();
    o.slots[0] = 26;
    request(&mut o, json!({"action":"use"}), &[]);
    let e = update(&mut o, 100, &[]);
    assert_eq!(e.len(), 2);
    assert_eq!(e[1]["areaUfo"], true);
    assert_eq!(e[1]["targets"], json!(["local"]));
    assert!(update(&mut o, 150, &[]).is_empty());
    assert_eq!(update(&mut o, 200, &[])[0]["areaUfo"], true);
    o.slots[0] = 12;
    request(&mut o, json!({"action":"use"}), &[]);
    assert!(!o.modern.areas.is_empty());
    o.cancel_ufo(&["enemy".into()]);
    assert!(o.modern.areas.is_empty());
    assert!(update(&mut o, 300, &[]).is_empty());
}
#[test]
fn passive_resistance_still_gives_received_gift() {
    let mut o = owner();
    o.diagnostic.as_mut().unwrap()[0].equipment =
        serde_json::from_value(json!({"pet":2,"kart":3})).unwrap();
    o.config.rules.capabilities =
        serde_json::from_value(json!({"pet":{"2":{"rocket":100}}})).unwrap();
    o.config.rules.fired_gains =
        serde_json::from_value(json!({"7":{"3":{"probability":100,"item":10}}})).unwrap();
    run(
        &mut o,
        "npc",
        json!({"actorId":"enemy","targetId":"local","item":7}),
        &[],
    );
    let e = update(&mut o, 100, &[0., 0.]);
    assert_eq!(e[0]["action"], "blocked");
    assert_eq!(e[0]["responses"]["local"]["phase"], "SpecialShield");
    assert_eq!(e[1]["action"], "gain");
}
#[test]
fn native_map_response_precedes_received_gift() {
    let mut o = owner();
    o.diagnostic.as_mut().unwrap()[0].equipment =
        serde_json::from_value(json!({"kart":3})).unwrap();
    o.config.rules.fired_gains =
        serde_json::from_value(json!({"17":{"3":{"probability":100,"item":10}}})).unwrap();
    request(
        &mut o,
        json!({"action":"layout","mapItems":[{"item":17,"position":[0,0,0],"radius":5}]}),
        &[],
    );
    let e = request(&mut o, json!({"action":"map-contact","mapItem":0}), &[0.]);
    assert_eq!(e[0]["action"], "hit");
    assert_eq!(e[1]["action"], "gain");
}
#[test]
fn legacy_event_serialization_retains_extension_values_and_presence_rules() {
    let mut authority = owner();
    let mut world = TestContext::default();
    let input = json!({
        "op":"event",
        "action":"legacy-preview",
        "item":4.5,
        "targets":["local",null,42],
        "owner":{"launcher":"none","anchorPlayerId":"local"},
        "eventId":11,
        "defenses":{},
        "gear":{"local":{"kind":"extension","ratio":-0.0}},
        "responses":{},
        "bonuses":{},
        "defenseInstances":{},
        "mapItem":"compatibility-id",
        "placementBasis":null,
        "rolling":[],
        "rollingEnd":[null,"retained",-0.0],
        "areaUfo":"true",
        "ignoredField":true,
    });
    let output = authority.command(&mut world, &input).unwrap();
    let expected = json!({
        "type":"p872-item","roomId":"story","raceId":"story","playerId":null,
        "stageSource":input["owner"],"sequence":1,"atMs":0.0,"attemptSlotChangerCount":null,
        "slots":[-1,-1],"slotReadyAt":[0.0,0.0],"action":"legacy-preview","item":-1,
        "targets":input["targets"],"position":[0.0,0.0,0.0],"cube":-1,"eventId":11.0,
        "defenses":{},"gear":input["gear"],"mapItem":input["mapItem"],
        "rolling":[],"rollingEnd":input["rollingEnd"],
    });
    assert_eq!(output.to_string(), expected.to_string());

    let output = authority
        .command(&mut world, &json!({"op":"event","areaUfo":true}))
        .unwrap();
    assert_eq!(output["areaUfo"], true);
    assert_eq!(output["playerId"], "local");
    assert_eq!(output["sequence"], 2);
}

#[test]
fn p3563_school_item_change_uses_one_card_and_restores_the_single_slot() {
    let mut authority = owner();
    authority.config.license_exam = serde_json::from_value(json!({
        "id":"16","recordId":"school-19","type":1,
        "parameters":{"itemslot0":"timeBomb","changeItem":"magnet"}
    }))
    .unwrap();
    authority
        .config
        .rules
        .definitions
        .get_mut("13")
        .unwrap()
        .name = Some("timeBomb".into());
    authority.attempt_slot_changer_allowance = Some(1);
    let mut world = TestContext::default();
    authority
        .command(&mut world, &json!({"op":"license-reset"}))
        .unwrap();
    assert_eq!(authority.slots, [13, -1]);
    assert_eq!(authority.slot_changer_count, Some(1));
    assert_eq!(
        authority.license_flags(&world).unwrap().item_changed,
        Some(false)
    );
    let swapped = request(&mut authority, json!({"action":"reorder"}), &[]);
    assert_eq!(swapped[0]["slots"], json!([13, -1]));
    let changed = request(&mut authority, json!({"action":"change-school-item"}), &[]);
    assert_eq!(changed[0]["slots"], json!([5, -1]));
    assert_eq!(changed[0]["attemptSlotChangerCount"], 0);
    let flags = authority.license_flags(&world).unwrap();
    assert_eq!(flags.item_changed, Some(true));
    assert_eq!(flags.slots_reordered, None);
    let repeat = request(&mut authority, json!({"action":"change-school-item"}), &[]);
    assert_eq!(repeat[0]["slots"], json!([5, -1]));
    assert_eq!(repeat[0]["attemptSlotChangerCount"], 0);
    authority
        .command(&mut world, &json!({"op":"license-reset"}))
        .unwrap();
    assert_eq!(authority.slots, [13, -1]);
    assert_eq!(authority.slot_changer_count, Some(1));
    assert_eq!(
        authority.license_flags(&world).unwrap().item_changed,
        Some(false)
    );
}

#[test]
fn p3563_school_devil_uses_authored_sequence_and_resets() {
    for (record, first) in [("school-14", "devil"), ("school-25", "devil0")] {
        let mut authority = owner();
        authority.config.license_exam =
            serde_json::from_value(json!({"id":"21","recordId":record})).unwrap();
        authority
            .config
            .rules
            .definitions
            .get_mut("2")
            .unwrap()
            .name = Some("devil".into());
        let mut world = TestContext::default();
        let mut enter = |authority: &mut Owner, name: &str| {
            authority.now += 50.;
            authority.command(&mut world, &json!({
                "op":"license-surface","tag":format!("event:{name}:in:next"),"phase":2,"position":[0,0,0]
            })).unwrap()["events"].clone()
        };
        assert_eq!(enter(&mut authority, "devil1"), json!([]));
        let first_event = enter(&mut authority, first);
        assert_eq!(first_event[0]["item"], 2);
        assert_eq!(first_event[0]["stageSource"]["anchorPlayerId"], "local");
        assert_eq!(enter(&mut authority, first), json!([]));
        if record == "school-25" {
            assert_eq!(enter(&mut authority, "devil2"), json!([]));
            assert_eq!(enter(&mut authority, "devil1")[0]["item"], 2);
            assert_eq!(enter(&mut authority, "devil2")[0]["item"], 2);
        }
        assert_eq!(
            authority.license_flags(&world).unwrap().devil_encountered,
            Some(true)
        );
        authority
            .command(&mut world, &json!({"op":"license-reset"}))
            .unwrap();
        assert_eq!(
            authority.license_flags(&world).unwrap().devil_encountered,
            Some(false)
        );
        assert!(authority.shots.is_empty());
    }
}

#[test]
fn surface_attacks_have_no_rider_launcher() {
    for (exam, tag, item, name) in [
        ("12", "event:waterfly", 8, "waterfly"),
        ("21", "event:devil", 2, "devil"),
        ("23", "event:waterbomb", 9, "waterbomb"),
        ("23", "event:waterfly", 8, "waterfly"),
        ("41", "devil0", 2, "devil"),
    ] {
        let mut wire_owner = owner();
        let mut owner = owner();
        owner.config.license_exam = serde_json::from_value(json!({"id":exam})).unwrap();
        owner
            .config
            .rules
            .definitions
            .get_mut(&item.to_string())
            .unwrap()
            .name = Some(name.into());
        let mut world = TestContext::default();
        let cast = owner.command(&mut world, &json!({
            "op":"license-surface","tag":format!("{tag}:in:next"),"phase":2,"position":[0,0,0]
        })).unwrap();
        let source = json!({"launcher":"none","anchorPlayerId":"local"});
        let expected = wire_owner
            .command(
                &mut world,
                &json!({
                    "op":"event", "action":"cast", "item":item, "targets":["local"],
                    "position":[0,0,0], "cube":-1, "eventId":1, "owner":source
                }),
            )
            .unwrap();
        assert_eq!(cast["events"], json!([expected]));
        assert!(cast["events"][0]["playerId"].is_null());
        assert_eq!(cast["events"][0]["stageSource"], source);
        assert_eq!(cast["events"][0]["targets"], json!(["local"]));
        assert_eq!(serde_json::to_value(&owner.shots[0].owner).unwrap(), source);
    }
}

#[test]
fn p3563_shield_lesson_latches_only_the_defense_receipt_and_resets() {
    for shield in [false, true] {
        let mut owner = owner();
        owner.config.license_exam = serde_json::from_value(json!({
            "id":"12", "recordId":"school-9", "type":1, "parameters":{"itemslot0":"shield"}
        }))
        .unwrap();
        for (id, name) in [(4, "waterFly"), (10, "shield")] {
            owner
                .config
                .rules
                .definitions
                .get_mut(&id.to_string())
                .unwrap()
                .name = Some(name.into());
        }
        let mut context = TestContext::default();
        owner
            .command(&mut context, &json!({"op":"license-reset"}))
            .unwrap();
        owner.now = 1000.;
        let trigger = json!({"op":"license-surface","tag":"event:waterfly:in:next","phase":2,"position":[0,0,0]});
        let cast = owner.command(&mut context, &trigger).unwrap();
        assert_eq!(cast["events"][0]["item"], 4);
        owner.now = 1050.;
        assert_eq!(
            owner.command(&mut context, &trigger).unwrap()["events"],
            json!([])
        );
        if shield {
            let use_event = request(&mut owner, json!({"action":"use"}), &[]);
            assert_eq!(use_event[0]["item"], 10);
        }
        assert_eq!(
            owner.license_flags(&context).unwrap().shield_blocked,
            Some(false)
        );
        let result = update(&mut owner, 1101, &[]);
        assert!(result
            .iter()
            .any(|event| event["action"] == if shield { "blocked" } else { "hit" }));
        assert_eq!(
            owner.license_flags(&context).unwrap().shield_blocked,
            Some(shield)
        );
        owner
            .command(&mut context, &json!({"op":"license-reset"}))
            .unwrap();
        assert_eq!(
            owner.license_flags(&context).unwrap().shield_blocked,
            Some(false)
        );
        assert_eq!(
            owner.command(&mut context, &trigger).unwrap()["events"][0]["item"],
            4
        );
    }
}

#[test]
fn l3_scripted_bomb_resolves_the_moving_victim() {
    let mut o = owner();
    o.config.license_exam = serde_json::from_value(json!({"id":"23"})).unwrap();
    o.config
        .rules
        .definitions
        .get_mut(&"9".to_string())
        .unwrap()
        .name = Some("waterbomb".into());
    let mut world = TestContext::default();
    let result=o.command(&mut world,&json!({"op":"license-surface","tag":"event:waterbomb:in:next","phase":2,"position":[0,0,0]})).unwrap();
    assert_eq!(result["events"][0]["action"], "cast");
    o.diagnostic.as_mut().unwrap()[0].position = [8., 0., 0.];
    let e = update(&mut o, 100, &[]);
    assert_eq!(e[0]["action"], "bomb-resolved");
    assert_eq!(e[0]["position"], json!([8., 0., 0.]));
    assert_eq!(e[1]["targets"], json!(["local"]));
}

#[test]
fn p3563_water_school_uses_five_start_route_landings_and_latches_the_ordered_fly() {
    let mut o = owner();
    o.config.license_exam =
        serde_json::from_value(json!({"id":"23", "recordId":"school-13"})).unwrap();
    for (id, name) in [("9", "waterBomb"), ("4", "waterFly")] {
        o.config.rules.definitions.get_mut(id).unwrap().name = Some(name.into());
    }
    let mut world = TestContext::default();
    core::in_world(&mut world.world, || {
        core::prepare();
        assert_eq!(
            openkart_simulation::track::track_configure(1, 2, 0, 0, 0, 0),
            0
        );
        core::buffer(3, 0, 0, 0, 8, Some(&[250., 0., 2., 0., 0., 0., 0., 0.])).unwrap();
        let frames = [
            0., 0., 0., 1., 0., 0., 0., 1., 0., 250., 0., 0., 1., 0., 0., 0., 1., 0.,
        ];
        core::buffer(3, 1, 0, 0, frames.len(), Some(&frames)).unwrap();
        openkart_simulation::track::native::initialize(0, [60., 0., 0.]).unwrap();
    });
    let trigger = |o: &mut Owner, world: &mut TestContext, tag, at| {
        o.license_surface_native(
            world,
            LicenseSurfaceInput {
                tag,
                phase: 2,
                position: [60., 0., 0.],
                stage: StageSurfaceSample {
                    at,
                    start_position: [5., 0., 0.],
                },
                driver: ItemDriver {
                    interaction: true,
                    scales: [1.; 3],
                },
            },
        )
        .unwrap()
    };
    let fly = "event:waterfly:in:next";
    let bomb = "event:waterbomb:in:next";
    assert!(trigger(&mut o, &mut world, fly, 1000.).is_empty());
    let casts = trigger(&mut o, &mut world, bomb, 1400.);
    assert_eq!(casts.len(), 5);
    for (i, (event, shot)) in casts.iter().zip(o.shots.iter()).enumerate() {
        assert_eq!(event.0.fields.item, 9);
        assert_eq!(event.0.header.at_ms, 1000. + 100. * i as f64);
        assert_eq!(shot.due, 1100. + 100. * i as f64);
        assert!((shot.position[0] - (105. + 20. * i as f64)).abs() < 0.00002);
        assert!(shot.area && shot.targets.is_empty());
    }
    assert_eq!(
        o.license_flags(&world).unwrap().water_sequence_entered,
        Some(false)
    );
    assert!(trigger(&mut o, &mut world, bomb, 1600.).is_empty());
    assert_eq!(trigger(&mut o, &mut world, fly, 1800.)[0].0.fields.item, 4);
    assert!(trigger(&mut o, &mut world, fly, 1900.).is_empty());
    assert_eq!(
        o.license_flags(&world).unwrap().water_sequence_entered,
        Some(true)
    );
    o.command(&mut world, &json!({"op":"license-reset"}))
        .unwrap();
    assert!(o.shots.is_empty());
    assert_eq!(
        o.license_flags(&world).unwrap().water_sequence_entered,
        Some(false)
    );
    assert_eq!(trigger(&mut o, &mut world, bomb, 2000.).len(), 5);
}
#[test]
fn l1_devil_surface_casts_once_per_attempt_instead_of_setting_permanent_steering() {
    let mut o = owner();
    o.config.license_exam = serde_json::from_value(json!({"id":"41"})).unwrap();
    o.config
        .rules
        .definitions
        .get_mut(&"2".to_string())
        .unwrap()
        .name = Some("devil".into());
    let mut world = TestContext::default();
    let cmd = json!({"op":"license-surface","tag":"devil0:in:next","phase":2,"position":[0,0,0]});
    let first = o.command(&mut world, &cmd).unwrap();
    assert_eq!(first["events"].as_array().unwrap().len(), 1);
    assert_eq!(o.shots[0].due, 40.);
    o.now = 10.;
    assert!(o.command(&mut world, &cmd).unwrap()["events"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(!o.steering);
}

#[test]
fn gold_rocket_firing_gift_is_only_rolled_for_misfire() {
    let mut o = owner();
    o.config.rules.firing_gains =
        serde_json::from_value(json!({"1":{"32":{"0":{"probability":100,"item":10}}}})).unwrap();
    o.slots[0] = 32;
    request(&mut o, json!({"action":"use","targetId":"enemy"}), &[]);
    assert_eq!(o.slots, vec![-1, -1]);
    o.slots[0] = 32;
    let e = request(&mut o, json!({"action":"use"}), &[0.]);
    assert_eq!(e[0]["action"], "misfire");
    assert_eq!(o.slots, vec![10, -1]);
}

#[test]
fn cube_inventory_is_committed_before_bonus_entropy_callback() {
    let mut o = owner();
    let mut world = TestContext::default();
    o.now = 1000.;
    o.config.rules.capabilities =
        serde_json::from_value(json!({"kart":{"0":{"lucciItemCube":100}}})).unwrap();
    o.config.rules.coins = serde_json::from_value(json!({"amounts":{"cube":5}})).unwrap();
    let first=o.command(&mut world,&json!({"op":"begin","kind":"request","args":{"roomId":"story","raceId":"story","action":"collect","cube":0}})).unwrap();
    assert_eq!(first["call"], "random");
    assert_eq!(o.slots, vec![-1, -1]);
    let bonus = o
        .command(
            &mut world,
            &json!({"op":"next","context":first["context"],"value":0.}),
        )
        .unwrap();
    assert_eq!(bonus["call"], "random");
    assert_eq!(bonus["total"], 100);
    assert_eq!(o.slots, vec![7, -1]);
    assert_eq!(o.modern.ready, vec![1500., 0.]);
    assert_eq!(o.snapshot()["eaten"], json!([[0, 4000.]]));
    let event = o
        .command(
            &mut world,
            &json!({"op":"next","context":bonus["context"],"value":0.}),
        )
        .unwrap();
    assert_eq!(event["call"], "event");
    assert_eq!(event["args"]["bonuses"]["local"], 5.);
}

#[test]
fn license_reset_clears_previous_attempt_authority_state() {
    let mut o = owner();
    let mut world = TestContext::default();
    request(&mut o, json!({"action":"collect","cube":0}), &[0.]);
    o.modern.hits.insert(
        "local".into(),
        rules::Hit {
            item: 4,
            event: 7.,
            at: 0.,
            life: 1000.,
            map: None,
        },
    );
    o.modern.map_ready.insert(0, 2000.);
    o.steering = true;
    o.command(&mut world, &json!({"op":"license-reset"}))
        .unwrap();
    assert!(o.modern.hits.is_empty() && o.modern.map_ready.is_empty());
    assert!(o.eaten.is_empty() && o.shots.is_empty() && !o.steering);
    assert!(o.modern.ready.iter().all(|v| *v == 0.));
}

#[test]
fn attempt_cards_reset_to_five_but_persistent_stock_does_not_refill() {
    let mut o = owner();
    let mut world = TestContext::default();
    o.attempt_slot_changer_allowance = Some(5);
    o.slot_changer_count = Some(5);
    request(
        &mut o,
        json!({"action":"layout","slotChangerCount":99}),
        &[],
    );
    o.slots = vec![7, 10];
    assert_eq!(
        o.license_flags(&world).unwrap().slots_reordered,
        Some(false)
    );
    for index in 0..5 {
        let e = request(
            &mut o,
            json!({"action":"reorder","transactionId":format!("attempt-{index}")}),
            &[],
        );
        assert_eq!(e[0]["transactionAccepted"], true);
        assert_eq!(o.license_flags(&world).unwrap().slots_reordered, Some(true));
    }
    assert_eq!(
        request(&mut o, json!({"action":"reorder"}), &[])[0]["action"],
        "sync"
    );
    o.command(&mut world, &json!({"op":"license-reset"}))
        .unwrap();
    assert_eq!(o.snapshot()["attemptSlotChangerCount"], 5);
    assert_eq!(
        o.license_flags(&world).unwrap().slots_reordered,
        Some(false)
    );
    assert_eq!(
        request(&mut o, json!({"action":"reorder"}), &[])[0]["action"],
        "sync"
    );
    assert_eq!(
        o.license_flags(&world).unwrap().slots_reordered,
        Some(false)
    );
    let mut stock = owner();
    request(
        &mut stock,
        json!({"action":"layout","slotChangerCount":1}),
        &[],
    );
    stock.slots = vec![7, 10];
    request(&mut stock, json!({"action":"reorder"}), &[]);
    assert_eq!(stock.license_flags(&world).unwrap().slots_reordered, None);
    stock
        .command(&mut world, &json!({"op":"reset-slots","initial":[7,10]}))
        .unwrap();
    request(
        &mut stock,
        json!({"action":"layout","slotChangerCount":99}),
        &[],
    );
    assert_eq!(stock.slot_changer_count, Some(0));
}

#[test]
fn reorder_receipt_reentry_and_retry_never_swap_or_charge_twice() {
    let mut o = owner();
    let mut world = TestContext::default();
    request(&mut o, json!({"action":"layout","slotChangerCount":2}), &[]);
    o.slots = vec![7, 10];
    let args =
        json!({"roomId":"story","raceId":"story","action":"reorder","transactionId":"stable-use"});
    let first = o
        .command(
            &mut world,
            &json!({"op":"begin","kind":"request","args":args}),
        )
        .unwrap();
    assert_eq!(first["call"], "event");
    let receipt = o
        .command(
            &mut world,
            &json!({"op":"event","action":"reorder","position":[0,0,0]}),
        )
        .unwrap();
    assert_eq!(receipt["transactionAccepted"], true);
    let replay = o
        .command(
            &mut world,
            &json!({"op":"begin","kind":"request","args":args}),
        )
        .unwrap();
    assert_eq!(replay["result"], receipt);
    assert_eq!(replay["done"], true);
    assert_eq!(n(&replay, "context"), n(&first, "context") + 1.);
    assert_eq!(o.next_context, n(&first, "context") as u64);
    assert_eq!(o.slots, vec![10, 7]);
    assert_eq!(o.slot_changer_count, Some(1));
    o.command(
        &mut world,
        &json!({"op":"next","context":first["context"],"value":receipt}),
    )
    .unwrap();
    assert_eq!(
        o.command(
            &mut world,
            &json!({"op":"item-receipt","transactionId":"stable-use"})
        )
        .unwrap(),
        true
    );
}

#[test]
fn team_rocket_rechecks_target_team_at_impact() {
    let mut o = owner();
    o.config.team_mode = true;
    o.diagnostic.as_mut().unwrap()[0].team = Some(0);
    o.diagnostic.as_mut().unwrap()[1].team = Some(1);
    o.slots[0] = 7;
    request(&mut o, json!({"action":"use","targetId":"enemy"}), &[]);
    assert_eq!(o.shots.len(), 1);
    assert_eq!(o.shots[0].targets, ["enemy"]);
    o.diagnostic.as_mut().unwrap()[1].team = Some(0);
    assert!(update(&mut o, 100, &[]).is_empty());
}

#[test]
fn legacy_service_rejects_npc_decisions_and_scheduling() {
    let mut o = owner();
    let mut world = TestContext::default();
    let ai = json!({"itemLevel":1,"itemFree":false,"allowedItems":[7]});
    let decision = json!({"op":"begin","kind":"decision","args":{
        "parameters":ai,
        "players":[{"id":"local","rank":0,"progress":120},{"id":"npc","rank":1,"progress":0}]
    }});
    assert_eq!(
        o.command(&mut world, &decision).unwrap_err(),
        "Unknown story item action"
    );
    for command in [
        json!({"op":"configure","settings":{"ai":ai}}),
        json!({"op":"begin","kind":"update","args":{"time":1},"ai":ai}),
    ] {
        assert_eq!(
            o.command(&mut world, &command).unwrap_err(),
            "Story item service no longer schedules NPCs"
        );
    }
    assert!(update(&mut o, 1, &[]).is_empty());
    assert!(update(&mut o, 3002, &[]).is_empty());
    assert!(o.snapshot().get("lastAi").is_none());
}

#[test]
fn timer_bomb_freezes_carrier_pose_and_hits_new_entrants_once_until_expiry() {
    let mut o = owner();
    o.config.team_mode = true;
    o.diagnostic.as_mut().unwrap()[0].team = Some(0);
    o.diagnostic.as_mut().unwrap()[1].team = Some(0);
    o.diagnostic.as_mut().unwrap()[1].position = [100., 0., 0.];
    o.slots[0] = 13;
    request(&mut o, json!({"action":"use"}), &[]);
    o.diagnostic.as_mut().unwrap()[0].position = [20., 0., 0.];
    let e = update(&mut o, 100, &[]);
    assert_eq!(e[0]["action"], "bomb-resolved");
    assert_eq!(e[0]["position"], json!([20., 0., 0.]));
    assert_eq!(e[1]["targets"], json!(["local"]));
    o.diagnostic.as_mut().unwrap()[0].position = [100., 0., 0.];
    o.diagnostic.as_mut().unwrap()[1].position = [20., 0., 0.];
    let e = update(&mut o, 101, &[]);
    assert_eq!(e.len(), 1);
    assert_eq!(e[0]["targets"], json!(["enemy"]));
    assert_eq!(e[0]["position"], json!([20., 0., 0.]));
    assert!(update(&mut o, 102, &[]).is_empty());
    assert!(update(&mut o, 1100, &[]).is_empty());
    assert!(o.shots.is_empty());
}

#[test]
fn stage_script_source_survives_cast_and_hit_without_becoming_local_item_use() {
    fn exam_owner() -> Owner {
        let mut o = owner();
        o.config.license_exam = serde_json::from_value(json!({"id":"41"})).unwrap();
        o.config
            .rules
            .definitions
            .get_mut(&"2".to_string())
            .unwrap()
            .name = Some("devil".into());
        o.slots[0] = 7;
        o.modern.ready[0] = 250.;
        o
    }
    let mut o = exam_owner();
    let mut native = exam_owner();
    let mut world = TestContext::default();
    let result = o
        .command(
            &mut world,
            &json!({"op":"license-surface","tag":"devil0:in:next","phase":2,"position":[0,0,0]}),
        )
        .unwrap();
    let events = native
        .license_surface_native(
            &mut world,
            LicenseSurfaceInput {
                tag: "devil0:in:next",
                phase: 2,
                position: [0.; 3],
                stage: StageSurfaceSample {
                    at: 0.,
                    start_position: [0.; 3],
                },
                driver: ItemDriver {
                    interaction: true,
                    scales: [1.; 3],
                },
            },
        )
        .unwrap();
    assert_eq!(serde_json::to_value(events).unwrap(), result["events"]);
    assert_eq!(native.next_context, o.next_context);
    assert!(native.runs.is_empty());
    assert!(native.local_driver.is_none());
    let cast = &result["events"][0];
    assert_eq!(cast["slots"], json!([7, -1]));
    assert_eq!(cast["slotReadyAt"], json!([250., 0.]));
    assert!(cast["playerId"].is_null());
    assert_eq!(
        cast["stageSource"],
        json!({"launcher":"none","anchorPlayerId":"local"})
    );
    assert!(o.item_uses.is_empty());
    assert!(native.item_uses.is_empty());
    let hit = update(&mut o, 40, &[]);
    assert_eq!(update(&mut native, 40, &[]), hit);
    assert!(hit[0]["playerId"].is_null());
    assert_eq!(hit[0]["stageSource"], cast["stageSource"]);
}

mod authority_vectors;
