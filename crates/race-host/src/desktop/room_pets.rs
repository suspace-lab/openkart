//! Replay real room snapshots for both drivers and a spectator.
//! Only the shared pickup placement, seed and driver inputs are scripted.
use super::*;
use crate::{
    authority::{Limits, Manifest},
    host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, StepInput, VehicleId},
    session::{
        feed::{FieldUpdate, RaceFeed},
        Action, FieldStatus,
    },
    EquipmentItem, InputEdge, PreparedRace, RaceEquipmentSelection, RaceOptions, RacePack, Records,
    Region,
};

const BOXES: [[f64; 3]; 1] = [[142.5, 27., -539.]];

pub(super) struct Feed {
    pub(super) manifest: Manifest,
    pub(super) updates: std::vec::IntoIter<FieldUpdate>,
}

impl RaceFeed for Feed {
    fn item_teams(&self) -> bool {
        self.manifest.rules.teams.is_some()
    }
    fn item_boxes(&self) -> Option<&[[f64; 3]]> {
        self.manifest.rules.items.as_ref().map(|_| BOXES.as_slice())
    }
    fn manifest(&self) -> Option<&Manifest> {
        Some(&self.manifest)
    }
    fn start(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn drive(&mut self, _: Action) -> Result<(), String> {
        panic!("unexpected input")
    }
    fn reset(&mut self) -> Result<(), String> {
        panic!("unexpected reset")
    }
    fn poll(&mut self) -> Result<Option<FieldUpdate>, String> {
        Ok(self.updates.next())
    }
}

#[test]
#[ignore = "requires desktop GPU, OPENKART_TEST_P3563_DATA with default pet visibility"]
fn room_flying_pets_follow_grid_targets_across_device_restore() -> Result<(), String> {
    // A disposed renderer cannot be reopened in the same process.
    let mut gpu =
        pollster::block_on(BevyRenderer::offscreen(SIZE, true)).map_err(|e| e.to_string())?;
    // Each side is mounted both as focus and as a remote driver.
    for pair in [
        ["protoBikeV1", "cotton29"],
        ["mantis2", "patrolBoat"],
        ["tyranno", "dragonSaberX"],
    ] {
        gpu = check_pets(gpu, None, Some(1), true, Some(pair))?;
    }
    // This kart replaces the normal rider with a permanently linked character.
    // Both pets must follow the replacement, including the ordinary pet's head socket.
    gpu = check_pets(
        gpu,
        Some(87),
        Some(1),
        true,
        Some(["waveX", "run_zombie_chinese"]),
    )?;
    for (ordinary, flying) in [(Some(87), Some(1)), (Some(87), None), (None, Some(1))] {
        gpu = check_pets(gpu, ordinary, flying, false, None)?;
    }
    check_pets(gpu, Some(87), Some(1), true, None)?;
    Ok(())
}

const SIZE: [u32; 2] = [960, 540];

fn check_pets(
    mut gpu: BevyRenderer,
    ordinary: Option<u16>,
    flying: Option<u16>,
    mixed: bool,
    pair: Option<[&str; 2]>,
) -> Result<BevyRenderer, String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let (track, kart, character) = ("village_R01", "dragonSaberX", "bazzi");
    let options = RaceOptions::new(1);
    let equipment = RaceEquipmentSelection {
        pet_id: ordinary.map(EquipmentItem::Id),
        flying_pet_id: flying.map(EquipmentItem::Id),
        ..Default::default()
    };

    let first = RaceEquipmentSelection {
        pet_id: ordinary.map(|_| EquipmentItem::Id(178)),
        ..Default::default()
    };
    let rider = |slot| {
        if let Some(models) = pair {
            (
                models[slot],
                "bazzi",
                if slot == 0 { &first } else { &equipment },
            )
        } else if mixed && slot == 0 {
            ("waveX", "brodi", &first)
        } else {
            (kart, character, &equipment)
        }
    };
    let prepared_for = |slot| {
        let (k, c, e) = rider(slot);
        PreparedRace::load_with_equipment(
            &data,
            track,
            k,
            c,
            options.clone(),
            Region::Cn,
            Some(e.clone()),
        )
    };
    let mut prepared = prepared_for(0)?;
    let race_id = RaceId(42);
    let roster = Roster::new(
        race_id,
        (0..2)
            .map(|slot| Entry {
                slot,
                participant: ParticipantId(u64::from(slot) + 1),
                vehicle: VehicleId(u64::from(slot) + 1),
            })
            .collect(),
    )?;
    let mut grid = prepared.authority_with_peers(
        roster,
        Policy {
            ahead: 2,
            hold_steps: 1,
        },
        Limits {
            loading_steps: 10,
            grace_steps: 600,
            first_finish_steps: None,
            finish_steps: 100,
        },
        mixed.then(|| prepared_for(1)).into_iter(),
    )?;
    // The second driver leads. The first collects a rocket and fires at step 284.
    grid.enable_items(88, BOXES.to_vec())?;
    let manifest = grid.manifest().clone();
    grid.begin_loading(0)?;
    for car in manifest.roster.entries() {
        grid.loaded(0, race_id, car.participant, &manifest)?;
    }
    let mut updates = Vec::new();
    let mut previous = [Action::default(); 2];
    for tick in 1..=if pair.is_some() { 276 } else { 555 } {
        let inputs = manifest
            .roster
            .entries()
            .iter()
            .map(|car| {
                let mut edges = [InputEdge::default(); 8];
                let held = Action {
                    right: pair.is_some() && car.slot == 0 && (243..=260).contains(&tick),
                    swap: car.slot == 0 && tick == 284,
                    forward: tick > 204 - u64::from(car.slot) * 9,
                    ..Action::default()
                };
                let before = std::mem::replace(&mut previous[car.slot as usize], held);
                StepInput::from_edges(
                    race_id,
                    car.participant,
                    tick - 1,
                    tick - 1,
                    held,
                    held.edges(before, &mut edges),
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        grid.advance(race_id, tick, &inputs)?;
        if tick % 3 != 0 {
            continue;
        }
        let view = grid.items().unwrap().presentation();
        if matches!(tick, 300 | 402) {
            let phase = if tick == 300 { "use" } else { "hit" };
            assert!(view
                .active
                .iter()
                .any(|row| row.item == crate::items::Item::Rocket
                    && row.owner == 0
                    && row.target == 1
                    && row.phase == phase));
        }
        updates.push(FieldUpdate {
            step: grid.steps(),
            frames: grid.frames().to_vec(),
            receipt: None,
            status: FieldStatus {
                item_view: Some(view),
                ..Default::default()
            },
        });
    }
    let size = SIZE;
    for seat in [Some(1), Some(0), None] {
        let focus = seat.unwrap_or(0);
        let (kart, character, equipment) = rider(focus);
        let (mut pack, _) = RacePack::discover_for_race(
            &data,
            Region::Cn,
            Some([track, kart, character]),
            &mut |_| {},
        )?;
        let mut gear = equipment.clone();
        gear.kart_item_id = Some(pack.registered_kart(kart)?.unwrap().0);
        let mut race = Race::load_from_pack(
            pack.with_records(Records::Disabled),
            track,
            kart,
            character,
            options.clone(),
            Some(gear),
            None,
            &mut |_| {},
        )?;
        race.follow_field_with_peers(
            2,
            seat,
            Feed {
                manifest: manifest.clone(),
                updates: updates.clone().into_iter(),
            },
            mixed.then(|| prepared_for(1 - focus)).into_iter(),
        )?;
        let mut client = race.legacy_mut()?.pack.take_client()?;
        if let Some(models) = pair {
            let display = &race.feed.as_ref().unwrap().peers[0].display;
            let model = models[1 - focus];
            eprintln!(
                "peer {model} grade={} motorcycle={} plate={}",
                display.driving_grade,
                display.options.motorcycle,
                display.presentation["fixedPlateModel"]
            );
            match model {
                "tyranno" | "run_zombie_chinese" => {
                    assert!(display.linked.as_ref().unwrap().always)
                }
                "protoBikeV1" => assert!(display.options.motorcycle),
                "mantis2" | "patrolBoat" => assert_eq!(display.driving_grade, 5),
                "cotton29" => {
                    let plate = display.presentation["fixedPlateModel"].as_str().unwrap();
                    assert!(crate::host::textures::load_fixed_plate(&mut client, plate)?.is_some());
                }
                _ => {}
            }
        }

        let mut app = Desktop::new(
            Some(race),
            DesktopOptions::new(size[0], size[1]),
            Some("room.png".into()),
            None,
        )?;
        app.mount_candidate(gpu, Some(client))?;
        let scene = app.world.as_mut().unwrap();
        scene.legacy()?.offscreen = true;
        let session = app.session.as_mut().unwrap();
        let feed = app.race.as_mut().unwrap().feed.as_mut().unwrap();
        feed.start()?;
        let mut jumps = Vec::new();
        while let Some(update) = feed.poll(&mut app.input)? {
            let step = update.step;
            if mixed && pair.is_none() && step == 300 {
                let counts = update
                    .frames
                    .iter()
                    .map(|f| f.slot_count)
                    .collect::<Vec<_>>();
                assert_eq!(counts, if focus == 0 { [3, 2] } else { [2, 3] });
            }
            let g = &mut session.engine;
            scene.project_drivers(g, &update.frames, step, focus, None)?;
            session.last.project(&update.frames[0], step, false);
            let items = feed.items.as_mut().unwrap();
            scene
                .legacy()?
                .update_items(g, items, items.view.now, &session.last)?;
            if step == 402 || (pair.is_some() && step == 99) {
                g.force_device_loss().unwrap();
                g.gpu_retire_lost().unwrap();
                g.restore_gpu(
                    pollster::block_on(BevyGpuReplacement::offscreen(size, true)).unwrap(),
                )
                .unwrap();
            }
            scene
                .draw(
                    g,
                    app.client.as_mut(),
                    &session.last,
                    0.,
                    1,
                    ViewportMetrics::from_physical(size, 1.),
                    (false, None),
                )
                .map_err(|e| e.to_string())?;
            let cues = scene.legacy()?.take_pet_cues().map_err(|e| e.to_string())?;
            let count = cues.chunks_exact(3).filter(|cue| cue[2] == 1).count();
            if count > 0 {
                jumps.push((step, count));
            }
            if (pair.is_some() && step == 255)
                || [45, 99, 165, 276, 300, 375, 381, 402, 480, 555].contains(&step)
            {
                let nodes = scene.legacy()?.pet_nodes(g)?;
                eprintln!("{} seat={seat:?} step={step} {nodes:?}", g.backend());
                assert_eq!(nodes.len(), 2);
                assert_eq!(nodes[0].0, seat.unwrap_or(0));
                assert_ne!(nodes[1].0, nodes[0].0);
                for (slot, pose) in nodes {
                    let driver = &update.frames[usize::from(slot != seat.unwrap_or(0))];
                    let mut pose = pose.as_slice();
                    if ordinary.is_some() {
                        let (pet, rest) = pose.split_at(14);
                        pose = rest;
                        assert_eq!([pet[0], pet[7]], [21., 21.]);
                        assert_eq!(
                            [pet[2], pet[9]],
                            if step < 165 { [1., 0.] } else { [0., 1.] }
                        );
                        // Before takeoff, partway to the head socket, then seated.
                        let gap = pet[11] - pet[4];
                        match step {
                            45 => assert!(gap > 1.),
                            99 => assert!((0.1..1.).contains(&gap)),
                            _ => assert!(gap.abs() < 0.01),
                        }
                        assert!((pet[10] - driver.position[0]).abs() < 1.5);
                    }
                    if flying.is_none() || (mixed && slot == 0) {
                        assert!(pose.is_empty());
                        continue;
                    }
                    assert_eq!(pose.len(), 14);
                    assert_eq!([pose[0], pose[7]], [52., 52.]);
                    if step < 276 {
                        continue;
                    }
                    assert!((pose[10] - driver.position[0]).abs() < 1.5);
                    assert_eq!(
                        pose[9],
                        if slot == 1 && (381..=480).contains(&step) {
                            0.
                        } else {
                            1.
                        }
                    );
                }
                if let Some(dir) = std::env::var_os("OPENKART_ROOM_PET_CAPTURE_DIR") {
                    let name = match seat {
                        Some(1) => "target",
                        Some(_) => "attacker",
                        None => "watch",
                    };
                    let prefix = if let Some(models) = pair {
                        models[0]
                    } else if mixed {
                        "seats-"
                    } else {
                        match (ordinary, flying) {
                            (Some(_), Some(_)) => "mixed-",
                            (Some(_), None) => "ordinary-",
                            _ => "",
                        }
                    };
                    scene
                        .save_png(
                            g,
                            &PathBuf::from(dir).join(format!("{prefix}{name}-{step}.png")),
                        )
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        if ordinary.is_some() {
            assert_eq!(jumps.len(), 1);
            assert!((46..=99).contains(&jumps[0].0));
            assert_eq!(jumps[0].1, if mixed { 1 } else { 2 });
        } else {
            assert!(jumps.is_empty());
        }
        app.release_candidate();
        gpu = app.entry_renderer.take().unwrap();
    }
    Ok(gpu)
}
