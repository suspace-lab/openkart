//! Main AI item effects, owned by the admitted Driver. Caller snapshots are
//! observations only. The Vec preserves deterministic insertion order and staged f32
//! multiplication/division when independent frost/tombstone/beam hits overlap.
#[cfg(test)]
use super::frame_word;
use super::{DriverKernel, Result};
#[cfg(test)]
use crate::kart::layout::kart_word;
use crate::kart::layout::{Flag, RuntimeField};
use crate::{app_runtime::Kernel, f};

#[derive(Clone)]
struct Frost {
    until: f64,
    factor: f64,
}
#[derive(Clone)]
struct Lock {
    until: f64,
    lock_until: f64,
    flatten: bool,
}
#[derive(Clone, Default)]
pub(super) struct Effects {
    pub(super) reactions: super::reactions::Reactions,
    robot_until: Option<f64>,
    frost: Vec<(u32, Frost)>,
    locks: Vec<(u32, Lock)>,
    locked: bool,
    flattened: bool,
}

/// The three authored drag multipliers shared by player and path AI receipts.
pub fn ai_item_drag_multiplier(name: &str) -> Option<f64> {
    match name {
        "frost" => Some(2.),
        "tombStone" => Some(6.),
        "robotBeam" => Some(3.),
        _ => None,
    }
}

impl<K: Kernel> DriverKernel<'_, K> {
    pub fn item_contact_state(&mut self) -> Result<(bool, bool)> {
        let interaction = self.driver.interaction;
        self.kernel.physics(|phase| {
            Ok((
                !phase.flag(Flag::FullPhysicsBypass) && interaction,
                phase.flag(Flag::DriveSteeringSuppressed),
            ))
        })
    }
    pub fn item_recovery_boost(&mut self) -> Result<()> {
        self.kernel.physics(|phase| {
            phase.item_recovery_boost();
            Ok(())
        })
    }
    pub fn local_item_frost_factor(&self) -> f64 {
        self.driver
            .local_item_effects
            .frost
            .iter()
            .fold(1., |factor, (_, row)| factor * row.factor)
    }
    pub fn local_item_effects_state(&self) -> [f64; 6] {
        let state = &self.driver.local_item_effects;
        [
            self.local_item_frost_factor(),
            state.frost.len() as f64,
            state.locks.len() as f64,
            state.robot_until.is_some() as u8 as f64,
            state.locked as u8 as f64,
            state.flattened as u8 as f64,
        ]
    }
    pub(super) fn local_item_body_scale(&mut self, scale: f64, animate: bool) -> Result<()> {
        self.driver.packet.set_target_scale(f(scale));
        self.put(RuntimeField::EventScaleAnchorMs.word(), &[0.])?; // eventScaleAnchorMs
        self.put(RuntimeField::EventScaleMode.word(), &[animate as u8 as f64])?; // eventScaleMode
        if !animate {
            self.driver.packet.set_current_scales(f(scale));
        }
        Ok(())
    }
    fn local_item_flatten(&mut self) -> Result<()> {
        self.driver.set_visual_scale([f(1.2), f(1.2), f(0.2)]);
        let time = self.values(RuntimeField::CurrentUpdateMs.word(), 1)?[0];
        self.driver.events.extend([1., time, 1., 0., 0., 0.]);
        Ok(())
    }
    pub fn local_item_hit(
        &mut self,
        name: &str,
        event: u32,
        until: f64,
        at: Option<f64>,
    ) -> Result<()> {
        if !until.is_finite() {
            return Err("Invalid native item effect deadline");
        }
        if name == "press" && at.is_none_or(|v| !v.is_finite()) {
            return Err("Press effect requires a valid hit time.");
        }
        if name == "robotBeam" {
            self.local_item_body_scale(f(0.3), false)?;
            self.driver.local_item_effects.robot_until = Some(until);
        }
        if let Some(factor) = ai_item_drag_multiplier(name) {
            if !self
                .driver
                .local_item_effects
                .frost
                .iter()
                .any(|(id, _)| *id == event)
            {
                let drag = self.values(RuntimeField::LiveDragFactor.word(), 1)?[0];
                self.put(RuntimeField::LiveDragFactor.word(), &[f(drag * factor)])?;
            }
            let rows = &mut self.driver.local_item_effects.frost;
            let row = Frost { until, factor };
            if let Some((_, value)) = rows.iter_mut().find(|(id, _)| *id == event) {
                *value = row;
            } else {
                rows.push((event, row));
            }
            return Ok(());
        }
        if ![
            "hammer",
            "press",
            "movingUfo",
            "piratebomb",
            "robotBeamContact",
            "spaceCraftAttackSucc",
        ]
        .contains(&name)
        {
            return Ok(());
        }
        if name == "robotBeamContact" {
            let (driver, kernel) = self.parts();
            kernel.physics(|phase| {
                driver.packet.hard_press(phase, &mut driver.events);
                Ok(())
            })?;
        }
        let lock_until = if name == "press" {
            let at = at.unwrap();
            at + ((until - at) / 2.).floor() + 1.
        } else {
            until
        };
        let row = Lock {
            until,
            lock_until,
            flatten: name == "hammer" || name == "press",
        };
        let rows = &mut self.driver.local_item_effects.locks;
        if let Some((_, value)) = rows.iter_mut().find(|(id, _)| *id == event) {
            *value = row;
        } else {
            rows.push((event, row));
        }
        Ok(())
    }
    pub fn local_item_update(&mut self, now: f64) -> Result<()> {
        if !now.is_finite() {
            return Err("Invalid native item effect clock");
        }
        self.expire_local_items(now)
    }
    fn expire_local_items(&mut self, now: f64) -> Result<()> {
        if self
            .driver
            .local_item_effects
            .robot_until
            .is_some_and(|until| now >= until)
        {
            self.local_item_body_scale(1., true)?;
            self.driver.local_item_effects.robot_until = None;
        }
        let factors: Vec<f64> = self
            .driver
            .local_item_effects
            .frost
            .iter()
            .filter(|(_, row)| now >= row.until)
            .map(|(_, row)| row.factor)
            .collect();
        for factor in factors {
            let drag = self.values(RuntimeField::LiveDragFactor.word(), 1)?[0];
            self.put(RuntimeField::LiveDragFactor.word(), &[f(drag / factor)])?;
        }
        let state = &mut self.driver.local_item_effects;
        state.frost.retain(|(_, row)| now < row.until);
        state.locks.retain(|(_, row)| now < row.until);
        let locked = state.locks.iter().any(|(_, row)| now < row.lock_until);
        let flattened = state
            .locks
            .iter()
            .any(|(_, row)| row.flatten && now < row.lock_until);
        if locked != state.locked {
            self.set_flag(Flag::FullPhysicsBypass, locked)?; // fullPhysicsBypass
            self.driver.local_item_effects.locked = locked;
        }
        if flattened != self.driver.local_item_effects.flattened {
            if flattened {
                self.local_item_flatten()?;
            } else {
                self.set_flag(Flag::VisualScaleRestorePending, true)?;
            } // existing visual restore curve
            self.driver.local_item_effects.flattened = flattened;
        }
        Ok(())
    }
    pub fn dispose_local_items(&mut self) -> Result<()> {
        self.dispose_item_modifiers()?;
        if self.driver.local_item_effects.robot_until.is_some() {
            self.local_item_body_scale(1., false)?;
            self.driver.local_item_effects.robot_until = None;
        }
        self.driver.local_item_effects.locks.clear();
        self.expire_local_items(f64::INFINITY)
    }
}

#[cfg(all(test, feature = "app-world"))]
mod tests {
    use super::*;
    use crate::{
        app_runtime as core,
        race_driver::{Driver, HitRecoveryProfile, ItemReaction, RecoveryGrades, WaterEscape},
    };
    #[cfg(any(test, feature = "test-fixtures"))]
    fn driver_test(run: impl FnOnce(&mut DriverKernel<'_, core::LegacyKernel>)) {
        let mut world = bevy_ecs::world::World::new();
        core::in_world(&mut world, || {
            core::prepare();
            assert_eq!(crate::track::track_configure(1, 2, 0, 0, 0, 0), 0);
            core::buffer(1, 0, 0, 73, 1, Some(&[3.]))?;
            let mut packet = [0.; 38];
            packet[18..21].fill(1.);
            packet[23..35].fill(1.);
            let mut driver = Driver::new(&packet, 0, None)?;
            let mut kernel = core::LegacyKernel;
            run(&mut driver.with_kernel(&mut kernel));
            Ok::<(), &'static str>(())
        })
        .unwrap();
    }
    fn check_hit_recovery(
        grade: f64,
        generation: HitRecoveryProfile,
        grades: RecoveryGrades,
        expected: bool,
    ) {
        driver_test(|d| {
            d.put(
                crate::race_driver::HIT_RECOVERY_PROFILE,
                &[generation as u8 as f64],
            )
            .unwrap();
            d.put(crate::race_driver::EXTENDED_RECOVERY, &[grade])
                .unwrap();
            let hit = ItemReaction::Hit {
                at: 1000,
                life_ms: 2000,
                motion: None,
                escape: None,
                spin: false,
                recovery: Some((0, grades)),
            };
            assert!(d.item_reaction(hit).unwrap().is_some());
            d.map_handlers(3000., false).unwrap();
            d.map_press(2, 3001.);
            d.put(kart_word::THROTTLE, &[1.]).unwrap();
            d.put(kart_word::GROUNDED, &[1.]).unwrap();
            d.map_handlers(3002., false).unwrap();
            assert_eq!(d.flag(Flag::ItemRecoveryBoost).unwrap(), expected);
        });
    }
    #[test]
    fn rocket_recovery_base() {
        check_hit_recovery(
            0.,
            HitRecoveryProfile::Late,
            RecoveryGrades::uniform(0),
            true,
        );
    }
    #[test]
    fn water_recovery_base() {
        check_hit_recovery(
            0.,
            HitRecoveryProfile::Late,
            RecoveryGrades::uniform(1),
            false,
        );
    }
    #[test]
    fn water_recovery_extended() {
        check_hit_recovery(
            1.,
            HitRecoveryProfile::Late,
            RecoveryGrades::uniform(1),
            true,
        );
    }
    #[test]
    fn water_recovery_more() {
        check_hit_recovery(
            2.,
            HitRecoveryProfile::Late,
            RecoveryGrades::uniform(1),
            true,
        );
    }
    const SPECIAL: RecoveryGrades = RecoveryGrades {
        early: Some(1),
        mid: None,
        late: Some(2),
    };
    #[test]
    fn bomb_recovery_early_extended() {
        check_hit_recovery(1., HitRecoveryProfile::EarlyExtended, SPECIAL, true);
    }
    #[test]
    fn bomb_recovery_early_base() {
        check_hit_recovery(0., HitRecoveryProfile::Early, SPECIAL, false);
    }
    #[test]
    fn bomb_recovery_mid_without_window() {
        check_hit_recovery(1., HitRecoveryProfile::MidExtended, SPECIAL, false);
    }
    #[test]
    fn bomb_recovery_base() {
        check_hit_recovery(0., HitRecoveryProfile::Late, SPECIAL, false);
    }
    #[test]
    fn bomb_recovery_extended() {
        check_hit_recovery(1., HitRecoveryProfile::Late, SPECIAL, false);
    }
    #[test]
    fn bomb_recovery_more() {
        check_hit_recovery(2., HitRecoveryProfile::Late, SPECIAL, true);
    }

    #[test]
    fn water_escape_needs_both_the_press_count_and_the_delay() {
        driver_test(|d| {
            for (escape, presses, duration, delay) in [
                (WaterEscape::for_item(120).unwrap(), 7, 1000, 500),
                (WaterEscape::Bomb, 11, 2000, 1000),
                (WaterEscape::Coke, 11, 2000, 1250),
                (WaterEscape::for_item(121).unwrap(), 11, 1000, 750),
            ] {
                let command = ItemReaction::Hit {
                    at: 1000,
                    life_ms: duration,
                    motion: None,
                    escape: Some(escape),
                    spin: false,
                    recovery: Some((0, RecoveryGrades::uniform(0))),
                };
                assert!(d.item_reaction(command).unwrap().is_some());
                assert!(d.item_reaction(command).unwrap().is_none());
                assert!(d.flag(Flag::FullPhysicsBypass).unwrap());
                d.map_press(0, 999.);
                for i in 1..presses {
                    d.map_press(i % 2, 1000. + f64::from(i));
                }
                let earliest = 1000. + f64::from(delay);
                d.map_handlers(earliest, false).unwrap();
                assert!(d.item_stunned());
                d.map_press(0, earliest);
                d.map_handlers(earliest + 1., false).unwrap();
                assert!(!d.item_stunned());
                assert!(!d.flag(Flag::FullPhysicsBypass).unwrap());
                d.map_press(2, earliest + 2.);
                d.put(kart_word::THROTTLE, &[1.]).unwrap();
                d.put(kart_word::GROUNDED, &[1.]).unwrap();
                d.map_handlers(earliest + 3., false).unwrap();
                assert!(d.flag(Flag::ItemRecoveryBoost).unwrap());

                assert!(d
                    .item_reaction(ItemReaction::Hit {
                        at: 4000,
                        life_ms: duration,
                        motion: None,
                        spin: false,
                        escape: Some(escape),
                        recovery: None,
                    })
                    .unwrap()
                    .is_some());
                for i in 0..presses {
                    d.map_press(i % 2, 4000. + f64::from(i));
                }
                d.map_handlers(3999. + f64::from(delay), false).unwrap();
                assert!(d.item_stunned());
                d.map_handlers(4000. + f64::from(delay), false).unwrap();
                assert!(!d.item_stunned());
            }
        });
    }
    #[test]
    fn repeated_reversals_preserve_deadlines_in_the_driver_snapshot() {
        driver_test(|d| {
            for (until, longitudinal) in [(3000, false), (2000, false), (5000, true)] {
                d.item_reaction(ItemReaction::Reverse {
                    until,
                    longitudinal,
                })
                .unwrap();
            }
            let saved = d.driver.clone();
            assert_eq!(saved.item_reversal(2999.), [true, true]);
            assert_eq!(saved.item_reversal(3000.), [false, true]);
            assert_eq!(saved.item_reversal(5000.), [false, false]);
        });
    }

    #[test]
    fn magnet_adds_force_across_substeps_and_clears_after_the_frame() {
        driver_test(|d| {
            d.put(kart_word::MASS, &[100.]).unwrap();
            d.put(kart_word::SPEED_SLOT_COUNT, &[2.]).unwrap();
            for initial in [[40., 0., 90.], [0.; 3]] {
                d.put(kart_word::VELOCITY, &initial).unwrap();
                let force = core::magnet_force([0.; 3], [0., 0., 5.]);
                d.item_reaction(ItemReaction::Pull { force }).unwrap();
                d.kernel
                    .physics(|p| {
                        assert_eq!(p.velocity(), initial);
                        for _ in 0..8 {
                            p.values_mut()[kart_word::FORCE..kart_word::FORCE + 3].fill(0.);
                            p.command(4, 0.002, 0);
                        }
                        let v = p.velocity();
                        assert_eq!(v[0], initial[0]);
                        assert!((v[2] - initial[2] - 0.64).abs() < 0.0001);
                        p.command(90, 16., 0);
                        assert_eq!(
                            &p.values()[kart_word::EXTRA..kart_word::EXTRA + 3],
                            &[0.; 3]
                        );
                        p.values_mut()[kart_word::FORCE..kart_word::FORCE + 3].fill(0.);
                        p.command(4, 0.002, 0);
                        assert_eq!(p.velocity(), v);
                        Ok(())
                    })
                    .unwrap();
            }
        });
    }

    #[test]
    fn snowman_quadruples_coasting_drag_and_releases_before_ufo() {
        driver_test(|d| {
            let coast = |d: &mut DriverKernel<'_, core::LegacyKernel>| {
                d.kernel
                    .physics(|p| {
                        let a = p.values_mut();
                        a[kart_word::MASS] = 100.;
                        a[kart_word::SURFACE_DRAG] = 1.;
                        a[RuntimeField::DragScale.word()] = 1.;
                        a[RuntimeField::CatchupDragScale.word()] = 1.;
                        a[kart_word::FORCE..kart_word::FORCE + 3].fill(0.);
                        p.set_velocity([0., 0., 20.]);
                        p.command(3, 0., 1);
                        p.command(4, 0.002, 0);
                        Ok(p.velocity()[2])
                    })
                    .unwrap()
            };
            let normal = coast(d);
            d.item_reaction(ItemReaction::Shrink { until: 2000 })
                .unwrap();
            let snow = coast(d);
            assert!((20. - snow - 4. * (20. - normal)).abs() < 0.00001);
            d.item_reaction(ItemReaction::Drag {
                until: 3000,
                ufo: true,
            })
            .unwrap();
            let drag = RuntimeField::LiveDragFactor.word();
            assert_eq!(d.values(drag, 1).unwrap()[0], 48.);
            d.map_handlers(2000., false).unwrap();
            assert_eq!(d.values(drag, 1).unwrap()[0], 12.);
            d.item_reaction(ItemReaction::ClearUfo).unwrap();
            assert_eq!(coast(d), normal);
            d.item_reaction(ItemReaction::Shrink { until: 5000 })
                .unwrap();
            d.dispose_local_items().unwrap();
            assert_eq!(coast(d), normal);
            assert_eq!(d.collision_scale(), [1.; 3]);
        });
    }

    #[test]
    fn area_ufo_refreshes_only_the_contact_factor() {
        driver_test(|d| {
            let drag = RuntimeField::LiveDragFactor.word();
            let brake = RuntimeField::ItemBrakeUntilSpeed.word();
            d.item_reaction(ItemReaction::Drag {
                until: 4000,
                ufo: true,
            })
            .unwrap();
            for until in [1000, 1500] {
                d.item_reaction(ItemReaction::AreaUfo { until }).unwrap();
                assert_eq!(d.values(drag, 1).unwrap()[0], 48.);
                assert!((d.values(brake, 1).unwrap()[0] - 60. / 3.6).abs() < 1e-5);
            }
            d.map_handlers(1100., false).unwrap();
            assert_eq!(d.values(drag, 1).unwrap()[0], 48.);
            d.map_handlers(1500., false).unwrap();
            assert_eq!(d.values(drag, 1).unwrap()[0], 12.);
            d.item_reaction(ItemReaction::AreaUfo { until: 2500 })
                .unwrap();
            d.item_reaction(ItemReaction::ClearUfo).unwrap();
            assert_eq!(d.values(drag, 1).unwrap()[0], 12.);
            d.map_handlers(2500., false).unwrap();
            assert_eq!(d.values(drag, 1).unwrap()[0], 3.);
        });
    }

    fn check_staggered_ufo_drag(clear: bool) {
        driver_test(|d| {
            let drag = RuntimeField::LiveDragFactor.word();
            for (until, ufo) in [(4000, false), (1701, true), (2101, true)] {
                d.item_reaction(ItemReaction::Drag { until, ufo }).unwrap();
            }
            d.map_handlers(1700., false).unwrap();
            assert_eq!(d.values(drag, 1).unwrap()[0], 192.);
            if clear {
                d.item_reaction(ItemReaction::ClearUfo).unwrap();
            }
            d.map_handlers(1701., false).unwrap();
            assert_eq!(d.values(drag, 1).unwrap()[0], if clear { 12. } else { 48. });
            d.map_handlers(2101., false).unwrap();
            assert_eq!(d.values(drag, 1).unwrap()[0], 12.);
            d.map_handlers(4000., false).unwrap();
            assert_eq!(d.values(drag, 1).unwrap()[0], 3.);
        });
    }

    #[test]
    fn staggered_ufo_drag_expires_independently() {
        check_staggered_ufo_drag(false);
    }

    #[test]
    fn emp_clears_both_ufos_but_preserves_other_drag() {
        check_staggered_ufo_drag(true);
    }

    #[test]
    fn drag_and_shrink_have_independent_deadlines() {
        driver_test(|d| {
            let drag = RuntimeField::LiveDragFactor.word();
            d.item_reaction(ItemReaction::Drag {
                until: 2000,
                ufo: true,
            })
            .unwrap();
            d.item_reaction(ItemReaction::Drag {
                until: 3000,
                ufo: false,
            })
            .unwrap();
            d.item_reaction(ItemReaction::Shrink { until: 2500 })
                .unwrap();
            d.item_reaction(ItemReaction::LockdownDrag(Some(4000)))
                .unwrap();
            assert_eq!(d.values(drag, 1).unwrap()[0], 768.);
            d.item_reaction(ItemReaction::LockdownDrag(None)).unwrap();
            assert_eq!(d.values(drag, 1).unwrap()[0], 192.);
            assert_eq!(d.collision_scale(), [0.5; 3]);
            assert!(!d.item_stunned());
            d.item_reaction(ItemReaction::ClearUfo).unwrap();
            assert_eq!(d.values(drag, 1).unwrap()[0], 48.);
            d.map_handlers(2000., false).unwrap();
            assert_eq!(d.values(drag, 1).unwrap()[0], 48.);
            assert_eq!(d.collision_scale(), [0.5; 3]);
            d.map_handlers(2500., false).unwrap();
            assert_eq!(d.values(drag, 1).unwrap()[0], 12.);
            assert_eq!(
                &d.packet.as_wire()[frame_word::TARGET_SCALE..frame_word::START_SCALE],
                &[1.; 3]
            );
            d.map_handlers(3000., false).unwrap();
            assert_eq!(d.values(drag, 1).unwrap()[0], 3.);
        });
    }
    #[test]
    fn stacking_refresh_expiry_and_disposal_mutate_the_current_native_drag() {
        driver_test(|d| {
            d.local_item_hit("frost", 1, 2000., None).unwrap();
            d.local_item_hit("frost", 1, 2200., None).unwrap();
            assert_eq!(
                d.values(RuntimeField::LiveDragFactor.word(), 1).unwrap()[0],
                6.
            );
            d.local_item_hit("tombStone", 2, 3000., None).unwrap();
            assert_eq!(
                d.values(RuntimeField::LiveDragFactor.word(), 1).unwrap()[0],
                36.
            );
            assert_eq!(d.local_item_frost_factor(), 12.);
            d.local_item_update(2000.).unwrap();
            assert_eq!(
                d.values(RuntimeField::LiveDragFactor.word(), 1).unwrap()[0],
                36.
            );
            // Another owner can change drag while frost is active. Leave divides
            // that current value, rather than restoring an old captured base.
            d.put(RuntimeField::LiveDragFactor.word(), &[48.]).unwrap();
            d.local_item_update(2200.).unwrap();
            assert_eq!(
                d.values(RuntimeField::LiveDragFactor.word(), 1).unwrap()[0],
                24.
            );
            assert_eq!(d.local_item_frost_factor(), 6.);
            d.dispose_local_items().unwrap();
            assert_eq!(
                d.values(RuntimeField::LiveDragFactor.word(), 1).unwrap()[0],
                4.
            );
            assert_eq!(d.local_item_effects_state(), [1., 0., 0., 0., 0., 0.]);
            d.dispose_local_items().unwrap();
            assert_eq!(
                d.values(RuntimeField::LiveDragFactor.word(), 1).unwrap()[0],
                4.
            );
        });
    }
    #[test]
    fn hammer_overlaps_other_locks_and_press_releases_after_its_half_window() {
        driver_test(|d| {
            assert!(d.local_item_hit("press", 9, 3000., None).is_err());
            d.local_item_hit("press", 1, 3000., Some(1000.)).unwrap();
            d.local_item_hit("movingUfo", 2, 4000., None).unwrap();
            d.local_item_update(1000.).unwrap();
            assert!(d.flag(Flag::FullPhysicsBypass).unwrap());
            assert_eq!(
                &d.packet.as_wire()[frame_word::VISUAL_X..frame_word::HAS_TRANSITION_ANCHOR],
                &[f(1.2), f(1.2), f(0.2)]
            );
            d.local_item_update(2000.).unwrap();
            assert!(!d.flag(Flag::VisualScaleRestorePending).unwrap());
            d.local_item_update(2001.).unwrap();
            assert!(
                d.flag(Flag::FullPhysicsBypass).unwrap(),
                "UFO still holds the bypass"
            );
            assert!(
                d.flag(Flag::VisualScaleRestorePending).unwrap(),
                "press leaves its existing restore curve pending"
            );
            d.local_item_hit("hammer", 3, 5000., None).unwrap();
            d.local_item_update(4000.).unwrap();
            assert!(d.flag(Flag::FullPhysicsBypass).unwrap());
            d.local_item_update(5000.).unwrap();
            assert!(!d.flag(Flag::FullPhysicsBypass).unwrap());
            assert_eq!(d.local_item_effects_state(), [1., 0., 0., 0., 0., 0.]);
        });
    }
    #[test]
    fn beam_uses_existing_event_restore_and_contact_reuses_native_hard_press() {
        driver_test(|d| {
            d.local_item_hit("robotBeam", 1, 5000., Some(1000.))
                .unwrap();
            assert_eq!(
                &d.packet.as_wire()[frame_word::PRIMARY_SCALE..frame_word::START_SCALE],
                &[f(0.3); 9]
            );
            assert_eq!(
                d.values(RuntimeField::LiveDragFactor.word(), 1).unwrap()[0],
                9.
            );
            d.local_item_update(4999.).unwrap();
            assert_eq!(
                d.values(RuntimeField::EventScaleMode.word(), 1).unwrap()[0],
                0.
            );
            d.local_item_update(5000.).unwrap();
            assert_eq!(
                d.values(RuntimeField::EventScaleMode.word(), 1).unwrap()[0],
                1.
            );
            assert_eq!(
                &d.packet.as_wire()[frame_word::TARGET_SCALE..frame_word::START_SCALE],
                &[1.; 3]
            );
            assert_eq!(
                &d.packet.as_wire()[frame_word::PRIMARY_SCALE..frame_word::SECONDARY_SCALE],
                &[f(0.3); 3]
            );
            assert_eq!(
                d.values(RuntimeField::LiveDragFactor.word(), 1).unwrap()[0],
                3.
            );
            d.put(kart_word::VELOCITY, &[10., 20., 30., 1., 2., 3.])
                .unwrap();
            d.local_item_hit("robotBeamContact", 2, 7000., Some(5100.))
                .unwrap();
            assert_eq!(d.values(kart_word::VELOCITY, 6).unwrap(), vec![0.; 6]);
            assert_eq!(
                d.values(RuntimeField::ObstacleSuppressionRemainingMs.word(), 2)
                    .unwrap(),
                vec![500., 1.]
            );
            assert!(d.flag(Flag::ObstacleSuppressionLatch).unwrap());
            assert!(d.flag(Flag::PressProtected1C0).unwrap());
            assert!(d.events.chunks_exact(6).any(|event| event[0] == 2.));
            d.local_item_update(5100.).unwrap();
            assert!(d.flag(Flag::FullPhysicsBypass).unwrap());
            d.dispose_local_items().unwrap();
            assert!(!d.flag(Flag::FullPhysicsBypass).unwrap());
        });
    }
}
