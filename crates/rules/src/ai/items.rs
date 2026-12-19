use super::{f, Driver, Result, V};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Window {
    at: u32,
    until: u32,
}

impl Window {
    fn validate(self) -> Result<Self> {
        if self.at >= self.until {
            return Err("Invalid AI item time window");
        }
        Ok(self)
    }

    fn active(self, now: u32) -> bool {
        self.at <= now && now < self.until
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Affect {
    #[serde(flatten)]
    window: Window,
    scene: u32,
    node: u32,
    anchor: [f64; 16],
    rotation_only: bool,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub(super) enum Command {
    Affect(Affect),
    Silence(Window),
    Flatten(Window),
    Slow {
        #[serde(flatten)]
        window: Window,
        item: u32,
        event: u32,
    },
    Drag {
        #[serde(flatten)]
        window: Window,
        effect: String,
        event: u32,
    },
    Clear {
        item: u32,
    },
    Boost {
        at: u32,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SpeedSource {
    Item(u32, u32),
    Drag(u32),
}

struct SpeedWindow {
    window: Window,
    factor: f64,
}

#[derive(Default)]
pub(super) struct Items {
    affect: Option<Affect>,
    pub(super) affect_basis: Option<[f64; 16]>,
    silence: Vec<Window>,
    flatten: Vec<Window>,
    slow: BTreeMap<SpeedSource, SpeedWindow>,
}

impl Items {
    pub(super) fn stunned(&self, now: u32) -> bool {
        self.affect
            .as_ref()
            .is_some_and(|affect| affect.window.active(now))
    }

    pub(super) fn flattened(&self, now: u32) -> bool {
        self.flatten.iter().any(|window| window.active(now))
    }

    fn silenced(&self, now: u32) -> bool {
        self.silence.iter().any(|window| window.active(now))
    }

    pub(super) fn speed_factor(&self, now: u32) -> f64 {
        self.slow
            .values()
            .filter(|effect| effect.window.active(now))
            .map(|effect| effect.factor)
            .product()
    }

    fn set_speed(
        &mut self,
        source: SpeedSource,
        window: Window,
        factor: f64,
        now: u32,
    ) -> Result<()> {
        window.validate()?;
        self.slow.retain(|_, effect| effect.window.until > now);
        if window.until > now
            && self
                .slow
                .get(&source)
                .is_none_or(|old| old.window.at <= window.at)
        {
            if self.slow.len() == 64 && !self.slow.contains_key(&source) {
                return Err("AI item speed factor capacity");
            }
            self.slow.insert(source, SpeedWindow { window, factor });
        }
        Ok(())
    }
}

impl Driver {
    pub(super) fn item_command(&mut self, command: Command) -> Result<()> {
        match command {
            Command::Affect(effect) => {
                effect.window.validate()?;
                if effect.scene == 0 || effect.anchor.iter().any(|value| !value.is_finite()) {
                    return Err("Invalid AI item motion binding");
                }
                if effect.window.until > self.last_tick
                    && self
                        .items
                        .affect
                        .as_ref()
                        .is_none_or(|old| old.window.at <= effect.window.at)
                {
                    self.items.affect = Some(effect);
                }
            }
            Command::Silence(window) | Command::Flatten(window) => {
                window.validate()?;
                let entries = match command {
                    Command::Silence(_) => &mut self.items.silence,
                    _ => &mut self.items.flatten,
                };
                entries.retain(|entry| entry.until > self.last_tick);
                if window.until > self.last_tick {
                    if entries.len() == 64 {
                        return Err("AI item control window capacity");
                    }
                    entries.push(window);
                }
            }
            Command::Slow {
                window,
                item,
                event,
            } => {
                let source = match item {
                    3 => SpeedSource::Item(item, event),
                    26 => SpeedSource::Item(item, 0),
                    24 | 46 => SpeedSource::Item(24, 0),
                    _ => return Err("Invalid AI speed factor item"),
                };
                self.items.set_speed(source, window, 0.5, self.last_tick)?;
            }
            Command::Drag {
                window,
                effect,
                event,
            } => {
                let factor = openkart_simulation::race_driver::ai_item_drag_multiplier(&effect)
                    .ok_or("Invalid AI drag effect")?;
                self.items.set_speed(
                    SpeedSource::Drag(event),
                    window,
                    1. / factor,
                    self.last_tick,
                )?;
            }
            Command::Clear {
                item: item @ (3 | 26),
            } => {
                self.items.slow.retain(
                    |source, _| !matches!(source, SpeedSource::Item(kind, _) if *kind == item),
                );
            }
            Command::Clear { .. } => return Err("Invalid AI speed factor clear"),
            Command::Boost { at } => {
                if at.saturating_add(self.parameters.booster_duration) > self.last_tick
                    && !self.items.stunned(at)
                    && !self.items.silenced(at)
                    && !self.items.flattened(at)
                    && (!self.state.boosting || self.booster_started_at <= at)
                {
                    self.booster_started_at = at;
                    self.state.boosting = true;
                }
            }
        }
        Ok(())
    }

    pub(super) fn update_item_motion(
        &mut self,
        now: u32,
        sample: impl FnOnce(u32, u32, f64) -> Result<[f64; 16]>,
    ) -> Result<bool> {
        if self.items.stunned(now) {
            let effect = self.items.affect.as_ref().unwrap();
            let basis = sample(effect.scene, effect.node, f64::from(now - effect.window.at))?;
            if !effect.rotation_only {
                let a = &effect.anchor;
                let position: [f64; 3] = std::array::from_fn(|r| {
                    a[r] * basis[12] + a[4 + r] * basis[13] + a[8 + r] * basis[14] + a[12 + r]
                });
                self.state.position = V::read(&position);
            }
            self.items.affect_basis = Some(basis);
            self.stop_for_item(now);
            self.last_tick = now;
            self.state.previous_position = self.state.position;
            self.course_position = self.state.position.course();
            return Ok(true);
        }
        if self
            .items
            .affect
            .as_ref()
            .is_some_and(|effect| now >= effect.window.until)
        {
            let effect = self.items.affect.take().unwrap();
            if self.items.affect_basis.take().is_some() && !effect.rotation_only {
                self.state.position = V::read(&effect.anchor[12..15]);
                self.state.previous_position = self.state.position;
                self.course_position = self.state.position.course();
                self.stuck_position = self.state.position;
            }
        }
        Ok(false)
    }

    pub(super) fn update_item_controls(&mut self, now: u32) -> bool {
        let items = &mut self.items;
        items.silence.retain(|window| window.until > now);
        items.flatten.retain(|window| window.until > now);
        items.slow.retain(|_, effect| effect.window.until > now);
        let silenced = items.silenced(now);
        let held = silenced || items.flattened(now);
        self.state.suppress_turn_status = silenced;
        if held {
            self.stop_for_item(now);
        }
        held
    }

    fn stop_for_item(&mut self, now: u32) {
        self.state.speed = 0.;
        self.state.velocity = V::default();
        self.state.boosting = false;
        self.state.status = 0;
        self.state.steering = 0.;
        self.state.turning = false;
        self.stuck_at = now;
        self.stuck_position = self.state.position;
    }

    pub(super) fn scaled_item_distance(&self, distance: f64, now: u32) -> f64 {
        f(distance * self.items.speed_factor(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{Initial, Parameters};

    fn driver() -> Driver {
        Driver::shared(Initial {
            player_id: "ai-1".into(),
            actor: 1,
            parameters: Parameters {
                acceleration: 15.,
                base_speed: 36.,
                booster_acceleration_multiplier: 2.,
                booster_check_gap: 1000,
                booster_duration: 3000,
                target_rank: 0,
                corner_low: 0.7,
                collide_factor: 1.,
                collide_speed_down: 0.5,
                collide_mass: 100.,
            },
            position: V::new(8., 22., 1.),
            matrix: [1., 0., 0., 0., 1., 0., 0., 0., 1.],
            up: V::new(0., 0., 1.),
            path_number: 0,
            now: 11000,
            half_width: 1.,
            half_length: 1.,
        })
    }

    #[test]
    fn late_motion_holds_speed_and_routes_then_restores_ground_and_contact() {
        let mut driver = driver();
        driver.state.speed = 30.;
        driver.item_command(Command::Boost { at: 11000 }).unwrap();
        let command = serde_json::from_value(serde_json::json!({
            "kind":"affect", "at":12000, "until":14000, "scene":17, "node":3,
            "rotationOnly":false, "anchor":[1.,0.,0.,0.,0.,1.,0.,0.,0.,0.,1.,0.,8.,22.,1.,1.]
        }))
        .unwrap();
        driver.item_command(command).unwrap();
        assert!(driver.items.stunned(12000));
        let lift = driver
            .update_item_motion(12600, |scene, node, age| {
                assert_eq!((scene, node, age), (17, 3, 600.));
                Ok([
                    0., 1., 0., 0., -1., 0., 0., 0., 0., 0., 1., 0., 0., 0., 3., 1.,
                ])
            })
            .unwrap();
        assert!(lift);
        assert_eq!(driver.state.position, V::new(8., 22., 4.));
        assert_eq!(driver.state.previous_position, driver.state.position);
        assert_eq!(driver.course_position, driver.state.position.course());
        assert_eq!((driver.state.speed, driver.last_tick), (0., 12600));
        assert!(!driver.state.boosting);
        assert_eq!(driver.items.affect_basis.unwrap()[1], 1.);
        assert!(!driver
            .update_item_motion(14000, |_, _, _| panic!("retired scene sampled"))
            .unwrap());
        assert!(!driver.items.stunned(14000));
        assert_eq!(driver.state.position, V::new(8., 22., 1.));
    }

    #[test]
    fn even_without_motion_tracks_original_drag_factors_stack_and_expire() {
        let mut driver = driver();
        for (effect, event, until) in [
            ("frost", 1, 16000),
            ("tombStone", 2, 14000),
            ("robotBeam", 3, 13000),
        ] {
            driver
                .item_command(Command::Drag {
                    window: Window { at: 12000, until },
                    effect: effect.into(),
                    event,
                })
                .unwrap();
        }
        assert_eq!(driver.scaled_item_distance(36., 11999), 36.);
        assert_eq!(driver.scaled_item_distance(36., 12500), 1.);
        assert_eq!(driver.scaled_item_distance(36., 13000), 3.);
        assert_eq!(driver.scaled_item_distance(36., 14000), 18.);
        assert_eq!(driver.scaled_item_distance(36., 16000), 36.);
    }

    #[test]
    fn control_windows_stack_and_only_racing_uses_periodic_boost() {
        let mut driver = driver();
        let mut seed = 12345;
        driver.check_periodic_booster(&mut seed, 11000, 1, true, false);
        assert!(!driver.state.boosting);
        assert_eq!(seed, 12345);
        driver.check_periodic_booster(&mut seed, 11000, 1, false, false);
        assert!(driver.state.boosting);
        assert_ne!(seed, 12345);
        driver.state.speed = 28.;
        driver
            .item_command(Command::Silence(Window {
                at: 11500,
                until: 12500,
            }))
            .unwrap();
        driver
            .item_command(Command::Flatten(Window {
                at: 12000,
                until: 13000,
            }))
            .unwrap();
        assert!(driver.update_item_controls(12100));
        assert_eq!(driver.state.speed, 0.);
        assert!(driver.state.suppress_turn_status);
        assert!(!driver.state.boosting);
        assert!(driver.update_item_controls(12500));
        assert!(driver.items.flattened(12500));
        assert!(!driver.state.suppress_turn_status);
        assert!(!driver.update_item_controls(13000));
        assert!(!driver.items.flattened(13000));
        driver.item_command(Command::Boost { at: 13000 }).unwrap();
        assert!(driver.state.boosting);
        assert_eq!(driver.booster_started_at, 13000);
        let window = Window {
            at: 13000,
            until: 15000,
        };
        for item in [3, 26, 46] {
            driver
                .item_command(Command::Slow {
                    window,
                    item,
                    event: 12,
                })
                .unwrap();
        }
        assert_eq!(driver.scaled_item_distance(24., 13500), 3.);
        driver.item_command(Command::Clear { item: 3 }).unwrap();
        driver.item_command(Command::Clear { item: 26 }).unwrap();
        assert_eq!(driver.scaled_item_distance(24., 13500), 12.);
        assert_eq!(driver.scaled_item_distance(24., 15000), 24.);
    }
}
