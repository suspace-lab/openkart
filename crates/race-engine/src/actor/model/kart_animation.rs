//! Original 55-channel ReKart sequence clocks and transform state machine.
//! Keys are decoded once from resident raw arenas; frame sampling never visits host.
use crate::RuntimeErrorExt;
use crate::{
    actor::animation_source::{animation_reference, ModelKeys},
    actor_math::f,
    asset_resources::AssetGraph,
};
use openkart_resources::{asset_graph::ModelAnimationRef, KeyCategory};
use serde_json::Value;
use std::sync::Arc;
type R<T> = Result<T, String>;
fn arr(v: &Value) -> R<&Vec<Value>> {
    v.as_array().ok_or("Kart animation array missing".into())
}
fn number(v: &Value) -> R<f64> {
    v.as_f64()
        .filter(|n| n.is_finite())
        .ok_or("Kart animation number invalid".into())
}
fn uint(v: f64) -> u32 {
    if v.is_finite() {
        v.trunc().rem_euclid(4294967296.) as u32
    } else {
        0
    }
}
fn word(b: &[u8], at: usize) -> R<u32> {
    Ok(u32::from_le_bytes(
        b.get(at..at + 4)
            .ok_or("Kart key truncated")?
            .try_into()
            .unwrap(),
    ))
}
fn float(b: &[u8], at: usize) -> R<f64> {
    let n = f32::from_bits(word(b, at)?) as f64;
    if n.is_finite() {
        Ok(n)
    } else {
        Err("Kart animation key nonfinite".into())
    }
}
#[derive(Clone, Default)]
struct Clock {
    anchor: u32,
    previous: u32,
    reverse: bool,
    offset: u32,
}
#[derive(Clone, Copy)]
struct Base {
    phase: u32,
    cycle: u32,
}
impl Base {
    fn read(v: &Value) -> R<Self> {
        Ok(Self {
            phase: uint(number(&v["phase"])?),
            cycle: uint(number(&v["cycleMode"])?),
        })
    }
}
fn time(
    base: Base,
    clock: &mut Clock,
    now: u32,
    range: [u32; 2],
    frequency: f64,
    clamp: bool,
) -> u32 {
    if clock.anchor == 0 && now != 0 {
        clock.anchor = now
    }
    let shifted = clock.anchor.wrapping_add(base.phase);
    let mut elapsed = if now < shifted {
        0
    } else {
        now.wrapping_add(base.phase).wrapping_sub(clock.anchor)
    };
    if clock.offset != 0 {
        elapsed = elapsed.wrapping_add(clock.offset)
    }
    if (frequency as f32).to_bits() != 0x3f800000 {
        elapsed = uint(f(f(elapsed as f64) * frequency))
    }
    let duration = uint(f(f(range[1].wrapping_sub(range[0]) as f64) * frequency));
    if duration == 0 {
        return elapsed;
    }
    match if clamp { 2 } else { base.cycle } {
        0 => (elapsed % duration).wrapping_add(range[0]),
        1 => {
            let cycle = elapsed / duration;
            if cycle != clock.previous {
                clock.reverse = !clock.reverse
            }
            clock.previous = cycle;
            let remainder = elapsed % duration;
            if clock.reverse {
                duration.wrapping_sub(remainder)
            } else {
                remainder
            }
        }
        2 => {
            if elapsed < range[0] {
                range[0]
            } else if elapsed > range[1] {
                range[1]
            } else {
                elapsed
            }
        }
        _ => now,
    }
}
fn pair<T>(keys: &[(u32, T)], now: u32) -> (&T, &T, u32, u32, bool) {
    let mut i = 0;
    while i + 1 < keys.len() && now > keys[i + 1].0 {
        i += 1
    }
    let next = (i + 1).min(keys.len() - 1);
    (
        &keys[i].1,
        &keys[next].1,
        keys[i].0,
        keys[next].0,
        i == next,
    )
}
fn fraction(a: u32, b: u32, now: u32) -> f64 {
    let span = b.wrapping_sub(a);
    if span == 0 {
        0.
    } else {
        f(f(now.wrapping_sub(a) as f64) / f(span as f64))
    }
}
#[derive(Clone)]
struct Vector {
    keys: Vec<(u32, [f64; 3])>,
}
impl Vector {
    fn read(v: ModelKeys<'_>, kind: u32) -> R<Self> {
        if !v.is_fixed(kind, Some(KeyCategory::Vec3)) {
            return Err("Unsupported kart vector track".into());
        }
        let mut keys = Vec::new();
        for b in v.rows("Kart animation array missing", "Kart key byte invalid")? {
            keys.push((word(&b, 0)?, [float(&b, 4)?, float(&b, 8)?, float(&b, 12)?]))
        }
        if keys.is_empty() {
            return Err("Empty kart vector track".into());
        }
        Ok(Self { keys })
    }
    fn sample(&self, now: u32) -> [f64; 3] {
        let (a, b, start, stop, same) = pair(&self.keys, now);
        if same {
            return *a;
        }
        let weight = fraction(start, stop, now);
        std::array::from_fn(|i| f(f(b[i] * weight) + f(a[i] * f(1. - weight))))
    }
}
#[derive(Clone)]
struct Scalar {
    kind: u32,
    keys: Vec<(u32, [f64; 3])>,
}
impl Scalar {
    fn read(v: ModelKeys<'_>) -> R<Self> {
        let kind = match v {
            ModelKeys::Native(keys) => keys.kind,
            ModelKeys::Edited(row) => number(&row["keyType"])? as u32,
            ModelKeys::Other => return Err("Kart animation number invalid".into()),
        };
        let fixed_float = match v {
            ModelKeys::Edited(row) => row["kind"] == "fixed" && row["category"] == "float",
            _ => v.is_fixed(kind, Some(KeyCategory::Float)),
        };
        if !fixed_float || !matches!(kind, 0 | 3) {
            return Err("Unsupported kart scalar track".into());
        }
        let mut keys = Vec::new();
        for b in v.rows("Kart animation array missing", "Kart key byte invalid")? {
            keys.push((
                word(&b, 0)?,
                [
                    float(&b, 4)?,
                    if kind == 0 { float(&b, 8)? } else { 0. },
                    if kind == 0 { float(&b, 12)? } else { 0. },
                ],
            ))
        }
        if keys.is_empty() {
            return Err("Empty kart scalar track".into());
        }
        Ok(Self { kind, keys })
    }
    fn sample(&self, now: u32) -> f64 {
        let (a, b, start, stop, same) = pair(&self.keys, now);
        if same || self.kind == 3 {
            return a[0];
        }
        let weight = fraction(start, stop, now);
        let delta = f(b[0] - a[0]);
        let mut value = f(f(a[2] + b[1]) - f(2. * delta));
        value = f(f(value * weight) + f(f(3. * delta) - f(f(2. * a[2]) + b[1])));
        value = f(f(value * weight) + a[2]);
        f(f(value * weight) + a[0])
    }
}
#[derive(Clone)]
struct Rotation {
    axes: [Scalar; 3],
}
impl Rotation {
    fn read(v: ModelKeys<'_>) -> R<Self> {
        let axes = match v {
            ModelKeys::Native(keys)
                if keys.kind == 4 && keys.model_category() == Some(KeyCategory::Rotation) =>
            {
                keys.components()
                    .ok_or("Unsupported kart rotation track")?
                    .each_ref()
                    .map(ModelKeys::Native)
            }
            ModelKeys::Edited(row)
                if row["kind"] == "composite"
                    && row["category"] == "rotation"
                    && row["keyType"] == 4 =>
            {
                let [a, b, c] = arr(&row["components"])?.as_slice() else {
                    return Err("Kart rotation axes count".into());
                };
                [a, b, c].map(ModelKeys::Edited)
            }
            _ => return Err("Unsupported kart rotation track".into()),
        };
        Ok(Self {
            axes: [
                Scalar::read(axes[0])?,
                Scalar::read(axes[1])?,
                Scalar::read(axes[2])?,
            ],
        })
    }
    fn sample(&self, now: u32) -> [[f64; 3]; 3] {
        let angles = self.axes.each_ref().map(|s| s.sample(now));
        let qx = axis(angles[0], 0);
        let qy = axis(angles[1], 1);
        let qz = axis(angles[2], 2);
        let q = quaternion(qz, quaternion(qy, quaternion(qx, [1., 0., 0., 0.])));
        let m = crate::actor_math::matrix([0., 0., 0., q[1], q[2], q[3], q[0]]);
        [[m[0], m[1], m[2]], [m[4], m[5], m[6]], [m[8], m[9], m[10]]]
    }
}
// PARITY-LOCK(kart-axis-number-trig): retain Number sin/cos plus the original
// f32 operation order for Kart55 axes. Native libm/SIMD is NOT_MEASURED; require
// all states/clips, signed-zero poses, shared actor pixels and CPU A/B first.
fn axis(angle: f64, index: usize) -> [f64; 4] {
    let half = f(angle * f(0.5));
    let mut out = [f(crate::number_math::cos(half)), 0., 0., 0.];
    out[index + 1] = f(crate::number_math::sin(half));
    out
}
fn quaternion(l: [f64; 4], r: [f64; 4]) -> [f64; 4] {
    let [w, x, y, z] = l;
    let [a, b, c, d] = r;
    [
        f(f(f(f(w * a) - f(x * b)) - f(y * c)) - f(z * d)),
        f(f(f(f(w * b) + f(x * a)) + f(y * d)) - f(z * c)),
        f(f(f(f(w * c) - f(x * d)) + f(y * a)) + f(z * b)),
        f(f(f(f(w * d) + f(x * c)) - f(y * b)) + f(z * a)),
    ]
}
#[derive(Clone)]
struct Visibility {
    keys: Vec<(u32, u8)>,
}
impl Visibility {
    fn read(v: ModelKeys<'_>) -> R<Self> {
        if !v.is_fixed(3, Some(KeyCategory::Visibility)) {
            return Err("Unsupported kart visibility track".into());
        }
        let mut keys = Vec::new();
        for b in v.rows("Kart animation array missing", "Kart key byte invalid")? {
            keys.push((
                word(&b, 0)?,
                *b.get(4).ok_or("Kart visibility key truncated")?,
            ))
        }
        if keys.is_empty() {
            return Err("Empty kart visibility track".into());
        }
        Ok(Self { keys })
    }
    fn range(&self) -> [u32; 2] {
        if self.keys.len() > 1 {
            [self.keys[0].0, self.keys.last().unwrap().0]
        } else {
            [0, 0]
        }
    }
    fn sample(&self, now: u32) -> u8 {
        let mut i = 0;
        while i + 1 < self.keys.len() && now > self.keys[i + 1].0 {
            i += 1
        }
        self.keys[i].1
    }
}
struct Channel {
    base: Base,
    vis_base: Base,
    prs: Clock,
    visibility: Clock,
    position: Option<Vector>,
    rotation: Option<Rotation>,
    scale: Option<Vector>,
    ranges: [u32; 6],
    visible: Visibility,
}
struct Clip {
    channels: Vec<Channel>,
    maximum: u32,
    span: u32,
}
impl Channel {
    fn read<'a>(
        graph: &'a AssetGraph,
        prs: ModelAnimationRef<'a>,
        visibility: ModelAnimationRef<'a>,
        minimum: &mut u32,
        maximum: &mut u32,
    ) -> R<Self> {
        if !matches!(prs, ModelAnimationRef::Prs(_))
            && !matches!(prs, ModelAnimationRef::Edited(row) if row["className"] == "PRSTontroller")
            || !matches!(visibility, ModelAnimationRef::Visibility(_))
                && !matches!(visibility, ModelAnimationRef::Edited(row) if row["className"] == "VisTontroller")
        {
            return Err("KartSequence channel classes".into());
        }
        let (position, rotation, scale, ranges) = match prs {
            ModelAnimationRef::Prs(prs) => (
                ModelKeys::authored(graph, prs.position)?,
                ModelKeys::authored(graph, prs.rotation)?,
                ModelKeys::authored(graph, prs.scale)?,
                prs.first_last,
            ),
            ModelAnimationRef::Edited(prs) => {
                let position = ModelKeys::read(graph, &prs["position"])?;
                let rotation = ModelKeys::read(graph, &prs["rotation"])?;
                let scale = ModelKeys::read(graph, &prs["scale"])?;
                let range = arr(&prs["firstLastCache"])?;
                if range.len() != 6 {
                    return Err("Kart PRS span cache".into());
                }
                let ranges = std::array::from_fn(|i| range[i].as_u64().unwrap_or(0) as u32);
                (position, rotation, scale, ranges)
            }
            _ => unreachable!("kart PRS class validated"),
        };
        let visible = Visibility::read(match visibility {
            ModelAnimationRef::Visibility(visibility) => {
                ModelKeys::authored(graph, Some(visibility.keys))?
            }
            ModelAnimationRef::Edited(row) => ModelKeys::read(graph, &row["visibility"])?,
            _ => unreachable!("kart visibility class validated"),
        })?;
        for (index, present) in [!position.is_null(), !rotation.is_null(), !scale.is_null()]
            .into_iter()
            .enumerate()
        {
            if present {
                *minimum = (*minimum).min(ranges[index * 2]);
                *maximum = (*maximum).max(ranges[index * 2 + 1]);
            }
        }
        let visibility_range = visible.range();
        *minimum = (*minimum).min(visibility_range[0]);
        *maximum = (*maximum).max(visibility_range[1]);
        let base = match prs {
            ModelAnimationRef::Prs(prs) => Base {
                phase: prs.clock.phase,
                cycle: prs.clock.cycle,
            },
            ModelAnimationRef::Edited(row) => Base::read(&row["base"])?,
            _ => unreachable!("kart PRS class validated"),
        };
        let vis_base = match visibility {
            ModelAnimationRef::Visibility(visibility) => Base {
                phase: visibility.clock.phase,
                cycle: visibility.clock.cycle,
            },
            ModelAnimationRef::Edited(row) => Base::read(&row["base"])?,
            _ => unreachable!("kart visibility class validated"),
        };
        Ok(Self {
            base,
            vis_base,
            prs: Clock::default(),
            visibility: Clock::default(),
            position: (!position.is_null())
                .then(|| Vector::read(position, 1))
                .transpose()?,
            rotation: (!rotation.is_null())
                .then(|| Rotation::read(rotation))
                .transpose()?,
            scale: (!scale.is_null())
                .then(|| Vector::read(scale, 0))
                .transpose()?,
            ranges,
            visible,
        })
    }
}

impl Clip {
    fn read(graph: &AssetGraph) -> R<Self> {
        let sequence = animation_reference(graph, &graph.root["root"])?;
        let mut channels = Vec::with_capacity(55);
        let mut minimum = u32::MAX;
        let mut maximum = 0;
        match sequence {
            ModelAnimationRef::Kart(sequence) => {
                for (prs, visibility) in sequence.channels() {
                    let p = graph
                        .model_animation(prs)
                        .ok_or("Asset graph object reference is dangling")?;
                    let v = graph
                        .model_animation(visibility)
                        .ok_or("Asset graph object reference is dangling")?;
                    channels.push(Channel::read(graph, p, v, &mut minimum, &mut maximum)?);
                }
            }
            ModelAnimationRef::Edited(sequence)
                if sequence["className"] == "KartSequence"
                    && arr(&sequence["channels"])?.len() == 55 =>
            {
                for value in arr(&sequence["channels"])? {
                    let p = animation_reference(graph, &value["prs"])?;
                    let v = animation_reference(graph, &value["visibility"])?;
                    channels.push(Channel::read(graph, p, v, &mut minimum, &mut maximum)?);
                }
            }
            _ => return Err("KartSequence requires55 channels".into()),
        }
        if minimum == u32::MAX {
            minimum = 0
        }
        Ok(Self {
            channels,
            maximum,
            span: maximum.wrapping_sub(minimum).wrapping_add(1),
        })
    }
}

#[derive(Clone)]
struct Pose {
    node: usize,
    enabled: bool,
    position: [f64; 3],
    basis: [[f64; 3]; 3],
    scale: [f64; 3],
}

impl Pose {
    fn authored(node: usize, source: openkart_resources::asset_graph::ModelNodeRef<'_>) -> R<Self> {
        let transform = source.transform();
        if transform
            .translation
            .iter()
            .chain(transform.basis.iter().flatten())
            .chain(&transform.scale)
            .any(|n| !n.is_finite())
        {
            return Err("Kart animation number invalid".into());
        }
        Ok(Self {
            node,
            enabled: source.enabled(),
            position: transform.translation,
            basis: transform.basis,
            scale: transform.scale,
        })
    }

    fn read(node: usize, value: &Value) -> R<Self> {
        let transform = &value["transform"];
        let vector =
            |v: &Value| -> R<[f64; 3]> { Ok([number(&v[0])?, number(&v[1])?, number(&v[2])?]) };
        Ok(Self {
            node,
            enabled: number(&value["nodeEnabled"])? != 0.,
            position: vector(&transform["translation"])?,
            basis: [
                vector(&transform["basis"][0])?,
                vector(&transform["basis"][1])?,
                vector(&transform["basis"][2])?,
            ],
            scale: vector(&transform["scale"])?,
        })
    }
    fn matrix(&self) -> [f64; 16] {
        let mut out = [0.; 16];
        for row in 0..3 {
            for column in 0..3 {
                out[column * 4 + row] = f(self.basis[row][column] * self.scale[column])
            }
            out[12 + row] = self.position[row]
        }
        out[15] = 1.;
        out
    }
}
type NodeUpdate = (usize, [f64; 16], bool);

pub struct Animation {
    // Scratch for this sample only. Keep capacity with the owning animation.
    updates: Vec<NodeUpdate>,
    clips: Vec<Option<Clip>>,
    poses: Vec<Option<Pose>>,
    bind: Vec<Option<Pose>>,
    state: usize,
    bound: bool,
    entered: u32,
    duration: u32,
    offset: u32,
    elapsed: u32,
    p872: bool,
    custom: bool,
    auto: bool,
    threshold: f64,
    transform_time: u32,
}
impl Animation {
    pub fn read(
        model: &AssetGraph,
        assets: &[Arc<AssetGraph>],
        config: &Value,
        node_count: usize,
    ) -> R<Self> {
        let mut clips = Vec::new();
        for index in arr(&config["clips"])? {
            let value = number(index)?;
            if value < 0. {
                clips.push(None)
            } else {
                if value.fract() != 0. {
                    return Err("Kart raw clip owner index".into());
                }
                let graph = assets
                    .get(value as usize)
                    .ok_or("Kart raw clip owner index")?;
                clips.push(Some(Clip::read(graph)?))
            }
        }
        if clips.len() > 16 {
            return Err("Kart clip count limit".into());
        }
        let mut poses = Vec::new();
        for binding in arr(&config["poses"])? {
            if binding.is_null() {
                poses.push(None);
                continue;
            }
            let id = number(&binding[0])? as u16;
            let node = number(&binding[1])?;
            if node < 0. || node.fract() != 0. || node >= node_count as f64 {
                return Err("Kart animated node binding".into());
            }
            poses.push(Some(if let Some(source) = model.model_node_view(id) {
                Pose::authored(node as usize, source)?
            } else {
                Pose::read(
                    node as usize,
                    model.object(id).ok_or("Kart animated source missing")?,
                )?
            }));
        }
        if poses.len() != 55 {
            return Err("Kart animated bindings count".into());
        }
        let mut out = Self {
            clips,
            updates: Vec::new(),
            bind: poses.clone(),
            poses,
            state: 0,
            bound: false,
            entered: 0,
            duration: 0,
            offset: 0,
            elapsed: 0,
            p872: config["p872Transform"] == true,
            custom: config["customTransformOnDual"] == true,
            auto: config["isTransformAutoCharge"] == true,
            threshold: number(&config["autoChargeLowSpeed"])?,
            transform_time: uint(number(&config["transformTime"])?),
        };
        if (0..4).all(|i| out.clips.get(i).is_some_and(Option::is_some)) {
            out.enter(0, 0, 0);
            out.advance(0)?;
        }
        Ok(out)
    }
    fn has(&self, state: usize) -> bool {
        self.clips.get(state).is_some_and(Option::is_some)
    }
    fn enter(&mut self, state: usize, now: u32, duration: u32) -> bool {
        if !self.has(state) {
            return false;
        }
        let clip = self.clips[state].as_ref().unwrap();
        let mut reverse_elapsed = 0;
        if self.p872 && ((self.state == 1 && state == 3) || (self.state == 3 && state == 1)) {
            let previous = if self.duration > 0 {
                self.duration
            } else {
                self.clips[self.state]
                    .as_ref()
                    .map(|c| c.maximum)
                    .unwrap_or(0)
            };
            let next = if duration > 0 { duration } else { clip.maximum };
            if previous > 0 {
                reverse_elapsed = uint(f(
                    f(next as f64) * f(1. - f(self.elapsed as f64 / previous as f64))
                ))
            }
        }
        self.state = state;
        self.bound = true;
        self.entered = now;
        self.offset = reverse_elapsed;
        self.elapsed = reverse_elapsed;
        self.duration = duration;
        for channel in &mut self.clips[state].as_mut().unwrap().channels {
            channel.prs = Clock {
                anchor: now,
                offset: reverse_elapsed,
                ..Default::default()
            };
            channel.visibility = Clock {
                anchor: now,
                offset: reverse_elapsed,
                ..Default::default()
            };
        }
        true
    }
    fn sequence_elapsed(&mut self, now: u32) -> u32 {
        if self.entered == 0 {
            self.entered = now
        }
        now.saturating_sub(self.entered)
            .wrapping_add(if self.p872 { self.offset } else { 0 })
    }
    fn advance(&mut self, now: u32) -> R<&[NodeUpdate]> {
        self.updates.clear();
        if !self.has(self.state) {
            return Ok(&[]);
        }
        let elapsed = self.sequence_elapsed(now);
        let clip = self.clips[self.state].as_ref().unwrap();
        let duration = if self.duration > 0 {
            self.duration
        } else {
            clip.maximum
        };
        let next = match self.state {
            1 | 6 => Some(2),
            3 => Some(0),
            4 => Some(5),
            _ => None,
        };
        if elapsed >= duration {
            if let Some(next) = next.filter(|n| self.has(*n)) {
                self.enter(next, now, 0);
            }
        }
        if !self.bound {
            return Ok(&[]);
        }
        let clip = self.clips[self.state].as_mut().unwrap();
        let frequency = if self.duration > 0 {
            f(clip.span as f64 / self.duration as f64)
        } else {
            f(1.)
        };
        let clamp = self.state == 6;
        for (index, channel) in clip.channels.iter_mut().enumerate() {
            let Some(pose) = self.poses[index].as_mut() else {
                continue;
            };
            if let Some(track) = &channel.position {
                let sample = time(
                    channel.base,
                    &mut channel.prs,
                    now,
                    [channel.ranges[0], channel.ranges[1]],
                    frequency,
                    clamp,
                );
                pose.position = track.sample(sample)
            }
            if let Some(track) = &channel.rotation {
                let sample = time(
                    channel.base,
                    &mut channel.prs,
                    now,
                    [channel.ranges[2], channel.ranges[3]],
                    frequency,
                    clamp,
                );
                pose.basis = track.sample(sample)
            }
            if let Some(track) = &channel.scale {
                let sample = time(
                    channel.base,
                    &mut channel.prs,
                    now,
                    [channel.ranges[4], channel.ranges[5]],
                    frequency,
                    clamp,
                );
                pose.scale = track.sample(sample)
            }
            let sample = time(
                channel.vis_base,
                &mut channel.visibility,
                now,
                channel.visible.range(),
                frequency,
                clamp,
            );
            self.updates.push((
                pose.node,
                pose.matrix(),
                pose.enabled && channel.visible.sample(sample) != 0,
            ));
        }
        if self.p872 {
            self.elapsed = self.sequence_elapsed(now)
        }
        Ok(&self.updates)
    }
    pub fn frame(&mut self, now: u32, input: &[f64]) -> R<(usize, &[NodeUpdate])> {
        let previous = self.state;
        if input[45] != 0. && !self.custom && self.state < 4 {
            self.enter(4, 0, 1);
        }
        if input[46] != 0. {
            let dual = input[42] as u32;
            let state = input[43] as u32;
            let active = if self.custom {
                dual == 1 || (dual == 3 && state == 10)
            } else if self.p872 {
                state == 3 || state == 4
            } else {
                self.auto && input[44] > self.threshold || state > 2 && state < 12
            };
            if !self.custom && !self.p872 {
                if dual == 1 || dual == 2 {
                    if active && self.state == 2 {
                        self.enter(4, now, self.transform_time);
                    }
                } else if state != 10 && (self.state == 4 || self.state == 5) {
                    self.enter(6, now, 0);
                }
            }
            if active && (self.state == 0 || self.state == 3) {
                self.enter(1, now, self.transform_time);
            } else if !active && (self.state == 1 || self.state == 2) {
                self.enter(3, now, 0);
            }
        }
        Ok((previous, self.advance(now)?))
    }
    pub fn command(
        &mut self,
        op: u32,
        state: u32,
        time: u32,
        duration: u32,
    ) -> Result<bool, &'static str> {
        match op {
            0 => {
                self.reset_at(time).map_err(|_| "Kart animation reset")?;
                Ok(true)
            }
            1 => Ok(self.enter(state as usize, time, duration)),
            2 => Ok(if !self.custom && self.state < 4 {
                self.enter(4, 0, 1)
            } else {
                false
            }),
            _ => Err("Unknown kart animation command"),
        }
    }
    fn reset_at(&mut self, time: u32) -> R<()> {
        self.poses = self.bind.clone();
        self.enter(0, time, 0);
        self.advance(time)?;
        Ok(())
    }
    pub fn reset(&mut self) -> R<()> {
        self.reset_at(0)
    }
    pub fn slot(&self) -> usize {
        self.state
    }
    pub fn entering_transform(&self) -> bool {
        self.state == 1 && self.bound && self.has(1)
    }
    pub(crate) fn suppresses_primary_port_node(&self, node: usize) -> bool {
        if !self.bound {
            return false;
        }
        let target = match self.state {
            1 | 2 | 6 => self
                .clips
                .get(2)
                .and_then(Option::as_ref)
                .or_else(|| self.clips.get(1).and_then(Option::as_ref)),
            4 | 5 => self
                .clips
                .get(5)
                .and_then(Option::as_ref)
                .or_else(|| self.clips.get(4).and_then(Option::as_ref)),
            _ => return false,
        };
        let Some(clip) = target else {
            return false;
        };
        self.poses.iter().enumerate().any(|(ch, pose)| {
            pose.as_ref().is_some_and(|p| p.node == node)
                && clip
                    .channels
                    .get(ch)
                    .and_then(|channel| channel.visible.keys.last())
                    .is_some_and(|&(_, value)| value == 0)
        })
    }
    #[cfg(test)]
    pub(crate) fn test_visibility_animation(
        bound_nodes: &[Option<usize>],
        clip_specs: &[Option<(u32, Vec<Vec<(u32, u8)>>)>],
        p872: bool,
    ) -> Self {
        let clips = clip_specs
            .iter()
            .map(|spec| {
                spec.as_ref().map(|(maximum, tracks)| Clip {
                    channels: tracks
                        .iter()
                        .map(|keys| Channel {
                            base: Base { phase: 0, cycle: 0 },
                            vis_base: Base { phase: 0, cycle: 0 },
                            prs: Clock::default(),
                            visibility: Clock::default(),
                            position: None,
                            rotation: None,
                            scale: None,
                            ranges: [0; 6],
                            visible: Visibility { keys: keys.clone() },
                        })
                        .collect(),
                    maximum: *maximum,
                    span: maximum.wrapping_add(1),
                })
            })
            .collect();
        let poses: Vec<Option<Pose>> = bound_nodes
            .iter()
            .map(|node| {
                node.map(|node| Pose {
                    node,
                    enabled: true,
                    position: [0., 0., 0.],
                    basis: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
                    scale: [1., 1., 1.],
                })
            })
            .collect();
        let mut out = Self {
            clips,
            updates: Vec::new(),
            bind: poses.clone(),
            poses,
            state: 0,
            bound: false,
            entered: 0,
            duration: 0,
            offset: 0,
            elapsed: 0,
            p872,
            custom: false,
            auto: false,
            threshold: 100.,
            transform_time: 666,
        };
        if (0..4).all(|i| out.clips.get(i).is_some_and(Option::is_some)) {
            out.enter(0, 0, 0);
            out.advance(0).unwrap();
        }
        out
    }
    pub fn state(&self) -> Vec<f64> {
        vec![
            self.state as f64,
            self.entered as f64,
            self.duration as f64,
            self.offset as f64,
            self.elapsed as f64,
            if self.bound { 1. } else { 0. },
        ]
    }
    pub fn capture_practice_state(&self, mut node_enabled: impl FnMut(usize) -> bool) -> Vec<f64> {
        let mut out = vec![
            self.state as f64,
            if self.bound { 1. } else { 0. },
            self.entered as f64,
            self.duration as f64,
            self.offset as f64,
            self.elapsed as f64,
        ];
        for clip in self.clips.iter().flatten() {
            for channel in &clip.channels {
                for clock in [&channel.prs, &channel.visibility] {
                    out.extend([
                        clock.anchor as f64,
                        clock.previous as f64,
                        if clock.reverse { 1. } else { 0. },
                        clock.offset as f64,
                    ]);
                }
            }
        }
        for pose in self.poses.iter().flatten() {
            out.extend(pose.position);
            out.extend(pose.basis[0]);
            out.extend(pose.basis[1]);
            out.extend(pose.basis[2]);
            out.extend(pose.scale);
            out.push(if node_enabled(pose.node) { 1. } else { 0. });
        }
        out
    }
    pub fn restore_practice_state(
        &mut self,
        values: &[f64],
    ) -> Result<Vec<(usize, [f64; 16], bool)>, &'static str> {
        let channels: usize = self.clips.iter().flatten().map(|c| c.channels.len()).sum();
        let bound_poses = self.poses.iter().flatten().count();
        let expected = 6 + channels * 8 + bound_poses * 16;
        if values.len() != expected || values.iter().any(|v| !v.is_finite()) {
            return Err("Invalid kart practice state");
        }
        let word = |v: f64| -> Result<u32, &'static str> {
            if (0. ..=u32::MAX as f64).contains(&v) && v.fract() == 0. {
                Ok(v as u32)
            } else {
                Err("Invalid kart practice clock")
            }
        };
        let flag = |v: f64| -> Result<bool, &'static str> {
            match v {
                0. => Ok(false),
                1. => Ok(true),
                _ => Err("Invalid kart practice flag"),
            }
        };
        let state = word(values[0])? as usize;
        let bound = flag(values[1])?;
        if self.clips.is_empty() {
            if state != 0 || bound {
                return Err("Invalid kart practice slot");
            }
        } else if state >= self.clips.len() || (bound && !self.has(state)) {
            return Err("Invalid kart practice slot");
        }
        let entered = word(values[2])?;
        let duration = word(values[3])?;
        let offset = word(values[4])?;
        let elapsed = word(values[5])?;
        let mut cursor = 6;
        let mut clocks = Vec::with_capacity(channels);
        for _ in 0..channels {
            let prs = Clock {
                anchor: word(values[cursor])?,
                previous: word(values[cursor + 1])?,
                reverse: flag(values[cursor + 2])?,
                offset: word(values[cursor + 3])?,
            };
            let visibility = Clock {
                anchor: word(values[cursor + 4])?,
                previous: word(values[cursor + 5])?,
                reverse: flag(values[cursor + 6])?,
                offset: word(values[cursor + 7])?,
            };
            cursor += 8;
            clocks.push((prs, visibility));
        }
        let mut restored_poses = Vec::with_capacity(bound_poses);
        let mut updates = Vec::with_capacity(bound_poses);
        for existing in self.poses.iter().flatten() {
            let mut next = existing.clone();
            next.position.copy_from_slice(&values[cursor..cursor + 3]);
            next.basis[0].copy_from_slice(&values[cursor + 3..cursor + 6]);
            next.basis[1].copy_from_slice(&values[cursor + 6..cursor + 9]);
            next.basis[2].copy_from_slice(&values[cursor + 9..cursor + 12]);
            next.scale
                .copy_from_slice(&values[cursor + 12..cursor + 15]);
            let visible = flag(values[cursor + 15])?;
            cursor += 16;
            let matrix = next.matrix();
            if matrix.iter().any(|v| !v.is_finite()) {
                return Err("Nonfinite kart practice pose");
            }
            updates.push((next.node, matrix, visible));
            restored_poses.push(next);
        }
        self.state = state;
        self.bound = bound;
        self.entered = entered;
        self.duration = duration;
        self.offset = offset;
        self.elapsed = elapsed;
        let mut clock_iter = clocks.into_iter();
        for clip in self.clips.iter_mut().flatten() {
            for channel in &mut clip.channels {
                let (prs, visibility) = clock_iter.next().unwrap();
                channel.prs = prs;
                channel.visibility = visibility;
            }
        }
        let mut pose_iter = restored_poses.into_iter();
        for slot in self.poses.iter_mut().flatten() {
            *slot = pose_iter.next().unwrap();
        }
        Ok(updates)
    }
}
// PARITY-LOCK(raw-kart-clock-number): exact u32 wrap, shared PRS clocks, scalar
// polynomial evaluation and Number sin/cos preserve existing transform actions.
// Native libm/SIMD or independent channel clocks are NOT_MEASURED and can alter
// authored motion; require all seven states, reversals, duration/phase/cycle,
// sparse bindings, wheel overwrite and independent CPU/GPU/behavior A/B first.
/// Bounded CPU diagnostic/compatibility view of the production actor sampler.
/// Resource decoding and sampling are the same functions used by Actor::update.
pub struct ResourceKartAnimation {
    inner: Animation,
}
impl ResourceKartAnimation {
    pub fn new(
        model: &crate::asset_resources::ResourceAsset,
        handles: &[u32],
        config: &str,
        nodes: u32,
    ) -> Result<ResourceKartAnimation, crate::RuntimeError> {
        let assets = handles
            .iter()
            .map(|id| crate::asset_resources::asset_graph(*id))
            .collect::<R<Vec<_>>>()
            .map_err(|e| crate::RuntimeError::message(&e))?;
        let config = serde_json::from_str(config)
            .map_err(|e| crate::RuntimeError::message(&format!("Kart sampler descriptor: {e}")))?;
        let inner = Animation::read(&model.graph, &assets, &config, nodes as usize)
            .map_err(|e| crate::RuntimeError::message(&e))?;
        Ok(Self { inner })
    }
    pub fn frame(&mut self, time: u32, input: &[f64]) -> Result<Vec<f64>, crate::RuntimeError> {
        if input.len() != 64 || input.iter().any(|n| !n.is_finite()) {
            return Err(crate::RuntimeError::message("Kart sampler input contract"));
        }
        let (previous, updates) = self
            .inner
            .frame(time, input)
            .map_err(|e| crate::RuntimeError::message(&e))?;
        let mut out = vec![previous as f64, updates.len() as f64];
        for &(node, matrix, visible) in updates {
            out.extend([node as f64, if visible { 1. } else { 0. }]);
            out.extend(matrix)
        }
        Ok(out)
    }
    pub fn state(&self) -> Vec<f64> {
        self.inner.state()
    }
    pub fn reset(&mut self) -> Result<(), crate::RuntimeError> {
        self.inner
            .reset()
            .map_err(|e| crate::RuntimeError::message(&e))
    }
}

#[cfg(test)]
mod closeout_contract_tests {
    use super::*;
    #[test]
    fn sampling_reuses_storage_without_replaying_prior_nodes() {
        let mut animation = Animation::test_visibility_animation(
            &[Some(7), Some(8)],
            &[
                Some((100, vec![vec![(0, 1)], vec![(0, 1)]])),
                Some((100, vec![vec![(0, 0)]])),
            ],
            false,
        );
        let input = [0.; 64];
        assert!(animation.enter(0, 1, 100));
        let (_, first) = animation.frame(2, &input).unwrap();
        assert_eq!(first.len(), 2);
        let storage = first.as_ptr();
        assert!(animation.enter(1, 3, 100));
        let (_, second) = animation.frame(4, &input).unwrap();
        assert_eq!(second.as_ptr(), storage);
        assert_eq!(second.len(), 1);
        assert_eq!((second[0].0, second[0].2), (7, false));
        animation.bound = false;
        assert!(animation.frame(5, &input).unwrap().1.is_empty());
        animation.reset().unwrap();
        let (_, restored) = animation.frame(6, &input).unwrap();
        assert_eq!(restored.as_ptr(), storage);
        assert_eq!(restored.len(), 2);
        assert!(restored.iter().all(|update| update.2));
    }

    // Fixed clock inputs exercise the production sampler without constructing
    // the retired host actor tree or running a second animation implementation.
    fn animation() -> Animation {
        Animation {
            clips: (0..7)
                .map(|_| {
                    Some(Clip {
                        channels: vec![],
                        maximum: 666,
                        span: 667,
                    })
                })
                .collect(),
            poses: vec![],
            updates: Vec::new(),
            bind: vec![],
            state: 0,
            bound: false,
            entered: 0,
            duration: 0,
            offset: 0,
            elapsed: 0,
            p872: false,
            custom: false,
            auto: false,
            threshold: 100.,
            transform_time: 700,
        }
    }
    #[test]
    fn original_p872_pcw24_reverse_samples_reach_the_native_clock() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/classic-transform-phase.json"
        ))
        .unwrap();
        let mut samples = 0;
        for sample in fixture["cases"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["declaredControlWord"] == "0x7f")
        {
            let value = |key: &str| sample[key].as_u64().unwrap() as u32;
            let mut owner = animation();
            owner.p872 = true;
            assert!(owner.enter(1, 10001, value("oldDuration")));
            owner.advance(10001 + value("elapsed")).unwrap();
            assert!(owner.enter(3, 10001 + value("elapsed"), value("nextDuration")));
            assert_eq!(owner.offset, value("reverseElapsed"), "{sample}");
            assert_eq!(
                owner.sequence_elapsed(10001 + value("elapsed")),
                value("reverseElapsed")
            );
            samples += 1;
        }
        assert_eq!(samples, 6);
    }
    #[test]
    fn original_p2626_transform_boundaries_reach_the_native_actor() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/standard-driving-capabilities.json"
        ))
        .unwrap();
        let samples = fixture["automaticTransform"]["cases"].as_array().unwrap();
        for sample in samples {
            let source = &sample["input"];
            let mut owner = animation();
            owner.auto = source["isTransformAutoCharge"].as_bool().unwrap();
            owner.threshold = source["autoChargeLowSpeed"].as_f64().unwrap();
            owner.transform_time = source["transformTime"].as_u64().unwrap() as u32;
            assert!(owner.enter(source["animationSlot"].as_u64().unwrap() as usize, 10000, 0));
            let mut input = [0.; 64];
            input[43] = source["state"].as_f64().unwrap();
            input[44] = source["speed"].as_f64().unwrap();
            input[46] = 1.;
            owner.frame(10001, &input).unwrap();
            assert_eq!(
                owner.state as u64,
                sample["animationSlot"].as_u64().unwrap(),
                "{}",
                sample["name"]
            );
        }
        assert_eq!(samples.len(), 13);
    }
    #[test]
    fn native_actor_keeps_ht_duration_and_countdown_transform_gates() {
        let mut owner = animation();
        owner.transform_time = 100;
        let mut input = [0.; 64];
        input[46] = 1.;
        for (time, state, expected) in [
            (1000, 2, 0),
            (1001, 18, 0),
            (2001, 18, 0),
            (2002, 3, 1),
            (2101, 3, 1),
            (2102, 3, 2),
            (2103, 0, 3),
            (2769, 0, 0),
            (2770, 4, 1),
        ] {
            input[43] = state as f64;
            owner.frame(time, &input).unwrap();
            assert_eq!(owner.state, expected, "time={time} state={state}");
        }
        owner.command(0, 0, 3000, 0).unwrap();
        assert_eq!(owner.state(), vec![0., 3000., 0., 0., 0., 1.]);
    }
    #[test]
    fn practice_restore_preserves_completed_transform_slot_and_rejects_invalid_buffers() {
        let mut owner = animation();
        owner.transform_time = 100;
        owner.poses = vec![Some(Pose {
            node: 2,
            enabled: true,
            position: [1., 2., 3.],
            basis: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            scale: [1., 1., 1.],
        })];
        owner.bind = owner.poses.clone();
        let mut input = [0.; 64];
        input[43] = 3.;
        input[46] = 1.;
        owner.frame(2000, &input).unwrap();
        assert_eq!(owner.slot(), 1);
        assert!(owner.entering_transform());
        owner.frame(2100, &input).unwrap();
        assert_eq!(owner.slot(), 2);
        assert!(!owner.entering_transform());
        let saved = owner.capture_practice_state(|_| false);
        owner.reset().unwrap();
        assert_eq!(owner.slot(), 0);
        let mut invalid = saved.clone();
        invalid[0] = 99.;
        assert!(owner.restore_practice_state(&invalid).is_err());
        assert_eq!(owner.slot(), 0);
        let updates = owner.restore_practice_state(&saved).unwrap();
        assert_eq!(owner.slot(), 2);
        assert!(!owner.entering_transform());
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].0, 2);
        assert!(!updates[0].2);
        owner.frame(2116, &input).unwrap();
        assert_eq!(owner.slot(), 2);
        assert!(!owner.entering_transform());
        owner.custom = true;
        assert!(!owner.command(2, 0, 0, 0).unwrap());
        assert_eq!(owner.slot(), 2);
    }
}

#[cfg(test)]
mod sequence_source_tests {
    use super::*;
    use crate::actor::animation_source::tests::{bits, edited, sequence, Fixture};

    #[test]
    fn kart_sequence_keeps_outer_ranges_and_borrowed_axis_keys() {
        let native = Clip::read(&sequence(Fixture::Kart)).unwrap();
        let edited = Clip::read(&edited(Fixture::Kart)).unwrap();
        assert_eq!((native.maximum, native.span), (edited.maximum, edited.span));
        assert_eq!(native.channels.len(), 55);
        for (native, edited) in native.channels.iter().zip(&edited.channels) {
            assert_eq!(native.ranges, edited.ranges);
            assert_eq!(native.base.phase, edited.base.phase);
            for time in [0, 1, 4, 16, 17] {
                for (native, edited) in [
                    (&native.position, &edited.position),
                    (&native.scale, &edited.scale),
                ] {
                    assert_eq!(
                        bits(&native.as_ref().unwrap().sample(time)),
                        bits(&edited.as_ref().unwrap().sample(time))
                    );
                }
                for (native, edited) in native
                    .rotation
                    .as_ref()
                    .unwrap()
                    .axes
                    .iter()
                    .zip(&edited.rotation.as_ref().unwrap().axes)
                {
                    assert_eq!(native.sample(time).to_bits(), edited.sample(time).to_bits());
                }
                assert_eq!(native.visible.sample(time), edited.visible.sample(time));
            }
        }
    }
}
