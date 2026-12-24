//! Map item handlers and pose effects, in coordinator order.
use super::*;
use crate::app_runtime::Kernel;
use crate::kart::layout::{kart_word, Flag, RuntimeField};
use crate::track::native::{MapCommand, MapObservation};
use crate::track::MapItemKind;
type M = [f64; 16];
fn identity() -> M {
    [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ]
}

/// The map handlers borrow only their actual authority. The ordered map list
/// stays in Driver for the entire stage, including callbacks and failed items.
pub(super) struct MapContext<'a, K: Kernel> {
    pub kernel: &'a mut K,
    pub events: &'a mut Vec<f64>,
    pub affect_basis: &'a mut Option<M>,
    pub interaction: &'a bool,
}
impl<K: Kernel> MapContext<'_, K> {
    fn kernel(&mut self) -> &mut K {
        self.kernel
    }
    fn values(&mut self, offset: usize, count: usize) -> Result<Vec<f64>> {
        values_with(self.kernel, offset, count)
    }
    fn flag(&mut self, id: Flag) -> Result<bool> {
        flag_with(self.kernel, id)
    }
    fn set_flag(&mut self, id: Flag, value: bool) -> Result<()> {
        set_flag_with(self.kernel, id, value)
    }
    fn kart_anchor(&mut self, upright: bool) -> Result<M> {
        kart_anchor_with(self.kernel, upright)
    }
    fn apply_affect_sample(&mut self, anchor: M, basis: M, kind: MapItemKind) -> Result<()> {
        apply_affect_sample_with(self.kernel, self.affect_basis, anchor, basis, kind as u32)
    }
}

#[derive(Clone)]
struct PendingContact {
    token: u32,
    at: f64,
    velocity: [f64; 3],
    water: bool,
}
#[derive(Clone)]
struct Hit {
    start: f64,
    escape_at: Option<f64>,
    strokes: u8,
    forward: Option<f64>,
    recovery: Option<Recovery>,
}

#[derive(Clone)]
pub(super) struct Item {
    id: u32,
    kind: MapItemKind,
    radius: f64,
    water_radius: f64,
    source: Option<(u32, u32)>,
    pub anchor: M,
    pub affect_anchor: M,
    pub affect_scene: Option<u32>,
    fired: u32,
    pub models: Vec<(u32, u32)>,
    authoritative: bool,
    pub(super) contact_token: u32,
    pending: Option<PendingContact>,
    hit: Option<Hit>,
}
impl Item {
    pub(super) fn is_force_zone(&self) -> bool {
        self.kind == MapItemKind::ForceZone
    }
    pub(super) fn kind(&self) -> MapItemKind {
        self.kind
    }
    pub fn parse_with<K: Kernel>(kernel: &mut K, id: u32, row: &[f64]) -> Result<Self> {
        if row.len() < 24
            || row.iter().any(|v| !v.is_finite())
            || row[1] <= 0.
            || row[23] < 0.
            || row[23] > 32.
            || row[23].fract() != 0.
            || row.len() != 24 + row[23] as usize * 2
        {
            return Err("Invalid native map-item configuration");
        }
        let item = Self {
            id,
            kind: MapItemKind::from_word(row[0]).ok_or("Unknown native map-item kind")?,
            radius: row[1],
            water_radius: row[2],
            source: (row[3] >= 0.).then_some((row[3] as u32, row[4] as u32)),
            anchor: row[5..21].try_into().unwrap(),
            affect_anchor: identity(),
            affect_scene: (row[21] >= 0.).then_some(row[21] as u32),
            fired: row[22] as u32,
            models: row[24..]
                .chunks_exact(2)
                .map(|v| (v[0] as u32, v[1] as u32))
                .collect(),
            authoritative: false,
            contact_token: 0,
            pending: None,
            hit: None,
        };
        if !item.is_force_zone()
            && item
                .affect_scene
                .is_some_and(|scene| kernel.scene_client_matrix(scene, item.fired).is_none())
        {
            return Err("Foreign native map-item motion");
        }
        Ok(item)
    }
    fn call<K: Kernel>(
        &self,
        kernel: &mut K,
        command: MapCommand,
        time: f64,
        value: f64,
    ) -> Result<i32> {
        kernel.route(|track| track.apply_map_command(self.id, command, time, value))
    }
    pub fn state<K: Kernel>(&self, kernel: &mut K) -> Result<MapObservation> {
        kernel.route(|track| track.map_observation(self.id))
    }
    fn map_pose<K: Kernel>(&mut self, kernel: &mut K) -> Result<()> {
        if let Some((scene, node)) = self.source {
            self.anchor = kernel
                .scene_client_matrix(scene, node)
                .ok_or("Stale map-item placement source")?;
        }
        Ok(())
    }
    fn notify<K: Kernel>(&self, driver: &mut MapContext<'_, K>, kind: f64, at: f64, value: f64) {
        driver
            .events
            .extend([kind, at, self.id as f64, value, 0., 0.]);
    }
    fn transition<K: Kernel>(
        &mut self,
        driver: &mut MapContext<'_, K>,
        phase: u32,
        time: f64,
    ) -> Result<()> {
        if self.call(driver.kernel(), MapCommand::EndEffectOnExit, 0., 0.)? != 0 {
            self.end(driver, time)?;
        }
        self.call(driver.kernel(), MapCommand::SetPhase, time, phase as f64)?;
        if phase == 1 {
            self.map_pose(driver.kernel())?;
        }
        if let Some((_, scene)) = self.models.iter().find(|m| m.0 == phase) {
            driver.kernel().scene_play(*scene, time)?;
        }
        self.notify(driver, 6., time, phase as f64);
        Ok(())
    }
    fn affect<K: Kernel>(&self, driver: &mut MapContext<'_, K>, active: bool) -> Result<()> {
        if self.is_force_zone() {
            return Ok(());
        }
        driver.set_flag(
            if self.kind == MapItemKind::Banana {
                Flag::DriveSteeringSuppressed
            } else {
                Flag::FullPhysicsBypass
            },
            active,
        )?;
        let at = driver.values(RuntimeField::CurrentUpdateMs.word(), 1)?[0];
        driver
            .events
            .extend([2., at, (!active) as u8 as f64, 0., 0., 0.]);
        if !active {
            *driver.affect_basis = None;
        }
        Ok(())
    }
    fn kart_anchor<K: Kernel>(&self, driver: &mut MapContext<'_, K>, upright: bool) -> Result<M> {
        driver.kart_anchor(upright)
    }
    fn begin<K: Kernel>(&mut self, driver: &mut MapContext<'_, K>, time: f64) -> Result<()> {
        self.call(driver.kernel(), MapCommand::StartEffect, time, 0.)?;
        self.affect_anchor = self.kart_anchor(driver, self.kind != MapItemKind::Banana)?;
        if let Some(scene) = self.affect_scene {
            driver.kernel().scene_play(scene, time)?;
        }
        if !self.authoritative
            && matches!(
                self.kind,
                MapItemKind::Mine | MapItemKind::HiddenMine | MapItemKind::WaterMine
            )
        {
            // The frozen kart otherwise retains the ground sample from before impact.
            put_with(driver.kernel, kart_word::GROUNDED, &[0.])?;
            let escape_at = if self.kind == MapItemKind::WaterMine {
                let life = driver
                    .kernel
                    .route(|track| track.map_lifetime(self.id, 3))?;
                Some(time + (life as u32 / 2) as f64)
            } else {
                None
            };
            self.hit = Some(Hit {
                start: time,
                escape_at,
                strokes: 0,
                forward: None,
                recovery: None,
            });
        }
        self.affect(driver, true)?;
        self.notify(driver, 7., time, 1.);
        for column in 0..4 {
            let at = column * 4;
            driver.events.extend([
                8.,
                self.id as f64,
                column as f64,
                self.affect_anchor[at],
                self.affect_anchor[at + 1],
                self.affect_anchor[at + 2],
            ]);
        }
        Ok(())
    }
    fn end<K: Kernel>(&mut self, driver: &mut MapContext<'_, K>, time: f64) -> Result<()> {
        if self.call(driver.kernel(), MapCommand::StopEffect, 0., 0.)? != 0 {
            self.affect(driver, false)?;
            if let Some(hit) = &mut self.hit {
                let phase = if self.kind == MapItemKind::WaterMine {
                    8
                } else {
                    3
                };
                let life = driver
                    .kernel
                    .route(|track| track.map_lifetime(self.id, phase))?;
                let mut recovery = Recovery::default();
                recovery.start(time, life, hit.start);
                if let Some(at) = hit.forward {
                    recovery.forward(at);
                }
                hit.recovery = Some(recovery);
            }
            self.notify(driver, 7., time, 0.);
        }
        Ok(())
    }
    pub(super) fn press(&mut self, action: u32, time: f64) {
        let Some(hit) = &mut self.hit else { return };
        if time < hit.start {
            return;
        }
        match action {
            0 | 1 if hit.escape_at.is_some() && hit.recovery.is_none() => {
                if hit.strokes < 11 {
                    hit.strokes += 1;
                    if hit.strokes == 11 {
                        // A delayed tick can first visit an older field phase deadline.
                        hit.escape_at = hit.escape_at.map(|half| half.max(time));
                    }
                }
            }
            2 => {
                if let Some(recovery) = &mut hit.recovery {
                    recovery.forward(time);
                } else {
                    hit.forward = Some(time);
                }
            }
            _ => {}
        }
    }
    fn motion<K: Kernel>(&mut self, driver: &mut MapContext<'_, K>, time: f64) -> Result<()> {
        if matches!(self.kind, MapItemKind::Banana | MapItemKind::ForceZone) {
            self.affect_anchor = self.kart_anchor(driver, self.is_force_zone())?;
        }
        for column in 0..4 {
            let at = column * 4;
            driver.events.extend([
                8.,
                self.id as f64,
                column as f64,
                self.affect_anchor[at],
                self.affect_anchor[at + 1],
                self.affect_anchor[at + 2],
            ]);
        }
        if self.is_force_zone() {
            return Ok(());
        }
        let Some(scene) = self.affect_scene else {
            return Ok(());
        };
        let basis = driver.kernel().scene_sample(scene, self.fired, time)?;
        // Shared f64 pose multiplication used by dynamic item effects.
        driver.apply_affect_sample(self.affect_anchor, basis, self.kind)?;
        Ok(())
    }
    fn update_affect<K: Kernel>(
        &mut self,
        driver: &mut MapContext<'_, K>,
        time: f64,
    ) -> Result<()> {
        let result = self.call(driver.kernel(), MapCommand::SampleEffect, time, 0.)?;
        if result == 0 {
            return Ok(());
        }
        let timing = driver
            .kernel()
            .route(|track| Ok(track.map_effect_timing()))?;
        self.motion(driver, timing.sample)?;
        if result == 2 {
            self.end(driver, timing.end)?;
        } else if self
            .hit
            .as_ref()
            .is_some_and(|hit| hit.strokes == 11 && hit.escape_at.is_some_and(|at| time >= at))
        {
            self.end(driver, time)?;
        }
        Ok(())
    }
    pub fn slot12<K: Kernel>(&mut self, driver: &mut MapContext<'_, K>, time: f64) -> Result<()> {
        let code = self.call(driver.kernel(), MapCommand::PrepareTick, time, 0.)?;
        if code == 0 {
            return Ok(());
        }
        if code == 2 {
            if let Some((_, scene)) = self.models.iter().find(|m| m.0 == 1) {
                driver.kernel().scene_play(*scene, time)?;
            }
            self.notify(driver, 6., time, 1.);
        }
        if code != 3 {
            let mut iterations = 0;
            while self.call(driver.kernel(), MapCommand::CheckExpiry, 0., 0.)? != 0 {
                iterations += 1;
                if iterations > 4096 {
                    return Err("Native map-item transition budget");
                }
                let at = driver.kernel().route(|track| Ok(track.map_phase_end()))?;
                self.update_affect(driver, at)?;
                if self.state(driver.kernel())?.phase == 1. {
                    self.map_pose(driver.kernel())?;
                }
                let phase = self.call(driver.kernel(), MapCommand::AdvancePhase, at, 0.)?;
                if phase != 0 {
                    self.transition(driver, phase as u32, at)?;
                }
            }
            self.update_affect(driver, time)?;
        }
        // Personal recovery continues even when the field phase is idle.
        if let Some(recovery) = self.hit.as_mut().and_then(|hit| hit.recovery.as_mut()) {
            let active = driver.kernel.physics(|p| {
                if recovery.update_map(time, p.values()) {
                    p.item_recovery_boost();
                }
                Ok(recovery.active())
            })?;
            if !active {
                self.hit = None;
            }
        }
        if self.state(driver.kernel())?.phase == 1. {
            self.map_pose(driver.kernel())?;
        }
        Ok(())
    }
    fn overlaps<K: Kernel>(
        &self,
        driver: &mut MapContext<'_, K>,
        radius: f64,
        orientation: bool,
    ) -> Result<bool> {
        let v = driver.values(kart_word::POSITION, 18)?;
        let m = self.anchor;
        let f = crate::f;
        let x = f(v[0] - m[12]);
        let y = f(-v[2] - m[13]);
        let z = if self.is_force_zone() {
            0.
        } else {
            f(v[1] - m[14])
        };
        let distance = f(f(f(f(x * x) + f(y * y)) + f(z * z)).sqrt());
        let up = if self.kind == MapItemKind::HiddenMine {
            // Hidden-mine placement normalizes each authored column before
            // contact reads column 2; the authored meshes carry a 0.6 scale
            // factor in that column.
            let [x, y, z] = m[8..11].try_into().unwrap();
            let norm = f(f(f(f(x * x) + f(y * y)) + f(z * z)).sqrt());
            if norm != 0. {
                [f(x / norm), f(y / norm), f(z / norm)]
            } else {
                [0.; 3]
            }
        } else {
            [m[8], m[9], m[10]]
        };
        let align = f(f(f(v[15] * up[0]) + f(-v[17] * up[1])) + f(v[16] * up[2]));
        Ok(distance <= radius && (!orientation || align > 0.5))
    }
    pub fn slot13<K: Kernel>(&mut self, driver: &mut MapContext<'_, K>, time: f64) -> Result<()> {
        if self.pending.is_some() {
            return Ok(());
        }
        let decision = self.call(driver.kernel(), MapCommand::ContactPolicy, time, 0.)?;
        let can_affect = !driver.flag(Flag::FullPhysicsBypass)? && *driver.interaction;
        if decision == 1 {
            if can_affect && self.overlaps(driver, self.water_radius, false)? {
                self.call(driver.kernel(), MapCommand::RegisterWaterContact, 0., 0.)?;
                self.contact(driver, time, true)?;
            }
            return Ok(());
        }
        if decision & 2 == 0
            || !self.overlaps(driver, self.radius, decision & 8 != 0)?
            || decision & 4 != 0 && driver.flag(Flag::DriveSteeringSuppressed)?
        {
            return Ok(());
        }
        if can_affect && decision & 16 != 0 {
            return self.contact(driver, time, false);
        }
        let phase = self.call(
            driver.kernel(),
            MapCommand::ContactPhase,
            0.,
            can_affect as u8 as f64,
        )?;
        self.transition(driver, phase as u32, time)?;
        if phase == 2 && decision & 8 != 0 {
            self.begin(driver, time)?;
        }
        Ok(())
    }
    fn contact<K: Kernel>(
        &mut self,
        driver: &mut MapContext<'_, K>,
        at: f64,
        water: bool,
    ) -> Result<()> {
        let velocity = driver.values(kart_word::VELOCITY, 3)?.try_into().unwrap();
        self.contact_token = self.contact_token.wrapping_add(1).max(1);
        self.pending = Some(PendingContact {
            token: self.contact_token,
            at,
            velocity,
            water,
        });
        if !self.authoritative {
            self.resolve(driver, self.contact_token, "hit", at)?;
        }
        Ok(())
    }
    pub(super) fn authority(&mut self, enabled: bool) {
        self.authoritative = enabled;
        self.invalidate_contact();
    }
    pub(super) fn invalidate_contact(&mut self) {
        self.hit = None;
        self.pending = None;
        self.contact_token = self.contact_token.wrapping_add(1).max(1);
    }
    pub(super) fn pending(&self) -> Option<serde_json::Value> {
        self.pending.as_ref().map(|p|serde_json::json!({"index":self.id,"token":p.token,"time":p.at,"entryVelocity":p.velocity}))
    }
    pub(super) fn resolve<K: Kernel>(
        &mut self,
        driver: &mut MapContext<'_, K>,
        token: u32,
        outcome: &str,
        at: f64,
    ) -> Result<bool> {
        if self.pending.as_ref().is_none_or(|p| p.token != token) {
            return Ok(false);
        }
        if !at.is_finite() || !["hit", "eat", "shield", "escape", "ignore"].contains(&outcome) {
            return Err("Invalid authoritative map contact result");
        }
        let contact = self.pending.take().unwrap();
        if outcome == "ignore" {
            return Ok(true);
        }
        if contact.water {
            if outcome == "hit" || outcome == "escape" {
                self.begin(driver, at)?;
            }
            return Ok(true);
        }
        if outcome == "hit" {
            self.transition(driver, 2, at)?;
            if self.is_force_zone() {
                let life = driver
                    .kernel
                    .route(|track| track.map_contact_lifetime(self.id))?;
                driver.kernel.physics(|p| {
                    p.force_zone(at, life, contact.velocity);
                    Ok(())
                })?;
            }
            self.begin(driver, at)?;
        } else {
            let phase = if self.kind == MapItemKind::HiddenMine {
                // Hidden mines have a two-way contact callback: all rejected
                // hits follow the shield phase rather than the mine eat branch.
                7
            } else if outcome == "eat" {
                if matches!(self.kind, MapItemKind::Banana | MapItemKind::ForceZone) {
                    3
                } else {
                    4
                }
            } else if self.kind == MapItemKind::Banana {
                5
            } else if self.is_force_zone() {
                4
            } else {
                7
            };
            self.transition(driver, phase, at)?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_runtime::{self as core, KernelParams};
    use bevy_ecs::{system::SystemState, world::World};

    fn item(id: u32) -> Item {
        Item {
            id,
            kind: MapItemKind::WaterMine,
            radius: 2.,
            water_radius: 2.,
            source: None,
            anchor: identity(),
            affect_anchor: identity(),
            affect_scene: None,
            fired: 0,
            models: Vec::new(),
            authoritative: false,
            contact_token: 0,
            pending: None,
            hit: None,
        }
    }

    #[test]
    fn water_escape_releases_only_the_hit_at_half_life() {
        let mut world = World::new();
        for (count, release) in [(10, 2100.), (11, 1100.)] {
            core::in_world(&mut world, || {
                core::prepare();
                assert_eq!(crate::track::track_configure(1, 0, 0, 0, 0, 1), 0);
                let mut kernel = core::LegacyKernel;
                set_flag_with(&mut kernel, Flag::ItemRecoveryBoost, false).unwrap();
                kernel.buffer(3, 10, 0, 8, 1, Some(&[2.])).unwrap();
                kernel
                    .buffer(3, 11, 0, 2, 2, Some(&[3000., 2000.]))
                    .unwrap();
                let mut mine = item(0);
                let mut events = vec![];
                let mut basis = None;
                let mut ctx = MapContext {
                    kernel: &mut kernel,
                    events: &mut events,
                    affect_basis: &mut basis,
                    interaction: &true,
                };
                mine.slot12(&mut ctx, 100.).unwrap();
                mine.slot13(&mut ctx, 100.).unwrap();
                mine.slot13(&mut ctx, 100.).unwrap();
                for i in 0..count {
                    mine.press(0, 200. + i as f64);
                }
                mine.slot12(&mut ctx, release - 1.).unwrap();
                assert!(ctx.flag(Flag::FullPhysicsBypass).unwrap());
                mine.press(2, release - 1.);
                mine.slot12(&mut ctx, release).unwrap();
                assert!(!ctx.flag(Flag::FullPhysicsBypass).unwrap());
                assert!(!mine.state(ctx.kernel).unwrap().effect_active);
                assert_eq!(mine.state(ctx.kernel).unwrap().phase, 2.);
                mine.slot13(&mut ctx, release + 1.).unwrap();
                assert!(!mine.state(ctx.kernel).unwrap().effect_active);
                assert!(ctx
                    .events
                    .chunks_exact(6)
                    .any(|row| row == [7., release, 0., 0., 0., 0.]));
                put_with(ctx.kernel, kart_word::GROUNDED, &[1.]).unwrap();
                put_with(ctx.kernel, kart_word::THROTTLE, &[1.]).unwrap();
                mine.slot12(&mut ctx, release + 10.).unwrap();
                assert!(ctx.flag(Flag::ItemRecoveryBoost).unwrap());
                assert!(mine.hit.is_none());
                crate::track::track_dispose();
            });
        }
    }

    #[test]
    fn map_recovery_uses_first_ground_and_vehicle_window_once() {
        let mut world = World::new();
        for kind in [MapItemKind::Mine, MapItemKind::HiddenMine] {
            for (extended, offset, accepted) in [
                (false, -251., false),
                (false, -250., true),
                (false, 100., true),
                (false, 101., false),
                (true, -2250., true),
                (true, 2100., true),
                (true, 2101., false),
            ] {
                core::in_world(&mut world, || {
                    core::prepare();
                    assert_eq!(crate::track::track_configure(1, 0, 0, 0, 0, 1), 0);
                    let mut kernel = core::LegacyKernel;
                    set_flag_with(&mut kernel, Flag::ItemRecoveryBoost, false).unwrap();
                    kernel
                        .buffer(3, 10, 0, 8, 1, Some(&[kind as u32 as f64]))
                        .unwrap();
                    kernel
                        .buffer(3, 11, 0, 2, 2, Some(&[2000., 3000.]))
                        .unwrap();
                    put_with(&mut kernel, EXTENDED_RECOVERY, &[extended as u8 as f64]).unwrap();
                    put_with(&mut kernel, kart_word::THROTTLE, &[1.]).unwrap();
                    let mut mine = item(0);
                    mine.kind = kind;
                    let mut events = vec![];
                    let mut basis = None;
                    let mut ctx = MapContext {
                        kernel: &mut kernel,
                        events: &mut events,
                        affect_basis: &mut basis,
                        interaction: &true,
                    };
                    mine.slot12(&mut ctx, 100.).unwrap();
                    mine.contact(&mut ctx, 100., false).unwrap();
                    if offset < 0. {
                        mine.press(2, 2400. + offset);
                    }
                    mine.slot12(&mut ctx, 2100.).unwrap();
                    assert_eq!(mine.state(ctx.kernel).unwrap().phase, 3.);
                    assert!(!ctx.flag(Flag::ItemRecoveryBoost).unwrap());
                    put_with(ctx.kernel, kart_word::GROUNDED, &[1.]).unwrap();
                    mine.slot12(&mut ctx, 2400.).unwrap();
                    if offset > 0. {
                        mine.press(2, 2400. + offset);
                        mine.slot12(&mut ctx, 2400. + offset).unwrap();
                    }
                    assert_eq!(ctx.flag(Flag::ItemRecoveryBoost).unwrap(), accepted);
                    if accepted {
                        assert!(mine.hit.is_none());
                    }
                    crate::track::track_dispose();
                });
            }
        }
    }

    #[test]
    fn map_recovery_request_respects_lock_and_throttle_before_replacing_state() {
        let mut world = World::new();
        core::in_world(&mut world, || {
            core::prepare();
            let mut kernel = core::LegacyKernel;
            for state in [2., 10.] {
                for (locked, throttle, accepted) in
                    [(true, 1., false), (false, 0., false), (false, 1., true)]
                {
                    put_with(
                        &mut kernel,
                        RuntimeField::PhysicsState.word(),
                        &[state, 300.],
                    )
                    .unwrap();
                    let timer = if state == 2. {
                        RuntimeField::DriftLifecycleB44
                    } else {
                        RuntimeField::DualBoosterMode
                    };
                    put_with(&mut kernel, timer.word(), &[3.]).unwrap();
                    put_with(&mut kernel, kart_word::THROTTLE, &[throttle]).unwrap();
                    set_flag_with(&mut kernel, Flag::RaceMotionLocked, locked).unwrap();
                    set_flag_with(&mut kernel, Flag::ItemRecoveryBoost, false).unwrap();
                    kernel
                        .physics(|p| {
                            p.item_recovery_boost();
                            Ok(())
                        })
                        .unwrap();
                    assert_eq!(
                        flag_with(&mut kernel, Flag::ItemRecoveryBoost).unwrap(),
                        accepted
                    );
                    assert_eq!(
                        values_with(&mut kernel, timer.word(), 1).unwrap(),
                        [if accepted { 0. } else { 3. }]
                    );
                    assert_eq!(
                        values_with(&mut kernel, RuntimeField::PhysicsState.word(), 2).unwrap(),
                        if accepted { [1., 1000.] } else { [state, 300.] }
                    );
                }
            }
        });
    }

    #[test]
    fn missing_affect_never_emits_a_track_scene_placement() {
        let mut world = World::new();
        core::in_world(&mut world, || {
            core::prepare();
            assert_eq!(crate::track::track_configure(1, 0, 0, 0, 0, 1), 0);
            let mut driver = Driver::new(&[0.; 38], 0, None).unwrap();
            let mut row = vec![1., 2., 0., -1., 0.];
            row.extend(identity());
            row.extend([-1., 0., 0.]);
            driver.maps = vec![Item::parse_with(&mut core::LegacyKernel, 0, &row).unwrap()];
            assert!(driver.scene_placements().unwrap().is_empty());
        });
    }

    #[test]
    fn water_mine_rearms_phase_and_effect_clocks_independently() {
        let mut world = World::new();
        core::in_world(&mut world, || {
            core::prepare();
            assert_eq!(crate::track::track_configure(1, 0, 0, 0, 0, 1), 0);
            let mut kernel = core::LegacyKernel;
            kernel.buffer(3, 10, 0, 8, 1, Some(&[2.])).unwrap();
            kernel
                .buffer(3, 11, 0, 2, 4, Some(&[1000., 2100., 0., 1500.]))
                .unwrap();
            let mut driver = Driver::new(&[0.; 38], 0, None).unwrap();
            let mut mine = item(0);
            mine.models
                .push((2, crate::scene::scene_create(1, 0, 0, 0, 0, 1) as u32));
            mine.affect_scene = Some(crate::scene::scene_create(1, 0, 0, 0, 0, 1) as u32);
            driver.maps.push(mine);
            let mut d = DriverKernel {
                driver: &mut driver,
                kernel: &mut kernel,
            };
            for at in [100, 4100] {
                d.map_handlers(at as f64, false).unwrap();
                d.map_handlers(at as f64, true).unwrap();
                d.map_handlers((at + 10) as f64, true).unwrap();
                let rows = d.scene_placements().unwrap();
                assert_eq!(rows[0].restart_at, Some(at));
                assert_eq!(rows[1].restart_at, Some(at + 10));
                assert!(rows.iter().all(|row| row.visible));
                if at == 4100 {
                    // Retry while the second hit is still active.
                    break;
                }
                // No authored motion in this fixture. Expire the effect without sampling it.
                let scene = d.driver.maps[0].affect_scene.take();
                d.map_handlers((at + 2600) as f64, false).unwrap();
                d.driver.maps[0].affect_scene = scene;
                assert!(d
                    .scene_placements()
                    .unwrap()
                    .iter()
                    .all(|row| !row.visible && row.restart_at.is_none()));
            }
            d.kernel.route(|track| track.reset_map(0)).unwrap();
            assert!(d
                .scene_placements()
                .unwrap()
                .iter()
                .all(|row| row.restart_at.is_none()));
        });
    }

    #[test]
    fn shared_banana_without_art_still_contacts_and_reappears() {
        let mut world = World::new();
        core::in_world(&mut world, || {
            core::prepare();
            assert_eq!(crate::track::track_configure(1, 0, 0, 0, 0, 1), 0);
            let mut kernel = core::LegacyKernel;
            kernel.buffer(3, 10, 0, 8, 1, Some(&[1.])).unwrap();
            kernel.buffer(3, 11, 0, 2, 1, Some(&[100.])).unwrap();
            put_with(&mut kernel, kart_word::UP, &[0., 1., 0.]).unwrap();
            let mut events = Vec::new();
            let mut basis = None;
            let mut context = MapContext {
                kernel: &mut kernel,
                events: &mut events,
                affect_basis: &mut basis,
                interaction: &true,
            };
            let mut banana = item(0);
            banana.kind = MapItemKind::Banana;
            banana.slot12(&mut context, 100.).unwrap();
            banana.slot13(&mut context, 110.).unwrap();
            assert_eq!(banana.state(context.kernel).unwrap().phase, 2.);
            assert!(context.flag(Flag::DriveSteeringSuppressed).unwrap());
            banana.slot12(&mut context, 210.).unwrap();
            assert_eq!(banana.state(context.kernel).unwrap().phase, 1.);
            assert!(!context.flag(Flag::DriveSteeringSuppressed).unwrap());
            assert!(events
                .chunks_exact(6)
                .any(|row| row == [7., 110., 0., 1., 0., 0.]));
            assert!(events
                .chunks_exact(6)
                .any(|row| row == [6., 210., 0., 1., 0., 0.]));
        });
    }

    #[test]
    fn resident_map_stages_keep_order_and_partial_results_without_taking_owners() {
        let mut world = World::new();
        let mut driver = core::in_world(&mut world, || {
            core::prepare();
            assert_eq!(crate::track::track_configure(1, 0, 0, 0, 0, 3), 0);
            // Water's initial slot13 changes phase without starting a motion
            // asset. Missing map 99 then fails before map two is visited.
            core::buffer(3, 10, 0, 8, 1, Some(&[2.])).unwrap();
            Driver::new(&[0.; 38], 0, None).unwrap()
        });
        driver.maps = vec![item(0), item(99), item(2)];
        let pointer = driver.maps.as_ptr();
        let mut state = SystemState::<KernelParams>::new(&mut world);
        let mut kernel = state.get_mut(&mut world);
        assert!(!crate::ecs_storage::app_scope_active());
        assert_eq!(
            driver.with_kernel(&mut kernel).map_handlers(100., false),
            Err("Native map-item rule rejected")
        );
        assert_eq!(driver.maps.as_ptr(), pointer);
        assert_eq!(driver.maps.len(), 3);
        assert_eq!(driver.events, [6., 100., 0., 1., 0., 0.]);
        assert_eq!(
            kernel.buffer(3, 10, 0, 0, 4, None).unwrap(),
            [1., 100., 1., 100.]
        );
        assert_eq!(
            kernel.buffer(3, 10, 2, 0, 4, None).unwrap(),
            [1., 0., 0., 0.]
        );

        assert_eq!(
            driver.with_kernel(&mut kernel).map_handlers(101., true),
            Err("Native map-item rule rejected")
        );
        assert_eq!(driver.maps.as_ptr(), pointer);
        assert_eq!(
            driver.events,
            [6., 100., 0., 1., 0., 0., 6., 101., 0., 2., 0., 0.]
        );
        assert_eq!(
            kernel.buffer(3, 10, 0, 0, 4, None).unwrap(),
            [2., 101., 1., 101.]
        );
        assert_eq!(
            kernel.buffer(3, 10, 2, 0, 4, None).unwrap(),
            [1., 0., 0., 0.]
        );

        driver.maps[1].id = 1;
        driver
            .with_kernel(&mut kernel)
            .map_handlers(102., false)
            .unwrap();
        assert_eq!(driver.maps.as_ptr(), pointer);
        assert_eq!(
            driver.events[12..],
            [6., 102., 1., 1., 0., 0., 6., 102., 2., 1., 0., 0.]
        );
        assert_eq!(
            kernel.buffer(3, 10, 2, 0, 4, None).unwrap(),
            [1., 102., 1., 102.]
        );
        assert!(driver.affect_basis.is_none());
        assert!(driver.interaction);
        assert!(!crate::ecs_storage::app_scope_active());
    }
    #[test]
    #[cfg(any(test, feature = "test-fixtures"))]
    fn authority_contact_captures_entry_once_and_ignores_stale_or_duplicate_reply() {
        let mut world = World::new();
        core::in_world(&mut world, || {
            core::prepare();
            assert_eq!(crate::track::track_configure(1, 0, 0, 0, 0, 1), 0);
            let mut kernel = core::LegacyKernel;
            let mut row = item(0);
            row.kind = MapItemKind::ForceZone;
            row.radius = 8.;
            row.authority(true);
            kernel
                .buffer(3, 10, 0, 0, 9, Some(&[1., 0., 1., 0., 0., 0., 0., 0., 4.]))
                .unwrap();
            kernel.buffer(1, 0, 0, 3, 3, Some(&[12., 0., -4.])).unwrap();
            let mut events = vec![];
            let mut basis = None;
            let mut context = MapContext {
                kernel: &mut kernel,
                events: &mut events,
                affect_basis: &mut basis,
                interaction: &true,
            };
            // A track force zone checks horizontal distance, including its
            // exact radius, regardless of the kart's height above the map.
            put_with(context.kernel, kart_word::POSITION, &[8.01, 1., 0.]).unwrap();
            row.slot13(&mut context, 99.).unwrap();
            assert!(row.pending().is_none());
            put_with(context.kernel, kart_word::POSITION, &[8., 1., 0.]).unwrap();
            row.slot13(&mut context, 100.).unwrap();
            let first = row.pending().unwrap();
            context
                .kernel
                .buffer(1, 0, 0, 3, 3, Some(&[0., 0., 99.]))
                .unwrap();
            row.slot13(&mut context, 500.).unwrap();
            assert_eq!(row.pending(), Some(first.clone()));
            assert_eq!(first["entryVelocity"], serde_json::json!([12., 0., -4.]));
            let token = first["token"].as_u64().unwrap() as u32;
            assert!(!row
                .resolve(&mut context, token + 1, "shield", 200.)
                .unwrap());
            assert!(row.resolve(&mut context, token, "shield", 200.).unwrap());
            let state = row.state(context.kernel).unwrap();
            assert_eq!(state.phase, 4.);
            assert_eq!(context.kernel.buffer(3, 10, 0, 3, 1, None).unwrap(), [200.]);
            assert!(!row.resolve(&mut context, token, "hit", 200.).unwrap());
            row.authority(true);
            assert!(row.pending().is_none());
        });
    }

    #[test]
    fn hidden_mine_uses_placed_axis_and_rearms_at_the_shield_deadline() {
        let mut world = World::new();
        core::in_world(&mut world, || {
            core::prepare();
            assert_eq!(crate::track::track_configure(1, 0, 0, 0, 0, 1), 0);
            let mut kernel = core::LegacyKernel;
            let mut mine = item(0);
            mine.kind = MapItemKind::HiddenMine;
            mine.radius = 2.5;
            mine.anchor[10] = f64::from(0.59999996_f32);
            mine.authority(true);
            kernel.buffer(3, 10, 0, 8, 1, Some(&[5.])).unwrap();
            kernel
                .buffer(
                    3,
                    11,
                    0,
                    0,
                    8,
                    Some(&[1500., 60_000., 2000., 1500., 1500., 1500., 1500., 1500.]),
                )
                .unwrap();
            kernel
                .buffer(1, 0, 0, kart_word::POSITION, 3, Some(&[2.5, 0., 0.]))
                .unwrap();
            let mut events = vec![];
            let mut basis = None;
            let mut context = MapContext {
                kernel: &mut kernel,
                events: &mut events,
                affect_basis: &mut basis,
                interaction: &true,
            };
            mine.slot12(&mut context, 100.).unwrap();
            let vectors: Vec<([f64; 3], f64, bool)> = serde_json::from_str::<serde_json::Value>(
                include_str!("../../tests/fixtures/hidden-mine-contact.json"),
            )
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    serde_json::from_value(row["offset"].clone()).unwrap(),
                    row["up"].as_f64().unwrap(),
                    row["contact"].as_bool().unwrap(),
                )
            })
            .collect();
            for ([x, y, z], up, contact) in vectors {
                put_with(context.kernel, kart_word::POSITION, &[x, z, -y]).unwrap();
                put_with(context.kernel, kart_word::UP, &[0., up, 0.]).unwrap();
                assert_eq!(mine.overlaps(&mut context, 2.5, true).unwrap(), contact);
            }
            put_with(context.kernel, kart_word::POSITION, &[2.5, 0., 0.]).unwrap();
            put_with(context.kernel, kart_word::UP, &[0., 0.5, 0.]).unwrap();
            mine.slot13(&mut context, 101.).unwrap();
            assert!(mine.pending.is_none());
            put_with(context.kernel, kart_word::UP, &[0., 0.75, 0.]).unwrap();
            mine.slot13(&mut context, 102.).unwrap();
            let token = mine.pending.as_ref().unwrap().token;
            assert!(mine.resolve(&mut context, token, "shield", 102.).unwrap());
            assert_eq!(mine.state(context.kernel).unwrap().phase, 7.);
            mine.slot12(&mut context, 1601.).unwrap();
            assert_eq!(mine.state(context.kernel).unwrap().phase, 7.);
            mine.slot12(&mut context, 1602.).unwrap();
            assert_eq!(mine.state(context.kernel).unwrap().phase, 1.);
            assert!(!mine.resolve(&mut context, token, "hit", 1602.).unwrap());
            assert_eq!(
                events,
                [6., 100., 0., 1., 0., 0., 6., 102., 0., 7., 0., 0., 6., 1602., 0., 1., 0., 0.]
            );
        });
    }

    #[test]
    fn hidden_mine_scales_visual_posture_without_scaling_the_launch() {
        let mut world = World::new();
        core::in_world(&mut world, || {
            core::prepare();
            let mut kernel = core::LegacyKernel;
            let driving_basis = [1., 0., 0., 0., 0., 1., 0., 1., 0.];
            put_with(&mut kernel, kart_word::RIGHT, &driving_basis).unwrap();
            put_with(&mut kernel, kart_word::VELOCITY, &[8., 4., -2., 1., 2., 3.]).unwrap();
            let launch = f64::from(6.2666597_f32);
            let mut motion = identity();
            motion[14] = launch;
            let mut visual = None;
            apply_affect_sample_with(
                &mut kernel,
                &mut visual,
                identity(),
                motion,
                MapItemKind::HiddenMine as u32,
            )
            .unwrap();
            assert_eq!(
                values_with(&mut kernel, kart_word::POSITION, 3).unwrap(),
                [0., launch, 0.]
            );
            assert_eq!(
                values_with(&mut kernel, kart_word::RIGHT, 9).unwrap(),
                driving_basis
            );
            assert_eq!(
                values_with(&mut kernel, kart_word::VELOCITY, 6).unwrap(),
                [0.; 6]
            );
            let visual = visual.unwrap();
            assert_eq!([visual[0], visual[5], visual[10]], [1.5; 3]);
            assert_eq!(visual[12..15], [0.; 3]);
        });
    }
}
