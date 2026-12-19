//! Original Aura/HeadBand selectors. Scene/core bank identities are bound once;
//! phase deadlines and reset epochs stay in the shared App owner.
use super::{error, uint};
use crate::RuntimeError;
#[derive(Clone)]
pub(crate) struct Decoration {
    pub(crate) kind: u8,
    pub(crate) phase: u8,
    pub(crate) slot: i32,
    started: u32,
    offset: f64,
    spawn: u32,
    end: u32,
    loop_period: u32,
    pub(super) count: usize,
    pub(crate) bound: bool,
    pub(crate) scenes: Vec<[u32; 3]>,
    pub(crate) flight: super::headband::Shared,
}
impl Decoration {
    pub(crate) fn new(v: &[f64]) -> Result<Self, RuntimeError> {
        if v.len() != 5
            || v.iter().any(|v| !v.is_finite())
            || v[0] < 0.
            || v[0] > 2.
            || v[0] != v[0].trunc()
            || !matches!(v[3] as usize, 2 | 3 | 4)
            || v[3] != (v[3] as usize) as f64
        {
            return Err(error("Decoration owner shape"));
        }
        let kind = v[0] as u8;
        let count = v[3] as usize;
        if (kind == 2 && count != 4) || (kind != 2 && count == 4) {
            return Err(error("Decoration slot count"));
        }
        Ok(Self {
            kind,
            phase: 1,
            slot: 0,
            started: 0,
            offset: 0.,
            spawn: uint(v[1]),
            end: uint(v[2]),
            loop_period: uint(v[4]),
            count,
            bound: false,
            scenes: vec![],
            flight: Default::default(),
        })
    }
    pub(crate) fn snapshot(&self) -> Vec<f64> {
        vec![
            self.phase as f64,
            self.slot as f64,
            self.started as f64,
            self.offset,
            self.bound as u8 as f64,
        ]
    }
    /// [slot,time] reset actions; command 1 advances one exact source invocation.
    pub(crate) fn command(
        &mut self,
        op: u32,
        v: &[f64],
    ) -> Result<(Vec<f64>, Vec<(usize, f64)>), RuntimeError> {
        let time = v.first().copied().unwrap_or(0.);
        let now = uint(time);
        let mut reset = vec![];
        if op == 4
            && (v.len() != 2 && v.len() != 18
                || v.iter().any(|v| !v.is_finite())
                || !(0. ..=3.).contains(&time)
                || time.fract() != 0.)
        {
            return Err(error("Head band state/frame shape"));
        }
        match op {
            0 => {}
            1 => {
                if self.kind != 2 {
                    match self.phase {
                        1 => {
                            reset.push((0, now as f64));
                            self.phase = 2;
                            self.started = now;
                            self.slot = 0;
                        }
                        2 => {
                            let ready = if self.kind == 1 {
                                now > self.started.wrapping_add(self.spawn)
                            } else {
                                (now as f64 - self.started as f64) > self.spawn as f64
                            };
                            if ready {
                                reset.push((1, now as f64));
                                self.phase = 3;
                                self.slot = 1;
                                if self.kind == 1 {
                                    self.started = now;
                                }
                            }
                        }
                        3 => {}
                        4 => {
                            self.phase = 5;
                            if self.kind == 1 {
                                reset.push((1, now as f64 - self.offset));
                                self.started = now;
                                self.slot = 1;
                            }
                        }
                        5 => {
                            if self.kind == 0
                                || !(self.offset <= self.loop_period as f64 * 5.
                                    && now
                                        <= uint(
                                            self.started as f64 + self.loop_period as f64 * 5.
                                                - self.offset,
                                        ))
                            {
                                self.phase = 6;
                                self.started = now;
                                if self.count == 3 {
                                    reset.push((2, now as f64));
                                    self.slot = 2;
                                } else {
                                    self.slot = -1;
                                    self.phase = 0;
                                }
                            }
                        }
                        6 => {
                            let ready = if self.kind == 1 {
                                now > self.started.wrapping_add(self.end)
                            } else {
                                self.end == 0 || now as f64 - self.started as f64 >= self.end as f64
                            };
                            if ready {
                                self.slot = -1;
                                self.phase = 0;
                            }
                        }
                        0 => {}
                        _ => return Err(error("Decoration phase")),
                    }
                }
            }
            2 => {
                *self
                    .flight
                    .lock()
                    .map_err(|_| error("Head band owner poisoned"))? = Default::default();
                self.started = 0;
                self.offset = 0.;
                self.phase = 1;
                self.slot = 0;
                if self.kind == 2 {
                    for slot in 0..self.count {
                        reset.push((slot, time));
                    }
                } else {
                    reset.push((0, time));
                }
            }
            3 => {
                if self.kind != 2 && matches!(self.phase, 1 | 2 | 3) {
                    self.offset = if self.kind == 1 { time } else { 0. };
                    self.phase = 4;
                }
            }
            4 => {
                if self.kind != 2 {
                    return Err(error("Decoration state owner kind"));
                }
                let state = time.trunc();
                self.flight
                    .lock()
                    .map_err(|_| error("Head band owner poisoned"))?
                    .command(
                        state as u8,
                        v[1],
                        (v.len() == 18).then(|| v[2..18].try_into().unwrap()),
                    );
                let slot = if state == 0. {
                    Some(1)
                } else if state == 1. || state == 2. {
                    Some(2)
                } else if state == 3. {
                    Some(3)
                } else {
                    None
                };
                if let Some(slot) = slot {
                    if self.slot != slot as i32 {
                        self.slot = slot as i32;
                        reset.push((slot, v.get(1).copied().unwrap_or(0.)));
                    }
                }
            }
            _ => return Err(error("Unknown decoration command")),
        }
        Ok((self.snapshot(), reset))
    }
}
// Optimization note (decoration-command-batching): preserve one source update per
// invocation, unsigned deadline comparisons and distinct equipped/plain phases.
// Coalescing repeated same-time commands is NOT_MEASURED and can skip phase4/5;
// require clocks, all slots, wrap, resets and visible GPU pixels before batching.

use crate::{
    asset_core_scene::bank,
    world_scene::{Model, ModelRef, SceneAssets, SceneInstance, ViewPacket},
};
use bevy::{
    ecs::system::{SystemParam, SystemState},
    prelude::*,
};
use openkart_simulation::app_runtime as core;
/// Resident decoration state and every actual scene/bank/view column touched by
/// a reset. A shared bank publishes to all its views in the original view order.
#[derive(SystemParam)]
pub(crate) struct DecorationParams<'w, 's> {
    simulation: Res<'w, crate::simulation::Owner>,
    owners: ResMut<'w, super::FxOwners>,
    banks: Option<Res<'w, crate::asset_core_scene::Banks>>,
    model_index: Option<Res<'w, crate::views::Handles>>,
    models: Query<
        'w,
        's,
        (
            &'static Model,
            &'static SceneAssets,
            &'static mut SceneInstance,
            &'static ViewPacket,
        ),
    >,
    scene_index: Option<Res<'w, core::SceneIndex>>,
    scenes: Query<'w, 's, &'static mut core::SceneColumns>,
    bank_rows: Query<'w, 's, &'static mut bank::BankState>,
    commands: Commands<'w, 's>,
    registry: Res<'w, bank::Registry>,
    publications: ResMut<'w, crate::gpu_publication::Queue>,
}
impl DecorationParams<'_, '_> {
    fn validate(&self, session: u32) -> Result<(), &'static str> {
        if self.simulation.active && self.simulation.generation == session {
            Ok(())
        } else {
            Err("Stale simulation session")
        }
    }
    fn scene_entity(&self, scene: u32) -> Result<Entity, RuntimeError> {
        self.scene_index
            .as_deref()
            .and_then(|v| v.entity(scene))
            .ok_or_else(|| error("Stale scene"))
    }
    pub(crate) fn instance(&self, view: u32) -> Result<&SceneInstance, RuntimeError> {
        let entity = self
            .model_index
            .as_deref()
            .and_then(|v| v.models.get(&view))
            .ok_or_else(|| error("Stale map"))?;
        self.models
            .get(*entity)
            .map(|(_, _, instance, _)| instance)
            .map_err(|_| error("Stale map"))
    }
    pub(crate) fn instance_mut(
        &mut self,
        view: u32,
    ) -> Result<Mut<'_, SceneInstance>, RuntimeError> {
        let entity = self
            .model_index
            .as_deref()
            .and_then(|v| v.models.get(&view))
            .ok_or_else(|| error("Stale map"))?;
        self.models
            .get_mut(*entity)
            .map(|(_, _, instance, _)| instance)
            .map_err(|_| error("Stale map"))
    }
    pub(crate) fn slot(&self, id: u32) -> Result<i32, RuntimeError> {
        match self.owners.owners.get(&id) {
            Some(super::Owner::Decoration(v)) => Ok(v.slot),
            _ => Err(error("Decoration owner missing")),
        }
    }
    pub(crate) fn step(
        &mut self,
        id: u32,
        time: f64,
        state: Option<f64>,
    ) -> Result<(), RuntimeError> {
        if let Some(state) = state {
            self.command(id, 4, &[state, time], "")?;
        }
        self.command(id, 1, &[time], "")?;
        Ok(())
    }
    /// One cold binding transaction for both the public command and CPU checks.
    /// Attached sources and the reducer's reset slots must retain one identity.
    pub(crate) fn bind_scenes_checked(
        &mut self,
        id: u32,
        text: &str,
    ) -> Result<Vec<f64>, &'static str> {
        let value = match self.owners.owners.get(&id) {
            Some(super::Owner::Decoration(value)) => value,
            Some(_) => return Err("Decoration owner kind"),
            None => return Err("Decoration owner disposed"),
        };
        let bindings: Vec<[u32; 3]> =
            serde_json::from_str(text).map_err(|_| "Decoration scene binding")?;
        if bindings.len() != value.count {
            return Err("Decoration scene binding count");
        }
        for row in &bindings {
            self.validate(row[0])?;
            // Old op16 only observes the bank; actual reset checks existence.
            if row[2] == 0 {
                return Err("Decoration scene node count");
            }
        }
        if value.scenes != bindings
            && self.models.iter().any(|(_, _, instance, _)| {
                crate::world_scene::attached_owner::retains_headband(instance, id)
            })
        {
            return Err("Head band scene bindings attached");
        }
        let Some(super::Owner::Decoration(value)) = self.owners.owners.get_mut(&id) else {
            unreachable!()
        };
        value.scenes = bindings;
        value.bound = true;
        Ok(value.snapshot())
    }
    pub(crate) fn command(
        &mut self,
        id: u32,
        op: u32,
        values: &[f64],
        text: &str,
    ) -> Result<Vec<f64>, RuntimeError> {
        // The reducer mutates its resident owner before any scene reset. A reset
        // error retains exactly that reducer state and the completed reset prefix.
        if op == 5 {
            return self.bind_scenes_checked(id, text).map_err(error);
        }
        let (mut snapshot, resets) = match self.owners.owners.get_mut(&id) {
            Some(super::Owner::Decoration(value)) => value.command(op, values)?,
            Some(_) => return Err(error("Decoration owner kind")),
            None => return Err(error("Decoration owner disposed")),
        };
        if op == 2 || op == 4 && values.first() != Some(&2.) {
            for mut columns in &mut self.scenes {
                columns.instance().release_pose_owner(id);
            }
        }
        snapshot.push(resets.len() as f64);
        for (slot, time) in &resets {
            snapshot.extend([*slot as f64, *time]);
        }
        for (slot, time) in resets {
            let row = match self.owners.owners.get(&id) {
                Some(super::Owner::Decoration(value)) => value.scenes.get(slot).copied(),
                _ => unreachable!(),
            };
            if let Some(row) = row {
                self.reset(row, time)?;
            }
        }
        Ok(snapshot)
    }
    fn reset(&mut self, row: [u32; 3], time: f64) -> Result<(), RuntimeError> {
        self.validate(row[0]).map_err(error)?;
        let owner = self
            .banks
            .as_deref()
            .and_then(|banks| banks.get(row[0], row[1]));
        let count = row[2] as usize;
        if !time.is_finite() {
            return Err(error("Raw scene access values"));
        }
        if count == 0 || count > 20000 {
            return Err(error("Raw scene access shape"));
        }
        let entity = self.scene_entity(row[1])?;
        let mut columns = self
            .scenes
            .get_mut(entity)
            .map_err(|_| error("Raw scene access shape"))?;
        if columns.matrix((count - 1) as u32).is_none() || columns.matrix(count as u32).is_some() {
            return Err(error("Raw scene access shape"));
        }
        let mut scene = columns.instance();
        // Preserve raw op3's validation/read order before its first write. The
        // authored ranges are intentionally still read even though restart uses
        // no range; malformed descriptors must fail before dirty publication.
        let ids = scene
            .compat_buffer(0, count * 3, count, None)
            .map_err(error)?;
        let _states = scene
            .compat_buffer(12, 0, count * 10, None)
            .map_err(error)?;
        for id in ids {
            if id >= 0. {
                scene
                    .compat_buffer(13, id as usize * 32, 32, None)
                    .map_err(error)?;
            }
        }
        scene.play(core::number_word(time) as f64).map_err(error)?;
        scene
            .compat_buffer(2, count, count, Some(&vec![1.; count]))
            .map_err(error)?;
        drop(scene);
        drop(columns);
        if let Some(owner) = owner {
            let mut context =
                bank::BankContext::new(&mut self.bank_rows, &mut self.commands, &self.registry);
            bank::Binding::new(owner.clone(), 0)
                .command(&mut context, 0, core::number_word(time), 0.)
                .map_err(error)?;
            // Match the original crate::views::Handles BTreeMap order, source order, and
            // publication marking around every fallible shared-bank callback.
            if let Some(index) = self.model_index.as_deref() {
                for entity in index.models.values() {
                    let Ok((identity, assets, mut instance, packet)) = self.models.get_mut(*entity)
                    else {
                        continue;
                    };
                    if !instance.sources.iter().any(|s| {
                        s.bank
                            .as_ref()
                            .is_some_and(|b| std::sync::Arc::ptr_eq(&owner, &b.owner))
                    }) {
                        continue;
                    }
                    let domains = ModelRef {
                        session: identity.session,
                        assets,
                        instance: &instance,
                        view: packet,
                    }
                    .preparation_domains();
                    self.publications.mark(*entity, domains);
                    let result = (|| {
                        let SceneInstance {
                            sources,
                            geometries,
                            materials,
                            ..
                        } = &mut *instance;
                        for source in sources {
                            if let Some(binding) = &source.bank {
                                if std::sync::Arc::ptr_eq(&owner, &binding.owner) {
                                    binding.publish_all(&mut context, geometries, materials)?;
                                }
                            }
                        }
                        Ok::<_, &'static str>(())
                    })();
                    let completed = ModelRef {
                        session: identity.session,
                        assets,
                        instance: &instance,
                        view: packet,
                    }
                    .preparation_domains();
                    if completed != domains {
                        self.publications.mark(*entity, completed);
                    }
                    result.map_err(error)?;
                }
            }
        }
        Ok(())
    }
}
#[derive(Resource)]
struct Access(SystemState<DecorationParams<'static, 'static>>);
/// Explicit compatibility entry; scheduled attachments embed DecorationParams.
pub(crate) fn with_params<R>(
    world: &mut World,
    run: impl FnOnce(&mut DecorationParams) -> Result<R, RuntimeError>,
) -> Result<R, RuntimeError> {
    world.init_resource::<super::FxOwners>();
    world.init_resource::<bank::Registry>();
    world.init_resource::<crate::gpu_publication::Queue>();
    if !world.contains_resource::<Access>() {
        let state = SystemState::new(world);
        world.insert_resource(Access(state));
    }
    world.resource_scope(|world, mut access: Mut<Access>| {
        let result = run(&mut access.0.get_mut(world));
        access.0.apply(world);
        result
    })
}

#[cfg(test)]
mod closeout_tests {
    use super::Decoration;
    #[test]
    fn equipped_aura_uses_five_authored_loop_periods_and_strict_deadlines() {
        // Fixed independent former production contract: 100/1200/300 ms slots.
        // A hard-coded 5000 ms deadline would transition 1000 ms too early.
        for skipped in [0., 4000.] {
            let mut owner = Decoration::new(&[1., 100., 300., 3., 1200.]).unwrap();
            owner.command(1, &[0.]).unwrap();
            owner.command(3, &[skipped]).unwrap();
            owner.command(1, &[1.]).unwrap();
            assert_eq!(owner.phase, 5);
            owner.command(1, &[6001. - skipped]).unwrap();
            assert_eq!(owner.phase, 5);
            owner.command(1, &[6002. - skipped]).unwrap();
            assert_eq!((owner.phase, owner.slot), (6, 2));
            owner.command(3, &[]).unwrap();
            owner.command(1, &[6302. - skipped]).unwrap();
            assert_eq!(owner.phase, 6);
            owner.command(1, &[6303. - skipped]).unwrap();
            assert_eq!((owner.phase, owner.slot), (0, -1));
            owner.command(2, &[0.]).unwrap();
            owner.command(1, &[0.]).unwrap();
            assert_eq!((owner.phase, owner.slot), (2, 0));
        }
    }
}
