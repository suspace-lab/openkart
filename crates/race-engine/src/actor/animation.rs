//! CharacterSequence/CharacterTransition owns its clocks and blend state in Rust.
use crate::actor_math::{blend, f, matrix, quat, Pose, Reader, M};
use std::collections::BTreeMap;
pub type SharedTransition = crate::actor_animation_owner::Shared<Transition>;
use openkart_simulation::app_runtime as core;
pub(crate) struct AwardPublication<'a> {
    pub pose: &'a [M],
    pub samples: &'a [Pose],
    pub face: f64,
    pub root: f64,
    pub current: u32,
}
pub(crate) trait AwardAccess {
    fn reset(&mut self) -> Result<(), &'static str>;
    fn request(&mut self, state: u32) -> Result<(), &'static str>;
    fn pending(&self) -> Result<bool, &'static str>;
    fn sample(&mut self, time: u32) -> Result<AwardPublication<'_>, &'static str>;
}
#[derive(Clone)]
pub struct Track<const N: usize> {
    base: [f64; 3],
    state: [f64; 10],
    keys: Vec<(f64, [f64; N])>,
}
impl<const N: usize> Track<N> {
    pub fn read(r: &mut Reader) -> Result<Self, &'static str> {
        Self::read_keys(r, true)
    }
    fn read_keys(r: &mut Reader, chronological: bool) -> Result<Self, &'static str> {
        let base = r.row()?;
        let n = r.count(100000)?;
        let mut keys = Vec::with_capacity(n);
        for _ in 0..n {
            let t = r.take()?;
            if t < 0.
                || t > u32::MAX as f64
                || t.fract() != 0.
                || (chronological && keys.last().is_some_and(|(p, _)| *p > t))
            {
                return Err("Actor key time/order");
            }
            keys.push((t, r.row()?));
        }
        Ok(Self {
            base,
            state: [0., 0., 0., 1., 0., 0., 0., 0., 0., 0.],
            keys,
        })
    }
    fn reset(&mut self) {
        self.state = [0., 0., 0., 1., 0., 0., 0., 0., 0., 0.];
    }
    pub fn sample_shared(
        &mut self,
        time: u32,
        rotation: bool,
        state: &mut [f64; 10],
    ) -> Result<[f64; N], &'static str> {
        std::mem::swap(&mut self.state, state);
        let result = self.sample(time, rotation);
        std::mem::swap(&mut self.state, state);
        result
    }
    pub fn first(&self) -> Option<[f64; N]> {
        self.keys.first().map(|(_, value)| *value)
    }
    pub fn sample(&mut self, time: u32, rotation: bool) -> Result<[f64; N], &'static str> {
        if self.keys.is_empty() {
            let mut a = [0.; N];
            if N == 4 {
                a[3] = 1.;
            }
            return Ok(a);
        }
        let (start, stop) = if self.keys.len() > 1 {
            (self.keys[0].0, self.keys.last().unwrap().0)
        } else {
            (0., 0.)
        };
        let t = core::controller_time(&self.base, &mut self.state, time, start, stop)?;
        let mut i = 0;
        while i + 1 < self.keys.len() && t > self.keys[i + 1].0 {
            i += 1;
        }
        let (a, va) = self.keys[i];
        if i + 1 == self.keys.len() || N == 1 {
            return Ok(va);
        }
        let (b, vb) = self.keys[i + 1];
        // PARITY-LOCK(actor-track-fraction): controller cycle time can precede
        // the first key. Preserve Number subtraction then ECMAScript uint wrap;
        // saturating casts/library interpolation change the authored extrapolation.
        // Gains NOT_MEASURED; require pre-key/cycle/blend and image/CPU/GPU A/B.
        let u = if b == a {
            0.
        } else {
            f(f(core::number_word(t - a) as f64) / f(b - a))
        };
        if rotation {
            let q = quat(va[..4].try_into().unwrap(), vb[..4].try_into().unwrap(), u);
            let mut o = [0.; N];
            o[..4].copy_from_slice(&q);
            return Ok(o);
        }
        Ok(std::array::from_fn(|k| {
            f(f(va[k] * f(1. - u)) + f(vb[k] * u))
        }))
    }
}

impl Track<1> {
    pub(crate) fn read_pet_face_keys(r: &mut Reader) -> Result<Self, &'static str> {
        // Pet face controllers can contain descending timestamps. Keep the
        // authored traversal order for these discrete keys.
        Self::read_keys(r, false)
    }
}
const TRACK_COUNT: usize = 24;

#[derive(Clone)]
pub struct Clip {
    tracks: Vec<(Track<3>, Track<4>)>,
    root: Track<1>,
    faces: Vec<f64>,
    pub span: u32,
}
impl Clip {
    fn read(r: &mut Reader) -> Result<Self, &'static str> {
        let span = r.count(u32::MAX as usize)? as u32;
        let mut tracks = vec![];
        for _ in 0..TRACK_COUNT {
            tracks.push((Track::read(r)?, Track::read(r)?));
        }
        let root = Track::read(r)?;
        let n = r.count(256)?;
        let mut faces = vec![];
        for _ in 0..n {
            faces.push(r.take()?);
        }
        if n == 0 {
            return Err("Character face map empty");
        }
        Ok(Self {
            tracks,
            root,
            faces,
            span,
        })
    }
    fn reset(&mut self) {
        for (p, q) in &mut self.tracks {
            p.reset();
            q.reset();
        }
        self.root.reset();
    }
    fn sample(&mut self, time: u32) -> Result<([Pose; TRACK_COUNT], f64, f64), &'static str> {
        // Stage the whole sample before publishing. A late root/face error
        // must not overwrite the transition's last accepted bone poses.
        let mut poses = [[0.; 7]; TRACK_COUNT];
        for (pose, (p, q)) in poses.iter_mut().zip(&mut self.tracks) {
            pose[..3].copy_from_slice(&p.sample(time, false)?);
            pose[3..].copy_from_slice(&q.sample(time, true)?);
        }
        let root = self.root.sample(time, false)?[0];
        let face = *self.faces.get(root as usize).ok_or("Character face slot")?;
        Ok((poses, root, face))
    }
}
#[derive(Clone)]
struct Motion {
    clip: usize,
    enter: u32,
    ret: Option<u32>,
    span: Option<u32>,
}
#[derive(Clone)]
struct Pending {
    target: usize,
    blend: u32,
    threshold: u32,
    start: Option<u32>,
}
#[derive(Clone)]
pub struct Transition {
    clips: Vec<Clip>,
    motions: BTreeMap<u32, Motion>,
    source: usize,
    initial: u32,
    target: usize,
    from: Vec<Pose>,
    to: Vec<Pose>,
    pub samples: Vec<Pose>,
    pub pose: Vec<M>,
    pub face: f64,
    pub root: f64,
    blend: u32,
    previous: Option<u32>,
    elapsed: u32,
    transitioned: bool,
    pending: Option<Pending>,
    collection: bool,
    pub current: u32,
    pub collision: u32,
    pub reverse: bool,
    control_kind: u32,
    controller_state: u32,
    reported_missing_requests: u32,
    always_linked: bool,
    pub(crate) award: Option<SharedTransition>,
    award_active: bool,
    award_last: Option<u32>,
    /// CharacterItemAim: a reliable release can precede the last aiming
    /// motion packet, so a stale held bit must not restore motion 16.
    aim_active: bool,
    aim_suppressed: bool,
}
impl Transition {
    pub fn read(r: &mut Reader) -> Result<Self, &'static str> {
        let n = r.count(256)?;
        if n == 0 {
            return Err("Character clips empty");
        }
        let mut clips = vec![];
        for _ in 0..n {
            clips.push(Clip::read(r)?);
        }
        let source = r.index(n)?;
        let initial = r.count(255)? as u32;
        let count = r.count(256)?;
        let mut motions = BTreeMap::new();
        for _ in 0..count {
            let state = r.count(255)? as u32;
            let clip = r.index(n)?;
            let enter = r.count(u32::MAX as usize)? as u32;
            let ret = r.take()?;
            let span = r.take()?;
            if motions
                .insert(
                    state,
                    Motion {
                        clip,
                        enter,
                        ret: if ret < 0. { None } else { Some(ret as u32) },
                        span: if span < 0. { None } else { Some(span as u32) },
                    },
                )
                .is_some()
            {
                return Err("Duplicate motion");
            }
        }
        let collection = r.take()? != 0.;
        let reverse = r.take()? != 0.;
        let m = motions
            .get(&initial)
            .ok_or("Initial character motion")?
            .clone();
        let (from, _, _) = clips[source].sample(0)?;
        let (to, root, face) = clips[m.clip].sample(0)?;
        let pose = from.iter().map(|p| matrix(*p)).collect();
        Ok(Self {
            clips,
            motions,
            source,
            initial,
            target: m.clip,
            samples: from.to_vec(),
            pose,
            from: from.to_vec(),
            to: to.to_vec(),
            root,
            face,
            blend: m.enter,
            previous: None,
            elapsed: 0,
            transitioned: false,
            pending: None,
            collection,
            current: initial,
            collision: 0,
            reverse,
            control_kind: 0,
            controller_state: initial,
            reported_missing_requests: 0,
            always_linked: false,
            award: None,
            award_active: false,
            award_last: None,
            aim_active: false,
            aim_suppressed: false,
        })
    }
    fn begin(&mut self, m: Motion) -> Result<(), &'static str> {
        self.from.copy_from_slice(&self.samples);
        self.target = m.clip;
        self.clips[self.target].reset();
        let (to, root, face) = self.clips[self.target].sample(0)?;
        self.to.copy_from_slice(&to);
        // The P872 binder sets the target expression before the bone blend.
        self.root = root;
        self.face = face;
        self.blend = m.enter;
        self.elapsed = 0;
        self.transitioned = true;
        Ok(())
    }
    fn accepts(&self, state: u32) -> bool {
        self.motions
            .get(&state)
            .is_some_and(|motion| self.pending.is_none() || motion.ret.is_some())
    }
    pub fn resource_request(&mut self, state: u32) -> Result<(), &'static str> {
        self.request_unchecked(state)
    }
    pub fn resource_accepts(&self, state: u32) -> bool {
        self.accepts(state)
    }
    pub fn resource_progress(&self) -> (usize, u32) {
        (self.target, self.elapsed)
    }
    pub fn resource_pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn resource_controller_state(&mut self, state: u32) {
        self.controller_state = state;
    }
    pub fn resource_controller_state_value(&self) -> u32 {
        self.controller_state
    }
    pub(crate) fn resource_accepted_motion(&self) -> u32 {
        if self.award_active {
            self.current
        } else {
            self.controller_state
        }
    }
    pub fn resource_award_last(&mut self, last: Option<u32>) {
        self.award_last = last;
    }
    pub fn resource_collection_active(&self) -> bool {
        self.control_kind == 4 && !self.award_active
    }
    fn request_unchecked(&mut self, state: u32) -> Result<(), &'static str> {
        let m = self
            .motions
            .get(&state)
            .ok_or("Unknown character motion")?
            .clone();
        self.current = state;
        if let Some(ret) = m.ret {
            let threshold = m
                .enter
                .wrapping_add(m.span.unwrap_or(self.clips[m.clip].span));
            if let Some(p) = &mut self.pending {
                p.threshold = threshold;
                p.start = None;
            } else {
                self.pending = Some(Pending {
                    target: self.target,
                    blend: ret,
                    threshold,
                    start: None,
                });
            }
        } else {
            self.pending = None;
        }
        self.begin(m)
    }
    pub fn update(&mut self, time: u32) -> Result<(), &'static str> {
        if let Some(p) = &mut self.pending {
            if p.start.is_none() || self.collection && p.start == Some(0) {
                p.start = Some(time);
            } else if time.wrapping_sub(p.start.unwrap()) >= p.threshold {
                let p = self.pending.take().unwrap();
                self.begin(Motion {
                    clip: p.target,
                    enter: p.blend,
                    ret: None,
                    span: None,
                })?;
            }
        }
        let first = if self.collection {
            self.elapsed == 0
        } else {
            self.previous.is_none() || self.transitioned
        };
        let delta = if first {
            1
        } else {
            time.wrapping_sub(self.previous.unwrap_or(0))
        };
        self.elapsed = self.elapsed.wrapping_add(delta);
        self.previous = Some(time);
        self.transitioned = false;
        if self.elapsed <= self.blend {
            let t = if self.blend == 0 {
                1.
            } else {
                f(self.elapsed as f64 / self.blend as f64)
            };
            for i in 0..TRACK_COUNT {
                self.samples[i] = blend(self.from[i], self.to[i], t);
            }
        } else {
            let (samples, root, face) =
                self.clips[self.target].sample(self.elapsed.wrapping_sub(self.blend))?;
            self.samples.copy_from_slice(&samples);
            self.root = root;
            self.face = face;
        }
        for i in 0..TRACK_COUNT {
            self.pose[i] = matrix(self.samples[i]);
        }
        Ok(())
    }
    pub(crate) fn reset_with_award(
        &mut self,
        award: &mut dyn AwardAccess,
    ) -> Result<(), &'static str> {
        self.award_active = false;
        self.award_last = None;
        self.aim_active = false;
        self.aim_suppressed = false;
        if self.award.is_some() {
            award.reset()?;
        }
        for c in &mut self.clips {
            c.reset();
        }
        let (from, _, _) = self.clips[self.source].sample(0)?;
        let m = self.motions[&self.initial].clone();
        let (to, root, face) = self.clips[m.clip].sample(0)?;
        self.clips[m.clip].reset();
        self.samples.copy_from_slice(&from);
        self.from.copy_from_slice(&from);
        self.to.copy_from_slice(&to);
        self.target = m.clip;
        self.blend = m.enter;
        self.root = root;
        self.face = face;
        self.previous = None;
        self.elapsed = 0;
        self.transitioned = false;
        self.pending = None;
        self.current = self.initial;
        self.collision = 0;
        self.controller_state = if self.control_kind == 3 {
            3
        } else {
            self.initial
        };
        for i in 0..TRACK_COUNT {
            self.pose[i] = matrix(self.samples[i]);
        }
        Ok(())
    }
    pub fn control(&mut self, kind: &str, always_linked: bool) -> Result<(), &'static str> {
        self.control_kind = match kind {
            "driving" => 0,
            "single" => 1,
            "linked" => 2,
            "alternate" => 3,
            "collection" => 4,
            "action" => 5,
            "npc" => 6,
            _ => return Err("Unknown character controller family"),
        };
        self.always_linked = always_linked;
        self.controller_state = if self.control_kind == 3 {
            3
        } else {
            self.initial
        };
        Ok(())
    }
    pub fn award_shared(
        &mut self,
        sequence: SharedTransition,
        active: bool,
    ) -> Result<(), &'static str> {
        self.award = Some(sequence);
        self.award_active = active;
        self.award_last = None;
        Ok(())
    }
    pub(crate) fn command_with_award(
        &mut self,
        op: u32,
        state: u32,
        award: &mut dyn AwardAccess,
    ) -> Result<(), &'static str> {
        match op {
            0 => self.reset_with_award(award),
            1 => {
                if self.control_kind == 5 {
                    if self.motions.contains_key(&state) && self.accepts(state) {
                        self.request_unchecked(state)?;
                    }
                    Ok(())
                } else {
                    self.submit_animation_state(state)
                }
            }
            2 | 3 => {
                self.award.as_ref().ok_or("Unbound award controller")?;
                award.reset()?;
                self.award_last = None;
                self.award_active = true;
                if op == 3 {
                    award.request(state)?;
                }
                Ok(())
            }
            5 => {
                if self.control_kind != 4 || ![3, 20].contains(&state) {
                    return Err("Collection initialization state");
                }
                self.reset_with_award(award)?;
                let mut input = [0.; 12];
                input[11] = -1.;
                self.drive_with_award(0, &input, award)?;
                self.controller_state = if state == 3 { 3 } else { 0 };
                self.request_unchecked(state)?;
                self.drive_with_award(0, &input, award)
            }
            4 => {
                if self.award_active && self.award_last != Some(state) {
                    self.award.as_ref().ok_or("Unbound award controller")?;
                    if !award.pending()? {
                        award.request(state)?;
                    }
                    self.award_last = Some(state);
                }
                Ok(())
            }
            // 6 = aimItem(state != 0); 7 = useItem(state 15|17).
            6 => self.aim_item(state != 0),
            7 => {
                if state != 15 && state != 17 {
                    return Err("Character item use state");
                }
                self.aim_item(false)?;
                self.aim_active = false;
                self.aim_suppressed = true;
                if self.motions.contains_key(&state) {
                    self.submit_animation_state(state)?;
                }
                Ok(())
            }
            _ => Err("Unknown character controller command"),
        }
    }
    fn aim_item(&mut self, active: bool) -> Result<(), &'static str> {
        if !matches!(self.control_kind, 0 | 2) {
            return Ok(());
        }
        self.aim_active = active;
        self.aim_suppressed = !active;
        if active {
            if self.motions.contains_key(&16) {
                self.submit_animation_state(16)?;
            }
        } else if self.controller_state == 16 {
            self.submit_animation_state(if self.control_kind == 2 { 0 } else { 3 })?;
        }
        Ok(())
    }
    /// Remote motion bit: 0 absent, 1 released, 2 aiming.
    fn receive_aim(&mut self, value: f64) {
        if value == 0. {
            return;
        }
        let active = value == 2.;
        if !active {
            self.aim_suppressed = false;
        }
        if !self.aim_suppressed {
            self.aim_active = active;
        }
    }
    fn map_animation_state(&self, state: u32) -> Option<u32> {
        Some(if self.control_kind == 3 {
            match state {
                3 => 25,
                4 => 26,
                5 => 27,
                8 => 30,
                9 => 31,
                10 => 32,
                11 => 33,
                12 => 34,
                13 => 35,
                14 => 36,
                19 => 19,
                _ => return None,
            }
        } else {
            state
        })
    }

    fn submit_animation_state(&mut self, state: u32) -> Result<(), &'static str> {
        let mapped = self
            .map_animation_state(state)
            .ok_or("Alternate character motion mapping")?;
        if state == self.controller_state {
            return Ok(());
        }
        if !self.motions.contains_key(&mapped) {
            // A motorcycle boost can select the optional f54 motion on older packs.
            if state == 19 {
                return Ok(());
            }
            return Err("Unbound character motion");
        }
        let item_motion = state == 16 || self.controller_state == 15 || self.controller_state == 17;
        if (self.control_kind != 2 || item_motion) && !self.accepts(mapped) {
            return Ok(());
        }
        self.controller_state = state;
        self.request_unchecked(mapped)
    }
    pub(crate) fn drive_with_award(
        &mut self,
        time: u32,
        input: &[f64],
        award: &mut dyn AwardAccess,
    ) -> Result<(), &'static str> {
        self.select_motion(time, input)?;
        self.sample_controller_with_award(time, award)
    }
    pub(crate) fn sample_controller_with_award(
        &mut self,
        time: u32,
        award: &mut dyn AwardAccess,
    ) -> Result<(), &'static str> {
        if self.award_active {
            self.award.as_ref().ok_or("Unbound award controller")?;
            let value = award.sample(time)?;
            self.pose.clone_from_slice(value.pose);
            self.samples.clone_from_slice(value.samples);
            self.face = value.face;
            self.root = value.root;
            self.current = value.current;
            Ok(())
        } else {
            self.update(time)
        }
    }
    pub(crate) fn publication(&self) -> AwardPublication<'_> {
        AwardPublication {
            pose: &self.pose,
            samples: &self.samples,
            face: self.face,
            root: self.root,
            current: self.current,
        }
    }
    fn select_requested_motion(
        &mut self,
        request: u32,
        report: impl FnOnce(u32, Option<u32>),
    ) -> Result<(), &'static str> {
        if request == 0 {
            return Ok(());
        }
        let mapped = self.map_animation_state(request);
        if mapped.is_some_and(|bound| self.motions.contains_key(&bound)) {
            return self.submit_animation_state(request);
        }
        // Live input and legacy KSV share this slot. Keep sampling either way,
        // but report missing requests once per rider. Older packs may omit f54.
        // Reserve the last bit for out-of-range input to bound log volume.
        let bit = 1u32 << request.min(31);
        if request != 19 && self.reported_missing_requests & bit == 0 {
            self.reported_missing_requests |= bit;
            report(request, mapped);
        }
        Ok(())
    }

    pub fn select_motion(&mut self, time: u32, input: &[f64]) -> Result<(), &'static str> {
        if input.len() < 12 {
            return Err("Actor drive input");
        }
        if self.award_active {
            return Ok(());
        }
        if matches!(self.control_kind, 1 | 5 | 6) || input[11] < 0. {
            return Ok(());
        }
        if let Some(aim) = input.get(12) {
            self.receive_aim(*aim);
        }
        let controller = self.control_kind;
        self.select_requested_motion(input[9] as u32, |request, mapped| {
            eprintln!("Unbound character motion request={request} controller={controller} mapped={mapped:?}");
        })?;
        let mut state = self.controller_state;
        if self.control_kind == 2 && input[11] > 0. {
            state = input[11] as u32;
        } else if time.wrapping_sub(self.collision) >= 1000 {
            if input[7] != 0. {
                state = 11;
            } else if input[10] != 0. && input[8] > 30. {
                self.collision = time;
                state = 10;
            } else if input[10] != 0. {
                if input[8] > 15. {
                    state = 11;
                }
            } else if self.aim_active && self.motions.contains_key(&16) {
                state = 16;
            } else {
                let booster = input[3] as u32;
                let active =
                    input[4] != 0. || (1..12).contains(&booster) || (13..17).contains(&booster);
                state = if self.control_kind == 2 {
                    let base = if active || booster == 18 {
                        if self.always_linked {
                            14
                        } else {
                            18
                        }
                    } else if input[0] > -f(0.3) && input[0] < f(0.3) {
                        0
                    } else if input[0] > f(0.3) {
                        18
                    } else if self.reverse {
                        self.controller_state
                    } else if input[1] < 0. {
                        9
                    } else {
                        8
                    };
                    if input[5] != 0. {
                        if input[6] != 0. {
                            19
                        } else {
                            14
                        }
                    } else {
                        base
                    }
                } else if active || input[5] != 0. {
                    if input[6] != 0. {
                        19
                    } else {
                        14
                    }
                } else if input[0] > -f(0.3) && input[0] < f(0.3) || input[0] > f(0.3) {
                    if input[2] != 0. {
                        3
                    } else if input[1] > 0. {
                        if self.reverse {
                            5
                        } else {
                            4
                        }
                    } else if input[1] < 0. {
                        if self.reverse {
                            4
                        } else {
                            5
                        }
                    } else {
                        3
                    }
                } else if self.reverse {
                    self.controller_state
                } else if input[1] < 0. {
                    9
                } else {
                    8
                };
            }
        }
        self.submit_animation_state(state)
    }
}
// Optimization note (character-controller-family): original per-family request,
// collision-lock, pending-return and float threshold semantics stay explicit.
// Data-driven ECS policies/combined transitions have gain NOT_MEASURED; require
// every family, absent input, return interruption, reset/wrap and independent
// pose/face/image/full-frame CPU/GPU A/B before combining these state machines.

#[cfg(any(test, feature = "test-fixtures"))]
pub mod finish_test_fixture {
    use super::*;

    pub(super) struct NoAward;
    impl AwardAccess for NoAward {
        fn reset(&mut self) -> Result<(), &'static str> {
            Err("unexpected award reset")
        }
        fn request(&mut self, _: u32) -> Result<(), &'static str> {
            Err("unexpected award request")
        }
        fn pending(&self) -> Result<bool, &'static str> {
            Err("unexpected award query")
        }
        fn sample(&mut self, _: u32) -> Result<AwardPublication<'_>, &'static str> {
            Err("unexpected award sample")
        }
    }

    pub(super) fn transition_fixture(animation_type: u8) -> Transition {
        let (faces, bindings, _, _) = openkart_race_hud::character_motion::bind_character(
            "fixture/rider",
            animation_type,
            |path| {
                Ok(Some(
                    path.rsplit('/').next().unwrap()[1..3]
                        .parse::<u32>()
                        .unwrap(),
                ))
            },
        )
        .unwrap();
        let mut wire = vec![faces.len() as f64];
        for face in faces {
            wire.push(100.);
            for _ in 0..24 {
                wire.extend([0., 1., 0., 1., 0., f64::from(face), 0., 0.]);
                wire.extend([0., 1., 0., 0.]);
            }
            wire.extend([0., 1., 0., 1., 0., 0., 1., f64::from(face)]);
        }
        wire.extend([
            0.,
            if animation_type == 0 { 3. } else { 25. },
            bindings.len() as f64,
        ]);
        for row in bindings {
            wire.extend(row.map(f64::from));
        }
        wire.extend([0., 0.]);
        let mut transition = Transition::read(&mut Reader { data: &wire, at: 0 }).unwrap();
        transition
            .control(
                if animation_type == 0 {
                    "driving"
                } else {
                    "alternate"
                },
                false,
            )
            .unwrap();
        transition
    }

    #[cfg(feature = "test-fixtures")]
    pub struct Rider(Transition);

    #[cfg(feature = "test-fixtures")]
    impl Rider {
        pub fn new(animation_type: u8) -> Self {
            Self(transition_fixture(animation_type))
        }

        pub fn advance(&mut self, time_ms: u32, finished_with_record: Option<bool>) -> (u32, f64) {
            let mut input = [0.; 12];
            input[9] = match finished_with_record {
                Some(true) => 12.,
                Some(false) => 13.,
                None => 0.,
            };
            self.0
                .drive_with_award(time_ms, &input, &mut NoAward)
                .unwrap();
            (self.0.resource_accepted_motion(), self.0.face)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_sample_error_keeps_the_last_published_pose() {
        let mut t = finish_test_fixture::transition_fixture(0);
        t.blend = 0;
        let storage = t.samples.as_ptr();
        t.update(1).unwrap();
        assert_eq!(storage, t.samples.as_ptr());
        t.samples[0][0] = 123.;
        let accepted = (t.samples.clone(), t.pose.clone(), t.root, t.face);
        t.clips[t.target].faces.clear();
        assert_eq!(t.update(2), Err("Character face slot"));
        assert_eq!((t.samples, t.pose, t.root, t.face), accepted);
    }

    #[test]
    fn publishes_target_face_when_binding_a_boost_blend() {
        let mut wire = vec![2.];
        for (x, face_slot) in [(0., 0.), (1., 1.)] {
            wire.push(100.);
            for _ in 0..24 {
                wire.extend([0., 1., 0., 1., 0., x, 0., 0.]);
                wire.extend([0., 1., 0., 0.]);
            }
            wire.extend([0., 1., 0., 1., 0., face_slot, 2., 6., 7.]);
        }
        wire.extend([
            0., 3., 2., 3., 0., 250., -1., -1., 14., 1., 100., -1., -1., 0., 0.,
        ]);
        let mut reader = Reader { data: &wire, at: 0 };
        let mut rider = Transition::read(&mut reader).unwrap();
        rider.update(1000).unwrap();

        rider.submit_animation_state(14).unwrap();
        assert_eq!((rider.root, rider.face), (1., 7.));
        rider.update(1017).unwrap();
        assert_eq!(rider.current, 14);
        assert!(rider.pose[0][3] < 0.02);
        assert_eq!((rider.root, rider.face), (1., 7.));
        rider.update(1116).unwrap();
        assert_eq!(rider.pose[0][3], 1.);
        assert_eq!((rider.root, rider.face), (1., 7.));
        rider.update(1117).unwrap();
        assert_eq!(rider.pose[0][3], 1.);
        assert_eq!((rider.root, rider.face), (1., 7.));

        rider.submit_animation_state(3).unwrap();
        rider.update(1200).unwrap();
        assert!(rider.pose[0][3] > 0.99);
        assert_eq!((rider.root, rider.face), (0., 6.));
        rider.update(1450).unwrap();
        assert_eq!((rider.root, rider.face), (0., 6.));
    }

    use super::finish_test_fixture::{transition_fixture, NoAward};

    #[test]
    fn missing_motion_requests_are_reported_once_and_do_not_block_later_requests() {
        for (family, missing) in [(0, 6), (1, 15)] {
            let mut rider = transition_fixture(family);
            rider.motions.remove(&19);
            let mut reports = Vec::new();
            for request in [0, missing, missing, 19, 12] {
                rider
                    .select_requested_motion(request, |state, mapped| {
                        reports.push((state, mapped));
                    })
                    .unwrap();
            }
            assert_eq!(reports, [(missing, (family == 0).then_some(missing))]);
            assert_eq!(rider.controller_state, 12);
        }
    }

    #[test]
    fn ksv_motion_request_uses_bound_motion_for_each_character_family() {
        for (family, unbound, bound) in [(0, 6., 12), (1, 15., 34)] {
            let mut rider = transition_fixture(family);
            let mut input = [0.; 12];
            input[9] = unbound;
            rider.drive_with_award(1000, &input, &mut NoAward).unwrap();
            assert_eq!(rider.current, if family == 0 { 3 } else { 25 });
            input[9] = 12.;
            rider.drive_with_award(1016, &input, &mut NoAward).unwrap();
            assert_eq!(rider.current, bound);
        }
    }

    #[test]
    fn projected_mini_boost_matches_resident_motion_and_exhaust_state() {
        let mut local = transition_fixture(0);
        let mut projected = transition_fixture(0);
        for (time, state) in [(1000, 0), (1200, 2), (1700, 0), (1900, 3), (2100, 4)] {
            let mut v = [0.; 512];
            v[67] = state as f64;
            v[424] = state as f64;
            let frame = crate::RolloutFrame {
                booster_state: state,
                motion: Some(crate::KartMotion::capture(&v, &[0; 36])),
                ..Default::default()
            };
            let actor =
                crate::world_scene::view_prepare::sample_actor([0.; 512], [0; 36], &frame).unwrap();
            let mut input = [0.; 12];
            input[..11].copy_from_slice(&crate::race_sample::live_actor_motion(
                &v, &[0.; 36], &[0.; 31],
            ));
            local.drive_with_award(time, &input, &mut NoAward).unwrap();
            projected
                .drive_with_award(time, &actor, &mut NoAward)
                .unwrap();
            assert_eq!(
                local.resource_accepted_motion(),
                projected.resource_accepted_motion()
            );
            if state == 2 {
                assert_eq!(projected.resource_accepted_motion(), 14);
            }
            assert_eq!(actor[43] as u32, frame.projected_fx().0.state);
        }
    }

    #[test]
    fn initial_and_finish_rider_pose_is_idempotent_at_one_timestamp() {
        for family in [0, 1] {
            let mut rider = transition_fixture(family);
            let mut input = [0.; 12];
            let mut sample = |at, input: &[f64]| {
                rider.drive_with_award(at, input, &mut NoAward).unwrap();
                (rider.pose.clone(), rider.face, rider.elapsed, rider.current)
            };
            assert_eq!(sample(0, &input), sample(0, &input));
            assert_ne!(sample(16, &input), sample(32, &input));
            input[9] = 12.;
            assert_eq!(sample(48, &input), sample(48, &input));
            input[9] = 0.;
            assert_eq!(sample(120, &input), sample(120, &input));
        }
    }

    #[test]
    fn production_controller_and_pack_binding_agree_on_motion_face_and_boundaries() {
        for animation_type in [0, 1] {
            let alternate = animation_type == 1;
            let mut rider = transition_fixture(animation_type);
            let mut award = NoAward;
            let face = |standard, alternate_face| if alternate { alternate_face } else { standard };
            let mut input = [0.; 12];
            let mut drive = |rider: &mut Transition, time, input: &[f64], state, expected_face| {
                rider.drive_with_award(time, input, &mut award).unwrap();
                assert_eq!(
                    rider.resource_accepted_motion(),
                    state,
                    "variant {animation_type} at {time}"
                );
                assert_eq!(
                    rider.face, expected_face,
                    "variant {animation_type} at {time}"
                );
            };

            drive(&mut rider, 1000, &input, 3, face(40., 10.));
            drive(&mut rider, 1300, &input, 3, face(40., 10.));
            input[1] = 1.;
            drive(&mut rider, 1400, &input, 4, face(41., 10.));
            if !alternate {
                assert!(rider.pose[0][3] > 40. && rider.pose[0][3] < 41.);
                drive(&mut rider, 1798, &input, 4, 41.);
                assert!(rider.pose[0][3] < 41.);
                drive(&mut rider, 1799, &input, 4, 41.);
                assert_eq!(rider.pose[0][3], 41.);
            }
            input[0] = -0.6;
            input[1] = -1.;
            drive(&mut rider, 1800, &input, 9, face(46., 10.));
            input[3] = 3.;
            drive(&mut rider, 2200, &input, 14, face(51., 10.));

            input = [0.; 12];
            input[8] = 20.;
            input[10] = 1.;
            drive(&mut rider, 2500, &input, 11, face(48., 10.));
            input[8] = 40.;
            drive(&mut rider, 2600, &input, 10, face(47., 10.));
            input = [0.; 12];
            drive(&mut rider, 2749, &input, 10, face(47., 10.));
            drive(&mut rider, 2750, &input, 10, face(51., 10.));
            drive(&mut rider, 3599, &input, 10, face(51., 10.));
            drive(&mut rider, 3600, &input, 3, face(40., 10.));

            input[9] = 12.;
            drive(&mut rider, 4000, &input, 12, face(49., 22.));
            input = [0.; 12];
            let finish_span = if alternate { 6300 } else { 5250 };
            drive(
                &mut rider,
                4000 + finish_span - 1,
                &input,
                12,
                face(49., 22.),
            );
            drive(&mut rider, 4000 + finish_span, &input, 12, face(40., 10.));
            rider.reset_with_award(&mut award).unwrap();
            assert_eq!(rider.resource_accepted_motion(), 3);
            assert_eq!(rider.face, face(40., 10.));
            assert_eq!(rider.elapsed, 0);
            assert!(!rider.resource_pending());
        }
    }

    #[test]
    fn pet_observes_accepted_base_motion_in_alternate_controller() {
        let mut wire = vec![1., 40.];
        for _ in 0..48 {
            wire.extend([0., 0., 0., 0.]);
        }
        wire.extend([0., 0., 0., 0., 1., 0., 0., 25., 4.]);
        // Idle; a temporary turn that blocks another continuous turn; finish.
        for values in [
            [25., 0., 0., -1., -1.],
            [26., 0., 0., 150., 5000.],
            [27., 0., 0., -1., -1.],
            [34., 0., 0., 250., 5000.],
        ] {
            wire.extend(values);
        }
        wire.extend([0., 0.]);
        let mut reader = Reader { data: &wire, at: 0 };
        let mut rider = Transition::read(&mut reader).unwrap();
        rider.control("alternate", false).unwrap();
        rider.submit_animation_state(4).unwrap();
        assert_eq!(rider.current, 26);
        assert_eq!(rider.resource_accepted_motion(), 4);
        rider.submit_animation_state(5).unwrap();
        assert_eq!(rider.current, 26);
        assert_eq!(rider.resource_accepted_motion(), 4);
        rider.submit_animation_state(12).unwrap();
        assert_eq!(rider.current, 34);
        assert_eq!(rider.resource_accepted_motion(), 12);
    }
}
