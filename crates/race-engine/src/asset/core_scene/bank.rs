//! One authored callback owner shared by the cold CPU Scene and resident views.
//! Event instances deep-clone the bank, including morph callback/UV history.
use super::{callback_flags, material_key, Node, R};
#[cfg(feature = "desktop")]
use crate::world_scene::Material;
use crate::{
    actor_morph::Morph,
    asset::geometry::Geometry,
    asset_core_scene::callbacks::{geometry_data, raw_morph, scalar_source},
    asset_resources::AssetGraph,
    world_animation::Controller,
};
use bevy::{
    ecs::world::WorldId,
    prelude::{Commands, Component, Entity, FromWorld, Mut, Query, Resource, World},
};
use openkart_simulation::app_runtime as core;
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, Weak,
    },
};
pub(crate) type Shared = Arc<BankLease>;
/// Only immutable identity is shared. Clock/UV/morph history is a World component.
pub(crate) struct BankLease {
    world: WorldId,
    entity: Entity,
    queue: Arc<RetirementQueue>,
    counts: [usize; 3],
    nodes: usize,
}
impl BankLease {
    pub(crate) fn counts(&self) -> [usize; 3] {
        self.counts
    }
    pub(crate) fn node_count(&self) -> usize {
        self.nodes
    }
}
impl Drop for BankLease {
    fn drop(&mut self) {
        if self.queue.alive.load(Ordering::Relaxed) {
            self.queue
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(self.entity);
        }
    }
}
struct RetirementQueue {
    alive: AtomicBool,
    pending: Mutex<Vec<Entity>>,
}
#[derive(Resource)]
pub(crate) struct Registry {
    world: WorldId,
    queue: Arc<RetirementQueue>,
}
impl FromWorld for Registry {
    fn from_world(world: &mut World) -> Self {
        Self {
            world: world.id(),
            queue: Arc::new(RetirementQueue {
                alive: AtomicBool::new(true),
                pending: Mutex::new(vec![]),
            }),
        }
    }
}
impl Drop for Registry {
    fn drop(&mut self) {
        self.queue.alive.store(false, Ordering::Relaxed);
    }
}
#[derive(Component, Clone)]
pub(crate) struct BankState {
    pub(crate) bank: Bank,
    owner: Weak<BankLease>,
    pub(crate) invocation: u64,
    pub(crate) phase: u8,
}
impl BankState {
    fn step(&mut self, phase: u8) {
        self.invocation = self.invocation.wrapping_add(1);
        self.phase = phase;
    }
    #[cfg(test)]
    pub(crate) fn enabled(&mut self, time: u32, visible: bool) -> R<Vec<f64>> {
        self.step(1);
        self.bank.enabled(time, visible)
    }
    pub(crate) fn enabled_into(&mut self, time: u32, visible: bool, out: &mut Vec<f64>) -> R<()> {
        self.step(1);
        self.bank.enabled_into(time, visible, out)
    }
    pub(crate) fn sample(&mut self, node: usize, morph: bool, time: u32) -> R<()> {
        self.step(if morph { 3 } else { 2 });
        self.bank.sample(node, morph, time)
    }
    pub(crate) fn command(&mut self, op: u32, time: u32, arg: f64) -> R<()> {
        self.step(4);
        self.bank.command(op, time, arg)
    }
}
pub(crate) fn create(world: &mut World, bank: Bank) -> Shared {
    world.init_resource::<Registry>();
    let entity = world.spawn_empty().id();
    let registry = world.resource::<Registry>();
    let owner = Arc::new(BankLease {
        world: registry.world,
        entity,
        queue: registry.queue.clone(),
        counts: bank.counts(),
        nodes: bank.node_count(),
    });
    world.entity_mut(entity).insert(BankState {
        bank,
        owner: Arc::downgrade(&owner),
        invocation: 0,
        phase: 0,
    });
    owner
}
pub(crate) fn drain_retired(world: &mut World) {
    let Some(registry) = world.get_resource::<Registry>() else {
        return;
    };
    let pending = std::mem::take(
        &mut *registry
            .queue
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner()),
    );
    for entity in pending {
        if world
            .get::<BankState>(entity)
            .is_some_and(|state| state.owner.strong_count() == 0)
        {
            world.despawn(entity);
        }
    }
}
enum BankBorrow<'a> {
    Live(Mut<'a, BankState>),
    Snapshot(&'a mut BankState),
}
impl std::ops::Deref for BankBorrow<'_> {
    type Target = BankState;
    fn deref(&self) -> &BankState {
        match self {
            Self::Live(value) => value,
            Self::Snapshot(value) => value,
        }
    }
}
impl std::ops::DerefMut for BankBorrow<'_> {
    fn deref_mut(&mut self) -> &mut BankState {
        match self {
            Self::Live(value) => value,
            Self::Snapshot(value) => value,
        }
    }
}
pub(crate) struct BankContext<'a, 'w, 's> {
    rows: &'a mut Query<'w, 's, &'static mut BankState>,
    commands: &'a mut Commands<'w, 's>,
    registry: &'a Registry,
    snapshots: Option<BTreeMap<Entity, BankState>>,
}
impl<'a, 'w, 's> BankContext<'a, 'w, 's> {
    pub(crate) fn new(
        rows: &'a mut Query<'w, 's, &'static mut BankState>,
        commands: &'a mut Commands<'w, 's>,
        registry: &'a Registry,
    ) -> Self {
        Self {
            rows,
            commands,
            registry,
            snapshots: None,
        }
    }
    pub(crate) fn snapshot(&mut self) {
        self.snapshots = Some(BTreeMap::new());
    }
    fn state(&mut self, owner: &Shared) -> R<BankBorrow<'_>> {
        if owner.world != self.registry.world {
            return Err("Foreign scene bank World");
        }
        let state = self
            .rows
            .get_mut(owner.entity)
            .map_err(|_| "Stale scene bank")?;
        if !state.owner.ptr_eq(&Arc::downgrade(owner)) {
            return Err("Stale scene bank lease");
        }
        if let Some(snapshots) = self.snapshots.as_mut() {
            return Ok(BankBorrow::Snapshot(
                snapshots
                    .entry(owner.entity)
                    .or_insert_with(|| (*state).clone()),
            ));
        }
        Ok(BankBorrow::Live(state))
    }
    fn create(&mut self, bank: Bank) -> Shared {
        let entity = self.commands.spawn_empty().id();
        let owner = Arc::new(BankLease {
            world: self.registry.world,
            entity,
            queue: self.registry.queue.clone(),
            counts: bank.counts(),
            nodes: bank.node_count(),
        });
        self.commands.entity(entity).insert(BankState {
            bank,
            owner: Arc::downgrade(&owner),
            invocation: 0,
            phase: 0,
        });
        owner
    }
}
/// Explicit legacy cold scope; no shared mutable pointer or second bank copy.
/// Always restore the same generational component, including partial Result errors.
pub(crate) fn cold_scope<T>(
    world: &mut World,
    owner: &Shared,
    run: impl FnOnce(&mut World, &mut BankState) -> T,
) -> R<T> {
    if world.id() != owner.world {
        return Err("Foreign scene bank World");
    }
    let mut state = world
        .get_entity_mut(owner.entity)
        .map_err(|_| "Stale scene bank")?
        .take::<BankState>()
        .ok_or("Scene bank already scoped")?;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(world, &mut state)));
    if let Ok(mut entity) = world.get_entity_mut(owner.entity) {
        entity.insert(state);
    } else {
        return Err("Scene bank entity retired during cold scope");
    }
    match result {
        Ok(value) => Ok(value),
        Err(error) => std::panic::resume_unwind(error),
    }
}
// Optimization note (scene-bank-cold-columns): cold bank entry still take/restores
// BankState so the closure can borrow the World and that component together.
// Hot scene access holds SceneColumns directly and no longer swaps the World
// into TLS. A fully typed cold SceneColumns+Bank query could remove take/restore
// (NOT_MEASURED); preserve invalid-command partial effects, callback order,
// reentry and release first.
pub(crate) fn debug_stats(world: &mut World) -> [f64; 6] {
    let mut result = [0.; 6];
    let mut query = world.query::<&BankState>();
    for state in query.iter(world) {
        result[0] += 1.;
        result[1] += state.bank.controllers as f64;
        result[2] += state.bank.group_values.len() as f64;
        result[3] += state.bank.morphs.iter().filter(|v| v.is_some()).count() as f64;
        result[4] += state.owner.strong_count() as f64;
        result[5] += state.invocation as f64;
    }
    result
}
#[derive(Clone)]
struct MaterialClock {
    controllers: [Option<Controller>; 10],
    colors: Option<[u32; 4]>,
    values: [f64; 32],
    mask: [bool; 32],
}
#[derive(Clone)]
struct MorphClock {
    morph: Morph,
    geometry: Geometry,
}
#[derive(Clone)]
pub(crate) struct Bank {
    parents: Vec<i32>,
    names: Vec<String>,
    pub(crate) presentation: crate::presentation_state::PresentationTree,
    base: Vec<f64>,
    visibility: Vec<Option<Controller>>,
    // Most nodes have no animated material or morph. Keep indices aligned
    // with authored nodes, but allocate the large clocks only when present.
    // Cloning an event bank still deep-copies all clock and morph history.
    materials: Vec<Option<Box<MaterialClock>>>,
    groups: Vec<usize>,
    group_values: Vec<[f64; 32]>,
    morphs: Vec<Option<Box<MorphClock>>>,
    pub(crate) controllers: usize,
}
impl Bank {
    pub(crate) fn new(g: &AssetGraph, nodes: &[Node]) -> R<Self> {
        let mut bank = Self {
            parents: Vec::with_capacity(nodes.len()),
            names: nodes
                .iter()
                .map(|node| node.source.name().to_owned())
                .collect(),
            presentation: crate::presentation_state::PresentationTree::new(
                nodes.iter().map(|node| node.parent).collect(),
            ),
            base: Vec::with_capacity(nodes.len()),
            visibility: Vec::with_capacity(nodes.len()),
            materials: Vec::with_capacity(nodes.len()),
            groups: Vec::with_capacity(nodes.len()),
            group_values: vec![],
            morphs: Vec::with_capacity(nodes.len()),
            controllers: 0,
        };
        let mut groups = BTreeMap::<String, usize>::new();
        for (node_index, node) in nodes.iter().enumerate() {
            bank.parents.push(node.parent);
            bank.base.push(if node.source.enabled()? { 1. } else { 0. });
            let visibility = scalar_source(g, node.source.controller(g, 0)?, false)?;
            bank.controllers += usize::from(visibility.is_some());
            bank.visibility.push(visibility);
            let flags = callback_flags(g, node)? as u32;
            let mut material = None;
            if flags & 1 != 0 {
                let texture = node.state.texture;
                let material_property = node.state.material;
                let uv = texture.uv_controllers()?;
                let mut controllers: [Option<Controller>; 10] = std::array::from_fn(|_| None);
                for (index, controller) in controllers[..5].iter_mut().enumerate() {
                    *controller = scalar_source(g, uv.get(g, index)?, false)?;
                }
                controllers[5] = scalar_source(g, texture.alpha_controller(g)?, false)?;
                if material_property.material_mode()? == 2. {
                    let colors = material_property.color_controllers()?;
                    for (index, controller) in controllers[6..].iter_mut().enumerate() {
                        *controller = scalar_source(g, colors.get(g, index)?, true)?;
                    }
                }
                bank.controllers += controllers.iter().filter(|c| c.is_some()).count();
                let has_color = controllers[6..].iter().any(Option::is_some);
                let colors = if has_color {
                    Some([
                        material_property.ambient()? as u32,
                        material_property.diffuse()? as u32,
                        material_property.specular()? as u32,
                        material_property.emissive()? as u32,
                    ])
                } else {
                    None
                };
                let mut values = [0.; 32];
                let mut mask = [false; 32];
                // Constructor defaults remain observable before the first culling callback.
                if controllers[..6].iter().any(Option::is_some) {
                    for i in [7, 8, 14, 15, 16, 17, 18, 19] {
                        mask[i] = true;
                    }
                    values[7] = texture.texture_scalar()? as f32 as f64;
                    values[8] = if values[7] == 1. {
                        1.
                    } else {
                        (core::number_word((values[7] * 255.) as f32 as f64) & 255) as f64 / 255.
                    };
                    values[17] = 1.;
                    values[18] = 1.;
                }
                if let Some(c) = colors {
                    for i in 10..14 {
                        mask[i] = true;
                    }
                    values[10] = ((c[3] >> 16) & 255) as f64 / 255.;
                    values[11] = ((c[3] >> 8) & 255) as f64 / 255.;
                    values[12] = (c[3] & 255) as f64 / 255.;
                    values[13] = ((c[1] >> 24) & 255) as f64 / 255.;
                }
                material = Some(MaterialClock {
                    controllers,
                    colors,
                    values,
                    mask,
                });
            }
            let group = if let Some(material) = &material {
                let key = if node.source.class() == Some("ReToonRigid") {
                    format!("toon:{node_index}")
                } else {
                    material_key(g, node)?
                };
                if let Some(group) = groups.get(&key) {
                    *group
                } else {
                    let group = bank.group_values.len();
                    groups.insert(key, group);
                    bank.group_values.push(material.values);
                    group
                }
            } else {
                usize::MAX
            };
            bank.groups.push(group);
            bank.materials.push(material.map(Box::new));
            let morph = if flags & 2 != 0 {
                let (vertices, normals, indices) = geometry_data(g, node.source)?;
                let geometry = Geometry {
                    unculled_indices: None,
                    skin: None,
                    normals: normals.into(),
                    dynamic: false,
                    vertex_capacity: vertices.len() / 9,
                    index_capacity: indices.len(),
                    vertices: vertices.into(),
                    indices: indices.into(),
                };
                let mut geometries = [geometry];
                let morph = raw_morph(g, node.source, 0, &mut geometries)?
                    .ok_or("Missing raw morph owner")?;
                Some(MorphClock {
                    morph,
                    geometry: geometries.into_iter().next().unwrap(),
                })
            } else {
                None
            };
            bank.morphs.push(morph.map(Box::new));
        }
        if bank.controllers > 16384
            || bank.materials.iter().filter(|v| v.is_some()).count() > 4096
            || bank.morphs.iter().filter(|v| v.is_some()).count() > 4096
        {
            return Err("Raw callback bank budget");
        };
        Ok(bank)
    }
    #[cfg(test)]
    pub(crate) fn enabled(&mut self, time: u32, visible: bool) -> R<Vec<f64>> {
        let mut out = Vec::new();
        self.enabled_into(time, visible, &mut out)?;
        Ok(out)
    }
    pub(crate) fn enabled_into(
        &mut self,
        time: u32,
        visible: bool,
        enabled: &mut Vec<f64>,
    ) -> R<()> {
        enabled.clone_from(&self.base);
        if !visible {
            enabled.fill(0.);
        }
        for i in 0..enabled.len() {
            if self.parents[i] >= 0 && enabled[self.parents[i] as usize] == 0. {
                enabled[i] = 0.;
            }
            if enabled[i] != 0. {
                if let Some(c) = &mut self.visibility[i] {
                    enabled[i] = if c.update(time)? != 0. { 1. } else { 0. };
                }
            }
        }
        Ok(())
    }
    pub(crate) fn sample(&mut self, node: usize, morph: bool, time: u32) -> R<()> {
        if node >= self.base.len() {
            return Err("Raw callback node");
        };
        if morph {
            if let Some(m) = &mut self.morphs[node] {
                m.morph.frame(time, &mut m.geometry)?;
            }
            return Ok(());
        }
        if let Some(m) = &mut self.materials[node] {
            m.values[14] = if m.controllers[..5].iter().any(Option::is_some) {
                1.
            } else {
                0.
            };
            for (slot, target) in [(0, 15), (1, 16), (2, 17), (3, 18), (4, 19), (5, 7)] {
                if let Some(c) = &mut m.controllers[slot] {
                    m.values[target] = c.update(time)?;
                }
            }
            if let Some(colors) = &mut m.colors {
                for (i, color) in colors.iter_mut().enumerate() {
                    if let Some(c) = &mut m.controllers[6 + i] {
                        *color = core::number_word(c.update(time)?);
                    }
                }
                m.values[10] = ((colors[3] >> 16) & 255) as f64 / 255.;
                m.values[11] = ((colors[3] >> 8) & 255) as f64 / 255.;
                m.values[12] = (colors[3] & 255) as f64 / 255.;
                m.values[13] = ((colors[1] >> 24) & 255) as f64 / 255.;
            }
            m.values[8] = if m.values[7] == 1. {
                1.
            } else {
                (core::number_word((m.values[7] * 255.) as f32 as f64) & 255) as f64 / 255.
            };
        }
        if let Some(material) = &self.materials[node] {
            self.group_values[self.groups[node]] = material.values;
        }
        Ok(())
    }
    pub(crate) fn command(&mut self, op: u32, time: u32, arg: f64) -> R<()> {
        for c in self.visibility.iter_mut().flatten() {
            c.command(op, time, arg)?;
        }
        for m in self.materials.iter_mut().flatten() {
            for c in m.controllers.iter_mut().flatten() {
                c.command(op, time, arg)?;
            }
        }
        for m in self.morphs.iter_mut().flatten() {
            m.morph.command(op, time, arg, &mut m.geometry)?;
        }
        Ok(())
    }
    pub(crate) fn counts(&self) -> [usize; 3] {
        [
            self.controllers,
            self.materials.iter().filter(|v| v.is_some()).count(),
            self.morphs.iter().filter(|v| v.is_some()).count(),
        ]
    }
    pub(crate) fn diagnostic(&self, node: usize) -> R<Vec<f64>> {
        if node >= self.base.len() {
            return Err("Raw callback node");
        };
        let mut result = vec![self.materials[node].is_some() as u8 as f64];
        if self.materials[node].is_some() {
            result.extend(self.group_values[self.groups[node]]);
        }
        result.push(self.morphs[node].is_some() as u8 as f64);
        if let Some(morph) = &self.morphs[node] {
            result.push(morph.geometry.vertices.len() as f64);
            result.extend(morph.geometry.vertices.iter().map(|v| *v as f64));
        }
        Ok(result)
    }
    pub(crate) fn node_count(&self) -> usize {
        self.base.len()
    }
}
#[cfg(feature = "desktop")]
#[derive(Clone)]
pub(crate) struct Binding {
    pub(crate) owner: Shared,
    pub(crate) targets: Vec<Option<(usize, usize)>>,
}
#[cfg(feature = "desktop")]
impl Binding {
    pub(crate) fn new(owner: Shared, count: usize) -> Self {
        Self {
            owner,
            targets: vec![None; count],
        }
    }
    #[cfg(test)]
    pub(crate) fn enabled(
        &self,
        context: &mut BankContext<'_, '_, '_>,
        time: u32,
        visible: bool,
    ) -> R<Vec<f64>> {
        context.state(&self.owner)?.enabled(time, visible)
    }
    pub(crate) fn enabled_into(
        &self,
        context: &mut BankContext<'_, '_, '_>,
        time: u32,
        visible: bool,
        out: &mut Vec<f64>,
    ) -> R<()> {
        context.state(&self.owner)?.enabled_into(time, visible, out)
    }
    pub(crate) fn sample(
        &self,
        context: &mut BankContext<'_, '_, '_>,
        node: usize,
        morph: bool,
        time: u32,
        geometries: &mut [Geometry],
        materials: &mut [Material],
    ) -> R<()> {
        let mut state = context.state(&self.owner)?;
        state.sample(node, morph, time)?;
        self.publish(&state.bank, node, geometries, materials)
    }
    fn publish(
        &self,
        bank: &Bank,
        node: usize,
        geometries: &mut [Geometry],
        materials: &mut [Material],
    ) -> R<()> {
        if let Some((geometry, material)) = self.targets[node] {
            if let Some(m) = &bank.materials[node] {
                let target = &mut materials
                    .get_mut(material)
                    .ok_or("Stale bank material")?
                    .values;
                for i in 0..32 {
                    if m.mask[i] {
                        target[i] = bank.group_values[bank.groups[node]][i];
                    }
                }
            }
            if let Some(m) = &bank.morphs[node] {
                let target = geometries.get_mut(geometry).ok_or("Stale bank geometry")?;
                target.vertices.clone_from(&m.geometry.vertices);
                target.dynamic = true;
            }
        }
        Ok(())
    }
    pub(crate) fn presentation(
        &self,
        context: &mut BankContext<'_, '_, '_>,
        node: usize,
    ) -> R<crate::presentation_state::NodePresentation> {
        Ok(context.state(&self.owner)?.bank.presentation.resolve(node))
    }
    /// Item scenes are pooled independently of their recipient actor.
    /// Keep the temporary selector above the authored presentation state.
    pub(crate) fn item_outline(
        &self,
        context: &mut BankContext<'_, '_, '_>,
        name: &str,
        child: Option<usize>,
        center: Option<u32>,
    ) -> R<()> {
        let Some(node) = self.named_node(context, name)? else {
            return Ok(());
        };
        let mut state = context.state(&self.owner)?;
        let node = if let Some(index) = child {
            let Some((id, _)) = state
                .bank
                .parents
                .iter()
                .enumerate()
                .filter(|(_, parent)| **parent == node as i32)
                .nth(index)
            else {
                return Ok(());
            };
            id
        } else {
            node
        };
        let presentation = &mut state.bank.presentation;
        presentation.bind_driver(&[(node, true)]);
        presentation.driver_outline(center);
        Ok(())
    }
    pub(crate) fn named_node(
        &self,
        context: &mut BankContext<'_, '_, '_>,
        name: &str,
    ) -> R<Option<usize>> {
        let state = context.state(&self.owner)?;
        let mut matches = state
            .bank
            .names
            .iter()
            .enumerate()
            .filter(|(_, value)| value.as_str() == name)
            .map(|(id, _)| id);
        let first = matches.next();
        if matches.next().is_some() {
            return Err("Ambiguous native scene node name");
        }
        Ok(first)
    }
    pub(crate) fn publish_all(
        &self,
        context: &mut BankContext<'_, '_, '_>,
        geometries: &mut [Geometry],
        materials: &mut [Material],
    ) -> R<()> {
        let state = context.state(&self.owner)?;
        for node in 0..self.targets.len() {
            self.publish(&state.bank, node, geometries, materials)?;
        }
        Ok(())
    }
    pub(crate) fn command(
        &self,
        context: &mut BankContext<'_, '_, '_>,
        op: u32,
        time: u32,
        arg: f64,
    ) -> R<()> {
        context.state(&self.owner)?.command(op, time, arg)
    }
    pub(crate) fn deep_clone(
        &self,
        context: &mut BankContext<'_, '_, '_>,
        geometries: &BTreeMap<usize, usize>,
        materials: &BTreeMap<usize, usize>,
    ) -> R<Self> {
        let bank = context.state(&self.owner)?.bank.clone();
        let targets = self
            .targets
            .iter()
            .map(|target| {
                target.map(|(g, m)| {
                    (
                        geometries.get(&g).copied().unwrap_or(g),
                        materials.get(&m).copied().unwrap_or(m),
                    )
                })
            })
            .collect();
        Ok(Self {
            owner: context.create(bank),
            targets,
        })
    }
}
// Optimization note (scene-shared-callback-bank): preserve ordered f32 controllers,
// per-node epochs and complete retained morph history across CPU/GPU consumers.
// Packed sparse publication can avoid copying unchanged native geometry; gain
// NOT_MEASURED. Require preupload commands, multi-view observation, hidden first
// callbacks, Event deep-clone isolation, UV history, cleanup and CPU/GPU A/B.

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::SystemState;
    #[test]
    fn release_only_retires_the_selected_scene_after_its_last_lease() {
        use super::super::{release_bank, Banks};
        let mut world = World::new();
        let owner = create(&mut world, fixture());
        let entity = owner.entity;
        let sibling = create(&mut world, fixture());
        let other = sibling.entity;
        world.init_resource::<Banks>();
        world.resource_mut::<Banks>().insert(1, 10, owner.clone());
        world.resource_mut::<Banks>().insert(2, 10, sibling);
        release_bank(&mut world, 1, 10);
        assert!(world.resource::<Banks>().get(1, 10).is_none());
        assert!(world.get::<BankState>(entity).is_some());
        drop(owner);
        drain_retired(&mut world);
        assert!(world.get::<BankState>(entity).is_none());
        assert!(world.get::<BankState>(other).is_some());
        release_bank(&mut world, 2, 10);
        assert!(world.get::<BankState>(other).is_none());
    }

    #[test]
    fn diagnostics_do_not_retire_pending_owners() {
        let mut world = World::new();
        let owner = create(&mut world, fixture());
        let entity = owner.entity;
        drop(owner);
        assert_eq!(debug_stats(&mut world)[0], 1.);
        assert!(world.get::<BankState>(entity).is_some());
        drain_retired(&mut world);
        assert_eq!(debug_stats(&mut world), [0.; 6]);
    }
    #[test]
    fn projection_bank_sampling_cannot_change_the_live_clock_or_invocation() {
        let mut world = World::new();
        let owner = create(&mut world, fixture());
        let before = world
            .get::<BankState>(owner.entity)
            .unwrap()
            .bank
            .diagnostic(0)
            .unwrap();
        run(&mut world, |ctx| {
            ctx.snapshot();
            ctx.state(&owner)?.enabled(400, true)?;
            ctx.state(&owner)?.sample(0, false, 400)
        })
        .unwrap();
        let state = world.get::<BankState>(owner.entity).unwrap();
        assert_eq!(state.invocation, 0);
        assert_eq!(state.bank.diagnostic(0).unwrap(), before);
    }
    fn fixture() -> Bank {
        let mut words = vec![
            0., 1., 0., 0., 2., 0., 0., 0., 1., 0., 0., 0., 100., 0., 0., 0., 100.,
        ];
        words.extend([0., 1., 0., 0., 100., 0., 0., 0.]);
        let controller = Controller::parse(&words).unwrap();
        let mut controllers: [Option<Controller>; 10] = std::array::from_fn(|_| None);
        controllers[0] = Some(controller.clone());
        let mut mask = [false; 32];
        mask[15] = true;
        Bank {
            presentation: crate::presentation_state::PresentationTree::new(vec![-1]),
            parents: vec![-1],
            names: vec!["root".into()],
            base: vec![1.],
            visibility: vec![Some(controller)],
            materials: vec![Some(Box::new(MaterialClock {
                controllers,
                colors: None,
                values: [0.; 32],
                mask,
            }))],
            groups: vec![0],
            group_values: vec![[0.; 32]],
            morphs: vec![None],
            controllers: 2,
        }
    }
    fn run<T>(
        world: &mut World,
        action: impl FnOnce(&mut BankContext<'_, '_, '_>) -> R<T>,
    ) -> R<T> {
        world.init_resource::<Registry>();
        let mut access = SystemState::<(
            Query<&mut BankState>,
            Commands,
            bevy::prelude::Res<Registry>,
        )>::new(world);
        let result = {
            let (mut rows, mut commands, registry) = access.get_mut(world);
            action(&mut BankContext::new(&mut rows, &mut commands, &registry))
        };
        access.apply(world);
        drain_retired(world);
        result
    }
    #[cfg(feature = "desktop")]
    #[test]
    fn enabled_destination_reuse_keeps_invocations_clocks_and_hidden_refill() {
        let mut world = World::new();
        let mut reference = fixture();
        let owner = create(&mut world, reference.clone());
        let binding = Binding::new(owner.clone(), 1);
        let mut destination = vec![99.; 32];
        let pointer = destination.as_ptr();
        for (i, (time, visible)) in [
            (0, true),
            (17, true),
            (17, false),
            (1, true),
            (100, true),
            (0, false),
            (0, true),
        ]
        .into_iter()
        .enumerate()
        {
            run(&mut world, |ctx| {
                binding.enabled_into(ctx, time, visible, &mut destination)
            })
            .unwrap();
            assert_eq!(destination, reference.enabled(time, visible).unwrap());
            assert_eq!(destination.as_ptr(), pointer);
            let state = world.get::<BankState>(owner.entity).unwrap();
            assert_eq!(state.invocation, i as u64 + 1);
            assert_eq!(state.phase, 1);
            assert_eq!(
                state.bank.diagnostic(0).unwrap(),
                reference.diagnostic(0).unwrap()
            );
        }
        let previous = destination.clone();
        assert!(run(&mut World::new(), |ctx| binding.enabled_into(
            ctx,
            0,
            true,
            &mut destination
        ))
        .is_err());
        assert_eq!(destination, previous);
        drop(binding);
        drop(owner);
        drain_retired(&mut world);
        assert_eq!(debug_stats(&mut world), [0.; 6]);
    }
    #[cfg(feature = "desktop")]
    #[test]
    fn shared_queries_preserve_every_semantic_invocation_and_cold_partial_error() {
        let mut world = World::new();
        let mut reference = fixture();
        let owner = create(&mut world, reference.clone());
        let binding = Binding::new(owner.clone(), 1);
        for time in [0, 50, 50, 20, 100, 0] {
            assert_eq!(
                run(&mut world, |ctx| binding.enabled(ctx, time, true)).unwrap(),
                reference.enabled(time, true).unwrap()
            );
            run(&mut world, |ctx| ctx.state(&owner)?.sample(0, false, time)).unwrap();
            reference.sample(0, false, time).unwrap();
            assert_eq!(
                world
                    .get::<BankState>(owner.entity)
                    .unwrap()
                    .bank
                    .diagnostic(0)
                    .unwrap(),
                reference.diagnostic(0).unwrap()
            );
        }
        assert_eq!(world.get::<BankState>(owner.entity).unwrap().invocation, 12);
        let failed = cold_scope(&mut world, &owner, |_, state| {
            state.command(0, 7, 0.)?;
            Err::<(), _>("partial failure")
        })
        .unwrap();
        assert_eq!(failed, Err("partial failure"));
        assert_eq!(world.get::<BankState>(owner.entity).unwrap().phase, 4);
        assert_eq!(world.get::<BankState>(owner.entity).unwrap().invocation, 13);
        drop(binding);
        drop(owner);
        drain_retired(&mut world);
        assert_eq!(debug_stats(&mut world)[0], 0.);
    }
    #[cfg(feature = "desktop")]
    #[test]
    fn event_clone_is_new_entity_with_independent_history_and_retirement() {
        let mut world = World::new();
        let owner = create(&mut world, fixture());
        let binding = Binding::new(owner.clone(), 1);
        run(&mut world, |ctx| ctx.state(&owner)?.sample(0, false, 40)).unwrap();
        let clone = run(&mut world, |ctx| {
            binding.deep_clone(ctx, &BTreeMap::new(), &BTreeMap::new())
        })
        .unwrap();
        assert_ne!(clone.owner.entity, owner.entity);
        let retained = world
            .get::<BankState>(owner.entity)
            .unwrap()
            .bank
            .diagnostic(0)
            .unwrap();
        run(&mut world, |ctx| {
            ctx.state(&clone.owner)?.sample(0, false, 80)
        })
        .unwrap();
        assert_eq!(
            world
                .get::<BankState>(owner.entity)
                .unwrap()
                .bank
                .diagnostic(0)
                .unwrap(),
            retained
        );
        assert_ne!(
            world
                .get::<BankState>(clone.owner.entity)
                .unwrap()
                .bank
                .diagnostic(0)
                .unwrap(),
            retained
        );
        drop(owner);
        drop(binding);
        drain_retired(&mut world);
        assert_eq!(debug_stats(&mut world)[0], 1.);
        drop(clone);
        drain_retired(&mut world);
        assert_eq!(debug_stats(&mut world)[0], 0.);
    }
    #[cfg(feature = "desktop")]
    #[test]
    fn wrong_world_and_stale_entity_are_rejected_without_aliasing() {
        let mut world = World::new();
        let owner = create(&mut world, fixture());
        let binding = Binding::new(owner.clone(), 1);
        let mut other = World::new();
        assert_eq!(
            run(&mut other, |ctx| binding.enabled(ctx, 0, true)),
            Err("Foreign scene bank World")
        );
        world.despawn(owner.entity);
        assert_eq!(
            run(&mut world, |ctx| binding.enabled(ctx, 0, true)),
            Err("Stale scene bank")
        );
        drop(binding);
        drop(owner);
        drain_retired(&mut world);
        assert_eq!(debug_stats(&mut world)[0], 0.);
    }
}
