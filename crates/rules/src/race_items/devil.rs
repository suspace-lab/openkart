//! A single launch has independent recipient stages, just like area contacts.
//! Unlike a projectile, Use and Preaffect enter on the same clock edge.
use super::*;

impl ItemState {
    pub(super) fn launch_devil(
        &mut self,
        field: &[Racer],
        owner: usize,
        item: Item,
        d: &Definition,
    ) {
        let car = &field[owner];
        let id = self.emit(car, car, item, Outcome::Cast, None);
        let launch = Cast {
            id,
            owner,
            target: owner,
            item,
            from: car.pos,
            start: self.now,
            impact: self.now,
            end: self.now + d.use_ms,
            phase: "use",
            launched: true,
            hit: true,
            warned: false,
            headband_pending: false,
            contacts: 0,
            siren_guarded: 0,
            flight: None,
            impact_anchor: None,
            owner_trigger_at: None,
            mine_up: None,
            mine_launch: None,
            banana_pose: None,
            cloud: None,
        };
        self.signal_at(item, "use", owner, owner, self.now, Some(id));
        self.casts.push(launch.clone());
        for (target, other) in field.iter().enumerate() {
            if car.opponent(other) {
                if car.team.is_none() {
                    self.signal_at(item, "pre", owner, target, self.now, Some(id));
                }
                self.casts.push(Cast {
                    target,
                    phase: "pre",
                    end: self.now + d.life("pre"),
                    ..launch.clone()
                });
            }
        }
    }

    pub(super) fn select_devil_recipients(
        &mut self,
        field: &[Racer],
        queue: &mut Vec<Cast>,
        first_new: usize,
    ) {
        // All valid item uses in this step have registered their protection.
        // Keep the existing cast order and only filter new team Preaffects.
        let mut index = 0;
        queue.retain(|c| {
            let fresh = index >= first_new;
            index += 1;
            if !fresh
                || c.phase != "pre"
                || !matches!(c.item, Item::Devil | Item::NewDevil)
                || field[c.owner].team.is_none()
            {
                return true;
            }
            if self
                .shields
                .iter()
                .any(|s| s.owner == c.target && s.item == Item::Angel && s.until > self.step)
            {
                return false;
            }
            self.signal_at(c.item, "pre", c.owner, c.target, c.start, Some(c.id));
            true
        });
    }

    pub(super) fn resolve_devil(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        c: &mut Cast,
        actions: &mut Vec<Action>,
    ) {
        let item = c.item;
        self.last_resolved = Some(self.last_resolved.map_or(c.id, |v| v.max(c.id)));
        let (i, j) = (c.owner, c.target);
        let target = &field[j];
        if !target.active {
            self.emit(&field[i], target, item, Outcome::Miss, Some(c.id));
            return;
        }
        // Both variants use kart parameter 6. Test it before looking for a
        // special shield, even when an ordinary shield or another hit is live.
        let bonus = bank.bonuses.get(&bank.karts[j]);
        let chance = roll(&mut self.rng, 100);
        let d = &bank.defs[item.name()];
        let resisted = bonus.is_some_and(|b| b.applies("devil", chance))
            || bank.gear[j]
                .pet_devil
                .is_some_and(|p| roll(&mut self.rng, 100) < p);
        let (phase, outcome, life) = if resisted {
            ("escape", Outcome::Blocked, d.life("escape"))
        } else if self.cars[j].special_shield_until > self.step {
            ("special", Outcome::Blocked, d.life("special"))
        } else {
            self.reward(j, target, bonus.and_then(|b| b.fired.get(item.name())));
            ("hit", Outcome::Hit, d.affect_ms)
        };
        // Carry the authored boundary through a quantized or skipped tick.
        c.phase = phase;
        c.impact = c.end;
        c.end = c.impact + life;
        self.emit(&field[i], target, item, outcome, Some(c.id));
        if c.end > self.now {
            self.signal_at(item, phase, i, j, c.impact, Some(c.id));
            if outcome == Outcome::Hit {
                actions.push(Action::Impact(self.casts.len()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(item: Item) -> (ItemState, ItemRules, [Racer; 5]) {
        let mut game = ItemState::new(5, 0, 42);
        game.cars[0].slot = Some(item);
        let d = Definition {
            use_ms: 500,
            affect_ms: if item == Item::Devil { 3000 } else { 5000 },
            duration: BTreeMap::from([("pre", 1000), ("escape", 2000), ("special", 2000)]),
            ..Default::default()
        };
        let bank = ItemRules {
            mode: Default::default(),
            cubes: vec![],
            cube_ms: 1000,
            radius: 1.,
            balloon: None,
            balloon_lives: [0; 2],
            defs: BTreeMap::from([(item.name().into(), d)]),
            bonuses: BTreeMap::new(),
            karts: vec![0, 1, 2, 3, 4],
            gear: vec![Accessories::default(); 5],
            draws: Draws::list(&[]),
        };
        let field = std::array::from_fn(|i| Racer {
            slot: i as u8,
            team: Some(u8::from(i > 1)),
            pos: [0.; 3],
            anchor: identity_mat4(),
            distance: 0.,
            active: i != 4,
            pressed: i == 0,
            held: false,
            cancel: false,
            parameters: ItemParameters::new(2., 2400., 3600.).unwrap(),
            balloon: None,
        });
        (game, bank, field)
    }
    fn tick(game: &mut ItemState, bank: &ItemRules, field: &[Racer], now: u32) -> Vec<usize> {
        game.tick(
            bank,
            field,
            now,
            (now / TICK_MS).into(),
            0,
            |_, _| unreachable!(),
        )
        .unwrap()
        .into_iter()
        .map(|a| match a {
            Action::Impact(index) => game.casts[index].target,
            _ => panic!("unexpected action"),
        })
        .collect()
    }

    #[test]
    fn one_launch_and_two_parallel_recipients() {
        for (item, end) in [(Item::Devil, 4000), (Item::NewDevil, 6000)] {
            let (mut game, bank, field) = setup(item);
            tick(&mut game, &bank, &field, 0);
            let id = game.events[0].id;
            assert_eq!(game.events.len(), 1);
            let view = game.presentation();
            assert_eq!(view.cues.iter().filter(|e| e.phase == "use").count(), 1);
            assert_eq!(
                view.active
                    .iter()
                    .map(|r| (r.cast, r.phase.as_str(), r.target, r.at, r.until))
                    .collect::<Vec<_>>(),
                [
                    (id, "use", 0, 0, 500),
                    (id, "pre", 2, 0, 1000),
                    (id, "pre", 3, 0, 1000)
                ]
            );
            tick(&mut game, &bank, &field, 500);
            assert_eq!(game.casts.len(), 2);
            assert!(game.casts.iter().all(|c| c.phase == "pre"));
            assert_eq!(tick(&mut game, &bank, &field, 1000), [2, 3]);
            assert!(game
                .casts
                .iter()
                .all(|c| (c.phase, c.impact, c.end) == ("hit", 1000, end)));
            tick(&mut game, &bank, &field, 4000);
            assert_eq!(game.casts.len(), if end == 4000 { 0 } else { 2 });
            tick(&mut game, &bank, &field, end);
            assert!(game.casts.is_empty());
        }
    }

    #[test]
    fn no_enemy_still_uses_once_and_skipped_ticks_keep_boundaries() {
        let (mut game, bank, mut field) = setup(Item::Devil);
        field[2].active = false;
        field[3].active = false;
        tick(&mut game, &bank, &field, 0);
        assert_eq!(game.events.len(), 1);
        assert_eq!(game.casts.len(), 1);
        tick(&mut game, &bank, &field, 500);
        assert!(game.casts.is_empty());
        for now in [1008, 4096] {
            let (mut game, bank, field) = setup(Item::Devil);
            tick(&mut game, &bank, &field, 0);
            let hits = tick(&mut game, &bank, &field, now);
            assert_eq!(hits.len(), if now < 4000 { 2 } else { 0 });
            assert!(game.casts.iter().all(|c| (c.impact, c.end) == (1000, 4000)));
        }
    }

    #[test]
    fn pet_roll_is_independent_and_skipped_after_kart_success() {
        for item in [Item::Devil, Item::NewDevil] {
            let (mut game, mut bank, field) = setup(item);
            bank.gear[2].pet_devil = Some(100);
            bank.gear[3].pet_devil = Some(0);
            bank.bonuses
                .entry(3)
                .or_default()
                .chance
                .insert("devil".into(), 100);
            tick(&mut game, &bank, &field, 0);
            let mut expected = game.rng;
            for _ in 0..3 {
                roll(&mut expected, 100);
            }
            assert!(tick(&mut game, &bank, &field, 1000).is_empty());
            assert!(game.casts.iter().all(|c| c.phase == "escape"));
            assert_eq!(game.rng, expected);
        }
    }

    #[test]
    fn angel_filters_team_targets_only_during_affect() {
        for item in [Item::Devil, Item::NewDevil] {
            for (at, team, protected) in [
                (16, true, true),
                (496, true, true),
                (500, true, true),
                (500, false, false),
                (3984, true, true),
                (4000, true, false),
            ] {
                let (mut game, mut bank, mut field) = setup(item);
                bank.defs.insert(
                    "angel".into(),
                    Definition {
                        use_ms: 500,
                        affect_ms: 4000,
                        ..Default::default()
                    },
                );
                field[0].pressed = false;
                field[2].pressed = true;
                game.cars[2].slot = Some(Item::Angel);
                tick(&mut game, &bank, &field, 0);
                field[2].pressed = false;
                field[0].pressed = true;
                if !team {
                    field[0].team = None;
                }
                tick(&mut game, &bank, &field, at);
                for target in [2, 3] {
                    assert_eq!(
                        game.casts
                            .iter()
                            .any(|c| c.target == target && c.phase == "pre"),
                        !protected,
                        "{item:?} at {at}, target {target}"
                    );
                }
            }
        }
    }

    #[test]
    fn same_step_angel_filters_new_team_devil_regardless_of_seats() {
        for item in [Item::Devil, Item::NewDevil] {
            for swapped in [false, true] {
                for (usable_at, cancelled, hit_until) in [
                    (16, false, 0),
                    (17, false, 0),
                    (16, true, 0),
                    (16, false, 2),
                ] {
                    let (mut game, mut bank, mut field) = setup(item);
                    bank.defs.insert(
                        "angel".into(),
                        Definition {
                            use_ms: 500,
                            affect_ms: 4000,
                            ..Default::default()
                        },
                    );
                    bank.bonuses
                        .entry(0)
                        .or_default()
                        .firing
                        .insert(item.name().into(), ("booster".into(), 100));
                    bank.bonuses
                        .entry(4)
                        .or_default()
                        .fired
                        .insert(item.name().into(), ("booster".into(), 100));
                    let (caster, angel) = if swapped {
                        field.swap(0, 2);
                        field[0].slot = 0;
                        field[2].slot = 2;
                        bank.karts.swap(0, 2);
                        game.cars.swap(0, 2);
                        (2, 0)
                    } else {
                        (0, 2)
                    };
                    field[4].team = Some(3);
                    field[4].active = true;
                    field[angel].pressed = true;
                    field[angel].cancel = cancelled;
                    game.cars[angel].insert(Item::Angel, 2, usable_at);
                    game.cars[angel].hit_until = hit_until;
                    let protected = usable_at == 16 && !cancelled && hit_until == 0;
                    let expected = if protected {
                        vec![4]
                    } else {
                        vec![angel, 3, 4]
                    };

                    assert!(tick(&mut game, &bank, &field, 16).is_empty());
                    let casts: Vec<_> = game.events.iter().filter(|e| e.item == item).collect();
                    assert_eq!(casts.len(), 1);
                    assert_eq!(
                        (casts[0].owner, casts[0].target, casts[0].outcome),
                        (caster as u8, caster as u8, Outcome::Cast)
                    );
                    assert_eq!(game.cars[caster].slot, Some(Item::Booster));
                    assert_eq!(game.cars[caster].usable_at[0], 516);
                    assert_eq!(game.cars[angel].slot, (!protected).then_some(Item::Angel));
                    assert_eq!(game.awards, 1);
                    assert_eq!(
                        game.history
                            .events
                            .iter()
                            .filter(|e| e.item == Some(item) && e.phase == "pre")
                            .map(|e| (e.target, e.time))
                            .collect::<Vec<_>>(),
                        expected
                            .iter()
                            .map(|&target| (target, 16))
                            .collect::<Vec<_>>()
                    );
                    field[caster].pressed = false;
                    field[angel].pressed = false;
                    assert!(tick(&mut game, &bank, &field, 1008).is_empty());
                    assert_eq!(tick(&mut game, &bank, &field, 1024), expected);
                    assert!(game
                        .casts
                        .iter()
                        .filter(|c| c.item == item)
                        .all(|c| c.phase == "hit" && c.impact == 1016));
                    assert_eq!(game.cars[4].slot, Some(Item::Booster));
                    assert_eq!(game.cars[4].usable_at[0], 1524);
                    assert_eq!(game.awards, 2);
                }
            }
        }
    }

    #[test]
    fn late_angel_does_not_cancel_pending_devil_or_skip_pet_resistance() {
        for item in [Item::Devil, Item::NewDevil] {
            let (mut game, mut bank, mut field) = setup(item);
            bank.defs.insert(
                "angel".into(),
                Definition {
                    use_ms: 500,
                    affect_ms: 4000,
                    ..Default::default()
                },
            );
            bank.gear[2].pet_devil = Some(100);
            tick(&mut game, &bank, &field, 0);
            field[0].pressed = false;
            field[2].pressed = true;
            game.cars[2].slot = Some(Item::Angel);
            tick(&mut game, &bank, &field, 16);
            field[2].pressed = false;
            assert_eq!(tick(&mut game, &bank, &field, 1008), [3]);
            assert!(game
                .casts
                .iter()
                .any(|c| c.target == 2 && c.phase == "escape"));
        }
    }

    #[test]
    fn parameter_six_precedes_special_and_ignores_ordinary_protection() {
        for item in [Item::Devil, Item::NewDevil] {
            let (mut game, mut bank, field) = setup(item);
            bank.bonuses
                .entry(2)
                .or_default()
                .chance
                .insert("devil".into(), 100);
            for car in &mut game.cars[2..4] {
                car.special_shield_until = 100;
            }
            tick(&mut game, &bank, &field, 0);
            assert!(tick(&mut game, &bank, &field, 1000).is_empty());
            assert_eq!(
                game.casts
                    .iter()
                    .map(|c| (c.phase, c.end))
                    .collect::<Vec<_>>(),
                [("escape", 3000), ("special", 3000)]
            );
            let (mut game, bank, field) = setup(item);
            game.cars[2].shield_until = 100;
            game.shields.push(Protection {
                item: Item::GoldShield,
                owner: 3,
                cast: 9,
                until: 100,
            });
            game.cars[3].hit_until = 100;
            tick(&mut game, &bank, &field, 0);
            assert_eq!(tick(&mut game, &bank, &field, 1000), [2, 3]);
            assert_eq!(game.cars[2].shield_until, 100);
        }
    }
}
