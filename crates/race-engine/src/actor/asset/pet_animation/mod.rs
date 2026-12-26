//! FlyingPetAnimation's variable PRS channels and shared clock/blend owner.
//! Reuses the character Track sampler, f32 blend and core controller clocks;
//! Pet matrix conversion intentionally preserves its original doubled products.
use super::clip_source::{is_integer, is_prs, pack_track, Sequence, TrackKind};
use crate::{
    actor_animation::Track,
    actor_math::{self, f, Pose, Reader, M},
    asset_resources::{asset_graph, AssetGraph},
    RuntimeError, RuntimeErrorExt,
};
use openkart_resources::asset_graph::ModelAnimationRef;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    sync::Arc,
};
type R<T> = Result<T, String>;
pub(crate) type SharedPet = crate::actor_animation_owner::Shared<PetAnimation>;
use crate::actor_animation_owner::WorldAnimations;
pub(crate) mod presentation;

#[derive(Clone)]
struct Channel {
    id: u16,
    position: Track<3>,
    rotation: Track<4>,
    scale: Option<Track<3>>,
    has_position: bool,
    has_rotation: bool,
}
#[derive(Clone)]
struct Clip {
    asset: usize,
    channels: Vec<Channel>,
    root_id: u16,
    root: Track<1>,
    map: Vec<f64>,
    span: u32,
}
fn track_wire(
    graph: &AssetGraph,
    controller: ModelAnimationRef<'_>,
    kind: TrackKind,
) -> R<(Vec<f64>, bool)> {
    let mut wire = vec![];
    let present = pack_track(&mut wire, graph, controller, kind)?;
    if present && wire[3] == 0. {
        return Err("Pet track has no keys".into());
    }
    Ok((wire, present))
}
fn read_track<const N: usize>(
    graph: &AssetGraph,
    controller: ModelAnimationRef<'_>,
    kind: TrackKind,
) -> R<(Track<N>, bool)> {
    let (wire, present) = track_wire(graph, controller, kind)?;
    let track = Track::read(&mut Reader { data: &wire, at: 0 }).map_err(str::to_owned)?;
    Ok((track, present))
}
impl Clip {
    fn read(graph: &AssetGraph, asset: usize) -> R<Self> {
        let sequence = Sequence::pet(graph)?;
        let authored = sequence.channels()?;
        if authored.len() == 0 || authored.len() > 256 {
            return Err("Pet channel budget".into());
        }
        let mut channels = Vec::with_capacity(authored.len());
        for reference in authored.iter() {
            let prs = reference.read(graph)?;
            if !is_prs(prs) {
                return Err("Pet PRS channel class".into());
            }
            let id = reference.pet_id()?;
            let (position, has_position) = read_track(graph, prs, TrackKind::Position)?;
            let (rotation, has_rotation) = read_track(graph, prs, TrackKind::Rotation)?;
            let scale = if TrackKind::Scale.keys(graph, prs)?.is_null() {
                None
            } else {
                Some(read_track(graph, prs, TrackKind::Scale)?.0)
            };
            channels.push(Channel {
                id,
                position,
                rotation,
                scale,
                has_position,
                has_rotation,
            });
        }
        let root_reference = sequence.integer();
        let integer = root_reference.read(graph)?;
        if !is_integer(integer) {
            return Err("Pet integer channel class".into());
        }
        let map = sequence.map()?.into_vec()?;
        if map.is_empty() || map.len() > 8 {
            return Err("Pet face slot budget".into());
        }
        let (wire, _) = track_wire(graph, integer, TrackKind::Integer)?;
        let root =
            Track::read_pet_face_keys(&mut Reader { data: &wire, at: 0 }).map_err(str::to_owned)?;
        Ok(Self {
            asset,
            channels,
            root_id: root_reference.pet_id()?,
            root,
            map,
            span: sequence.span()? as u32,
        })
    }
}
#[derive(Clone)]
struct Pending {
    clip: Clip,
    blend: u32,
    threshold: u32,
    anchor: Option<u32>,
}
pub(crate) struct PetAnimation {
    assets: Vec<Arc<AssetGraph>>,
    clip: Clip,
    clocks: BTreeMap<(usize, u16), [f64; 10]>,
    elapsed: u32,
    previous: u32,
    blend: u32,
    samples: Vec<Pose>,
    from: Vec<Pose>,
    to: Vec<Pose>,
    pending: Option<Pending>,
    pub(crate) pose: Vec<M>,
    presence: Vec<bool>,
    pub(crate) face: f64,
    pub(crate) slot: usize,
    raw_slot: f64,
    motions: BTreeMap<u32, Clip>,
    race: Option<presentation::RacePet>,
}
fn clock() -> [f64; 10] {
    [0., 0., 0., 1., 0., 0., 0., 0., 0., 0.]
}
fn pet_matrix(pose: Pose) -> M {
    let [tx, ty, tz, x, y, z, w] = pose;
    let xx = f(f(x + x) * x);
    let yy = f(f(y + y) * y);
    let zz = f(f(z + z) * z);
    let xy = f(f(y + y) * x);
    let xz = f(f(z + z) * x);
    let yz = f(f(z + z) * y);
    let xw = f(f(x + x) * w);
    let yw = f(f(y + y) * w);
    let zw = f(f(z + z) * w);
    [
        f(1. - f(yy + zz)),
        f(xy - zw),
        f(xz + yw),
        tx,
        f(xy + zw),
        f(1. - f(xx + zz)),
        f(yz - xw),
        ty,
        f(xz - yw),
        f(yz + xw),
        f(1. - f(xx + yy)),
        tz,
    ]
}
impl PetAnimation {
    fn new(graph: Arc<AssetGraph>) -> R<Self> {
        let clip = Clip::read(&graph, 0)?;
        let count = clip.channels.len();
        Ok(Self {
            assets: vec![graph],
            clip,
            clocks: BTreeMap::new(),
            elapsed: 0,
            previous: 0,
            blend: 0,
            samples: vec![],
            from: vec![[0.; 7]; count],
            to: vec![[0.; 7]; count],
            pending: None,
            pose: vec![actor_math::ID; count],
            presence: vec![true; count],
            face: 0.,
            slot: 0,
            raw_slot: 0.,
            motions: BTreeMap::new(),
            race: None,
        })
    }
    fn parse(&mut self, graph: Arc<AssetGraph>) -> R<Clip> {
        let asset = if let Some(index) = self
            .assets
            .iter()
            .position(|value| Arc::ptr_eq(value, &graph))
        {
            index
        } else {
            if self.assets.len() >= 256 {
                return Err("Pet clip budget".into());
            }
            let index = self.assets.len();
            self.assets.push(graph);
            index
        };
        Clip::read(&self.assets[asset], asset)
    }
    fn bind_clip(
        &mut self,
        clip: Clip,
        blend: u32,
        restore: bool,
        return_blend: u32,
        span: u32,
    ) -> R<()> {
        if restore {
            self.pending = Some(Pending {
                clip: self
                    .pending
                    .as_ref()
                    .map_or_else(|| self.clip.clone(), |pending| pending.clip.clone()),
                blend: self
                    .pending
                    .as_ref()
                    .map_or(return_blend, |pending| pending.blend),
                threshold: if span == 0 { clip.span } else { span }.wrapping_add(blend),
                anchor: None,
            });
        } else {
            self.pending = None;
        }
        let previous = self.clip.channels.len();
        self.from = (0..clip.channels.len())
            .map(|index| {
                if index < previous {
                    self.samples.get(index).copied().unwrap_or([0.; 7])
                } else {
                    [0.; 7]
                }
            })
            .collect();
        self.to = clip
            .channels
            .iter()
            .enumerate()
            .map(|(index, channel)| {
                if index >= previous {
                    return Ok([0.; 7]);
                }
                if !channel.has_position || !channel.has_rotation {
                    return Err("Pet blend first position/rotation missing".into());
                }
                let mut pose = [0.; 7];
                pose[..3]
                    .copy_from_slice(&channel.position.first().ok_or("Pet first position key")?);
                pose[3..]
                    .copy_from_slice(&channel.rotation.first().ok_or("Pet first rotation key")?);
                Ok(pose)
            })
            .collect::<R<Vec<_>>>()?;
        for index in previous..clip.channels.len() {
            if self.pose.len() <= index {
                self.pose.resize(index + 1, actor_math::ID);
                self.presence.resize(index + 1, false);
            }
            self.pose[index] = actor_math::ID;
            self.presence[index] = true;
        }
        self.blend = if self.elapsed != 0 { blend } else { 0 };
        self.elapsed = 0;
        if self.blend != 0 {
            self.raw_slot = clip.root.first().ok_or("Pet first face key")?[0];
        }
        self.clip = clip;
        Ok(())
    }
    pub(crate) fn race_frame(
        &mut self,
        time: u32,
        rider: Option<u32>,
    ) -> Option<presentation::Frame> {
        self.race.as_mut().map(|race| race.frame(time, rider))
    }
    pub(crate) fn bind_motion(&mut self, motion: presentation::Motion) -> Result<(), &'static str> {
        let Some(clip) = self.motions.get(&motion.clip).cloned() else {
            return Ok(());
        };
        self.bind_clip(clip, motion.enter, motion.restore, motion.back, motion.span)
            .map_err(|_| "Pet race motion bind")
    }
    pub(crate) fn reset(&mut self) -> Result<(), &'static str> {
        self.clocks.clear();
        self.elapsed = 0;
        self.previous = 0;
        self.blend = 0;
        self.pending = None;
        self.samples.clear();
        self.pose.clear();
        self.presence.clear();
        let clip = self.clip.clone();
        self.bind_clip(clip, 0, false, 300, 0)
            .map_err(|_| "Pet reset clip")
    }
    pub(crate) fn update(&mut self, time: u32) -> Result<(), &'static str> {
        if let Some(pending) = &mut self.pending {
            let anchor = *pending.anchor.get_or_insert(time);
            if anchor == 0 {
                pending.anchor = Some(time);
            }
            let anchor = pending.anchor.unwrap();
            if time.wrapping_sub(anchor) >= pending.threshold {
                let pending = self.pending.take().unwrap();
                self.bind_clip(pending.clip, pending.blend, false, 300, 0)
                    .map_err(|_| "Pet pending return")?;
            }
        }
        self.elapsed = if self.elapsed == 0 {
            1
        } else {
            self.elapsed.wrapping_sub(self.previous).wrapping_add(time)
        };
        self.previous = time;
        if self.blend != 0 && self.elapsed <= self.blend {
            let fraction = f(f(self.elapsed as f64) * f(1. / f(self.blend as f64)));
            self.samples = self
                .from
                .iter()
                .zip(&self.to)
                .map(|(a, b)| actor_math::blend(*a, *b, fraction))
                .collect();
        } else {
            if self.blend != 0 {
                self.elapsed = self.elapsed.wrapping_sub(self.blend);
                self.blend = 0;
                for channel in &self.clip.channels {
                    self.clocks
                        .entry((self.clip.asset, channel.id))
                        .or_insert_with(clock)[0] = 0.;
                }
                self.clocks
                    .entry((self.clip.asset, self.clip.root_id))
                    .or_insert_with(clock)[0] = 0.;
            }
            let mut samples = Vec::with_capacity(self.clip.channels.len());
            for channel in &mut self.clip.channels {
                let state = self
                    .clocks
                    .entry((self.clip.asset, channel.id))
                    .or_insert_with(clock);
                let mut pose = [0.; 7];
                pose[..3].copy_from_slice(&channel.position.sample_shared(
                    self.elapsed,
                    false,
                    state,
                )?);
                pose[3..].copy_from_slice(&channel.rotation.sample_shared(
                    self.elapsed,
                    true,
                    state,
                )?);
                if let Some(scale) = &mut channel.scale {
                    scale.sample_shared(self.elapsed, false, state)?;
                }
                samples.push(pose);
            }
            self.samples = samples;
            self.raw_slot = self.clip.root.sample_shared(
                self.elapsed,
                false,
                self.clocks
                    .entry((self.clip.asset, self.clip.root_id))
                    .or_insert_with(clock),
            )?[0];
        }
        if self.raw_slot < 0.
            || self.raw_slot.fract() != 0.
            || self.raw_slot >= self.clip.map.len() as f64
        {
            return Err("Pet face slot out of range");
        };
        self.slot = self.raw_slot as usize;
        self.face = self.clip.map[self.slot];
        if self.pose.len() < self.samples.len() {
            self.pose.resize(self.samples.len(), actor_math::ID);
            self.presence.resize(self.samples.len(), false);
        }
        for (index, sample) in self.samples.iter().enumerate() {
            self.pose[index] = pet_matrix(*sample);
            self.presence[index] = true;
        }
        Ok(())
    }
}
thread_local! {static OWNERS:RefCell<BTreeMap<u32,SharedPet>>=RefCell::new(BTreeMap::new());static NEXT:Cell<u32>=const{Cell::new(1)};}
pub(crate) fn shared_pet(handle: u32) -> Result<SharedPet, &'static str> {
    OWNERS.with(|owners| {
        owners
            .borrow()
            .get(&handle)
            .cloned()
            .ok_or("Stale Pet animation")
    })
}
pub struct ResourcePetAnimation {
    handle: u32,
    inner: SharedPet,
    route: crate::cold_runtime::AppRoute,
}
impl Drop for ResourcePetAnimation {
    fn drop(&mut self) {
        OWNERS.with(|owners| owners.borrow_mut().remove(&self.handle));
    }
}
impl ResourcePetAnimation {
    pub fn new(asset: u32) -> Result<Self, RuntimeError> {
        let graph = asset_graph(asset).map_err(|e| RuntimeError::message(&e))?;
        Self::from_state(PetAnimation::new(graph).map_err(|e| RuntimeError::message(&e))?)
    }

    // Room followers share the immutable sequence, never a pose or clock.
    pub(crate) fn fresh_instance(handle: u32) -> Result<Self, RuntimeError> {
        let state = {
            let route = crate::cold_runtime::route()?;
            let mut world = route.world()?;
            let source = shared_pet(handle).map_err(RuntimeError::message)?;
            let mut animations = WorldAnimations(&mut world);
            let owner = source
                .lock(&mut animations)
                .map_err(|_| RuntimeError::message("Pet owner poisoned"))?;
            let mut state = PetAnimation::new(owner.assets[0].clone())
                .map_err(|e| RuntimeError::message(&e))?;
            // Registered clips use indices into the original asset list.
            state.assets = owner.assets.clone();
            state.motions = owner.motions.clone();
            state
        };
        Self::from_state(state)
    }

    fn from_state(state: PetAnimation) -> Result<Self, RuntimeError> {
        let route = crate::cold_runtime::route()?;
        let inner = {
            let mut world = route.world()?;
            crate::actor_animation_owner::create_pet(&mut world, state)
        };
        let handle = NEXT.with(|next| {
            let id = next.get();
            next.set(
                id.checked_add(1)
                    .ok_or_else(|| RuntimeError::message("Pet handles exhausted"))?,
            );
            Ok::<_, RuntimeError>(id)
        })?;
        OWNERS.with(|owners| owners.borrow_mut().insert(handle, inner.clone()));
        Ok(Self {
            handle,
            inner,
            route,
        })
    }
    pub fn handle(&self) -> u32 {
        self.handle
    }
    pub fn bind(
        &self,
        asset: u32,
        blend: u32,
        restore: bool,
        return_blend: u32,
        span: u32,
    ) -> Result<(), RuntimeError> {
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        let mut owner = self
            .inner
            .lock(&mut animations)
            .map_err(|_| RuntimeError::message("Pet owner poisoned"))?;
        let clip = owner
            .parse(asset_graph(asset).map_err(|e| RuntimeError::message(&e))?)
            .map_err(|e| RuntimeError::message(&e))?;
        owner
            .bind_clip(clip, blend, restore, return_blend, span)
            .map_err(|e| RuntimeError::message(&e))
    }
    pub fn reset(&self, asset: u32) -> Result<(), RuntimeError> {
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        let mut owner = self
            .inner
            .lock(&mut animations)
            .map_err(|_| RuntimeError::message("Pet owner poisoned"))?;
        let clip = owner
            .parse(asset_graph(asset).map_err(|e| RuntimeError::message(&e))?)
            .map_err(|e| RuntimeError::message(&e))?;
        owner.clocks.clear();
        owner.elapsed = 0;
        owner.previous = 0;
        owner.blend = 0;
        owner.pending = None;
        owner.samples.clear();
        owner.pose.clear();
        owner.presence.clear();
        owner
            .bind_clip(clip, 0, false, 300, 0)
            .map_err(|e| RuntimeError::message(&e))
    }
    pub fn update(&self, time: u32) -> Result<(), RuntimeError> {
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        self.inner
            .lock(&mut animations)
            .map_err(|_| RuntimeError::message("Pet owner poisoned"))?
            .update(time)
            .map_err(RuntimeError::message)
    }
    /// Cold resource registration. Authored clips remain in this PetState.
    pub fn register_motion(&self, motion: u32, asset: u32) -> Result<(), RuntimeError> {
        if motion > 255 {
            return Err(RuntimeError::message("Pet motion identity"));
        }
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        let mut owner = self
            .inner
            .lock(&mut animations)
            .map_err(RuntimeError::message)?;
        if owner.motions.contains_key(&motion) {
            return Err(RuntimeError::message("Duplicate Pet motion"));
        }
        let clip = owner
            .parse(asset_graph(asset).map_err(|error| RuntimeError::message(&error))?)
            .map_err(|error| RuntimeError::message(&error))?;
        owner.motions.insert(motion, clip);
        Ok(())
    }
    pub fn race_begin(&self, generation: u32, seed: u32) -> Result<bool, RuntimeError> {
        if generation == 0 {
            return Err(RuntimeError::message("Pet race generation"));
        }
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        let mut owner = self
            .inner
            .lock(&mut animations)
            .map_err(RuntimeError::message)?;
        if !owner.motions.contains_key(&0) || !owner.motions.contains_key(&30) {
            return Err(RuntimeError::message(
                "Pet race requires idle and jump resources",
            ));
        }
        if let Some(race) = &mut owner.race {
            return Ok(race.reset(generation, seed));
        }
        owner.race = Some(presentation::RacePet::new(generation, seed));
        Ok(true)
    }
    pub fn race_event(
        &self,
        generation: u32,
        serial: u32,
        kind: u32,
        at: u32,
    ) -> Result<bool, RuntimeError> {
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        let mut owner = self
            .inner
            .lock(&mut animations)
            .map_err(RuntimeError::message)?;
        let race = owner
            .race
            .as_mut()
            .ok_or_else(|| RuntimeError::message("Pet race owner unavailable"))?;
        Ok(race.event(generation, serial, kind, at))
    }
    /// One-consumer audio-device notifications. Draining never advances state.
    pub fn race_cues(&self) -> Result<Vec<u32>, RuntimeError> {
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        let mut owner = self
            .inner
            .lock(&mut animations)
            .map_err(RuntimeError::message)?;
        Ok(owner
            .race
            .as_mut()
            .map_or_else(Vec::new, |race| race.drain_cues()))
    }
    pub fn race_absorb(&self, generation: u32, event: &str) -> Result<bool, RuntimeError> {
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        let mut owner = self
            .inner
            .lock(&mut animations)
            .map_err(RuntimeError::message)?;
        Ok(owner
            .race
            .as_mut()
            .is_some_and(|race| race.absorb(generation, event)))
    }
    pub fn pose(&self) -> Result<Vec<f64>, RuntimeError> {
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        Ok(self
            .inner
            .lock(&mut animations)
            .map_err(|_| RuntimeError::message("Pet owner poisoned"))?
            .pose
            .iter()
            .flatten()
            .copied()
            .collect())
    }
    pub fn presence(&self) -> Result<Vec<u8>, RuntimeError> {
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        Ok(self
            .inner
            .lock(&mut animations)
            .map_err(|_| RuntimeError::message("Pet owner poisoned"))?
            .presence
            .iter()
            .map(|value| u8::from(*value))
            .collect())
    }
    pub fn state(&self) -> Result<Vec<f64>, RuntimeError> {
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        let owner = self
            .inner
            .lock(&mut animations)
            .map_err(|_| RuntimeError::message("Pet owner poisoned"))?;
        Ok(vec![
            owner.raw_slot,
            owner.face,
            owner.elapsed as f64,
            owner.previous as f64,
            owner.blend as f64,
            owner.pending.as_ref().map_or(-1., |pending| {
                pending.anchor.map_or(-1., |anchor| anchor as f64)
            }),
            owner.clip.asset as f64,
        ])
    }
}
pub fn resource_pet_animation_stats() -> Vec<f64> {
    OWNERS.with(|owners| vec![owners.borrow().len() as f64])
}
// Optimization note (pet-animation-compat): retain shared PRS clock mutation order,
// f32 curve refinement and Pet doubled-product matrix rounding. SIMD/library
// gains NOT_MEASURED; require independent blend/return/wrap/scale/skin/socket
// behavior, actual authored Pet image comparison and isolated CPU/GPU A/B.

#[cfg(test)]
mod sequence_source_tests {
    use super::*;
    use crate::actor::animation_source::tests::{bits, edited, sequence, Fixture};

    #[test]
    fn pet_sequence_keeps_shared_controller_clocks_and_sample_bits() {
        let mut native = PetAnimation::new(Arc::new(sequence(Fixture::Pet))).unwrap();
        let mut edited = PetAnimation::new(Arc::new(edited(Fixture::Pet))).unwrap();
        for time in [0, 1, 4, 11, 16, 20, 60] {
            native.update(time).unwrap();
            edited.update(time).unwrap();
            assert_eq!(native.presence, edited.presence);
            assert_eq!(native.slot, edited.slot);
            assert_eq!(native.face.to_bits(), edited.face.to_bits());
            for (native, edited) in native.pose.iter().zip(&edited.pose) {
                assert_eq!(bits(native), bits(edited));
            }
        }
        assert_eq!(native.clocks, edited.clocks);
        assert_eq!(native.clocks.len(), 2);
    }
}
