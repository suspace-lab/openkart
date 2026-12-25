//! Synthetic race inputs shared by rules and host tests.
use super::*;

pub fn racer(slot: u8, distance: f64) -> Racer {
    let pos = [0., 0., distance];
    // Forward along the track, with the same client basis as the grid.
    let anchor = openkart_simulation::race_driver::Driver::kart_anchor_from_client(
        [0., -distance, 0.],
        [[1., -0., 0.], [-0., 1., -0.], [0., -0., 1.]],
        false,
    );
    Racer {
        slot,
        team: None,
        pos,
        anchor,
        distance,
        active: true,
        pressed: false,
        held: false,
        cancel: false,
        parameters: ItemParameters::new(2., 2400., 3600.).unwrap(),
        balloon: None,
    }
}

pub fn fixed_destination(_: usize, _: f64) -> Result<Point, &'static str> {
    Ok([0., -20., 0.])
}

pub fn field() -> [Racer; 3] {
    [racer(0, 20.), racer(1, 0.), racer(2, 22.)]
}

pub fn test_rules(item: Item) -> ItemRules {
    ItemRules {
        mode: Default::default(),
        cubes: vec![],
        cube_ms: 0,
        radius: 1.,
        balloon: None,
        balloon_lives: [1000, 1000],
        defs: BTreeMap::from([(
            item.name().into(),
            Definition {
                use_ms: 1500,
                affect_ms: 1500,
                small_ms: Some(1000),
                radius: 2.,
                duration: BTreeMap::from([("set", 30000), ("countdown", 500), ("sub", 3000)]),
                ..Default::default()
            },
        )]),
        bonuses: Default::default(),
        karts: vec![0; 3],
        gear: vec![Default::default(); 3],
        draws: Draws::list(&[]),
    }
}

pub fn check_balloon(rules: &ItemRules, item: Item, life: u32) -> Result<(), String> {
    let mut game = ItemState::new(3, rules.cubes.len(), 42);
    let mut cars = field();
    cars[2] = racer(2, 19.);
    cars[0].balloon = Some((100, 1));
    cars[2].balloon = Some((100, 1));
    game.cars[1].slot = Some(item);
    cars[1].pressed = true;
    game.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[1].pressed = false;
    let j = game.casts[0].target;
    let actions = game.tick(rules, &cars, 1504, 94, 0, fixed_destination)?;
    assert!(
        matches!(actions.as_slice(), [Action::Balloon(i, true), Action::Impact(0)] if *i == j),
        "{item:?} {actions:?}"
    );
    assert_eq!(game.casts[0].phase, "small");
    assert_eq!(game.casts[0].end, 1504 + life);
    assert_eq!(game.cars[j].pop_until, 94 + steps(1000));
    assert_eq!(game.cars[j].balloon_ready, 94 + steps(2000));
    for step in 95..=270 {
        let now = step * 16;
        assert!(game
            .tick(rules, &cars, now, step.into(), 0, fixed_destination)?
            .is_empty());
        assert!(game.casts.iter().all(|c| c.phase == "small"));
    }
    assert!(game.casts.is_empty());
    Ok(())
}

/// Fail if a test that needs no road queries unexpectedly makes one.
pub struct NoCourse;
impl ItemCourse for NoCourse {
    fn ahead(&mut self, _: usize, _: f64) -> Result<Point, &'static str> {
        unreachable!()
    }
    fn traps(
        &mut self,
        _: usize,
        _: &Racer,
        _: Item,
    ) -> Result<Option<Vec<TrapSite>>, &'static str> {
        unreachable!()
    }
}

/// Slot 1 hits slot 0 at 1504 ms. The 1500 ms stun ends between fixed steps.
pub fn water_fly_hit() -> Result<(ItemState, ItemRules, [Racer; 3]), String> {
    let rules = test_rules(Item::WaterFly);
    let mut cars = field();
    let mut game = ItemState::new(3, 0, 42);
    game.cars[1].slot = Some(Item::WaterFly);
    cars[1].pressed = true;
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[1].pressed = false;
    let actions = game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
    assert!(matches!(actions.as_slice(), [Action::Impact(0)]));
    let hit = &game.casts[0];
    assert_eq!((hit.target, hit.end), (0, 3004));
    assert!(hit.hit && hit.impact_anchor.is_some());
    assert_eq!(game.cars[0].hit_until, 188);
    Ok((game, rules, cars))
}
