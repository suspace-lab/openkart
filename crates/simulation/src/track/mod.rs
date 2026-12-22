//! Track ABI 1: immutable route IDs, bounded actors/jobs and event state.
mod actor;
pub use actor::ActorRouteState;
mod geometry;
mod wire;
#[cfg(not(feature = "app-world"))]
use super::OwnerCell;
#[cfg(all(feature = "bevy-ecs", not(feature = "app-world")))]
use super::Rows;
use super::{cross, f, sub, v, V};
use geometry::Gate;
use std::{ops::DerefMut, sync::Arc};
pub(crate) use wire::SampledFrame;
use wire::{
    event as event_io, map as map_io, route as route_io, EventField, EventState, MapField,
    MapState, TrackIo, EFFECT_CAPACITY,
};
#[cfg(feature = "app-world")]
pub mod storage;
#[cfg(any(feature = "app-world", not(feature = "bevy-ecs")))]
type TrackRows<T> = Vec<T>;
#[cfg(all(feature = "bevy-ecs", not(feature = "app-world")))]
type TrackRows<T> = Rows<T>;
#[cfg(any(feature = "app-world", not(feature = "bevy-ecs")))]
trait DenseRows<T> {
    fn read(&self, id: usize) -> &T;
    fn write(&mut self, id: usize) -> &mut T;
}
#[cfg(any(feature = "app-world", not(feature = "bevy-ecs")))]
impl<T> DenseRows<T> for Vec<T> {
    fn read(&self, id: usize) -> &T {
        &self[id]
    }
    fn write(&mut self, id: usize) -> &mut T {
        &mut self[id]
    }
}
pub(crate) const ACTOR_CAPACITY: u32 = 128;
const ACTORS: usize = ACTOR_CAPACITY as usize;
const POINTS: usize = 256;
const JOBS: usize = 8;
const EVENT_TRIANGLE_WORDS: usize = 9;
const MAP_CONTACT_PHASE: usize = 2;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum MapItemKind {
    Generic = 0,
    Banana,
    WaterMine,
    Mine,
    ForceZone,
    HiddenMine,
}

impl MapItemKind {
    pub(crate) fn from_word(value: f64) -> Option<Self> {
        Some(match value {
            0. => Self::Generic,
            1. => Self::Banana,
            2. => Self::WaterMine,
            3. => Self::Mine,
            4. => Self::ForceZone,
            5. => Self::HiddenMine,
            _ => return None,
        })
    }
}
#[cfg(feature = "app-world")]
pub mod native;
#[cfg(any(feature = "app-world", not(feature = "bevy-ecs")))]
pub(crate) mod practice;
#[derive(Clone)]
struct Pending {
    previous: usize,
    next: usize,
    lap: f64,
    completed: f64,
    reverse: bool,
}
struct Job {
    #[cfg(feature = "app-world")]
    generation: u64,
    active: bool,
    owner: usize,
    original: ActorRouteState,
    pub(crate) positions: Vec<f64>,
    count: usize,
    segment: usize,
    section: usize,
    lap: f64,
    completed: f64,
    forward: bool,
    reverse: bool,
    iterations: usize,
    stage: u32,
    pending: Option<Pending>,
    visited: Vec<bool>,
}
impl Job {
    fn new(gates: usize) -> Self {
        Self {
            #[cfg(feature = "app-world")]
            generation: 0,
            active: false,
            owner: 0,
            original: ActorRouteState::default(),
            positions: vec![0.0; POINTS * 3],
            count: 0,
            segment: 1,
            section: 0,
            lap: 0.0,
            completed: 0.0,
            forward: false,
            reverse: false,
            iterations: 0,
            stage: 0,
            pending: None,
            visited: vec![false; gates],
        }
    }
}
struct MapItem {
    state: MapState,
    life: [f64; 32],
}
#[derive(Clone)]
struct Event {
    state: EventState,
    pub(crate) geometry: Vec<f64>,
    active: usize,
    output: [f64; EFFECT_CAPACITY],
}
#[derive(Clone, Default)]
pub(crate) struct Geometry {
    pub(crate) sections: Vec<f64>,
    pub(crate) frames: Vec<f64>,
    pub(crate) prefixes: Vec<f64>,
    pub(crate) gates: Vec<f64>,
    pub(crate) edges: Vec<u32>,
    pub(crate) prefix_ready: bool,
}

#[derive(Default)]
pub struct World {
    #[cfg(feature = "app-world")]
    pub(crate) epoch: u64,
    pub(crate) geometry: Arc<Geometry>,
    prefix_enabled: bool,
    pub(crate) positions: Vec<f64>,
    actors: TrackRows<ActorRouteState>,
    io: TrackIo,
    jobs: TrackRows<Job>,
    events: TrackRows<Event>,
    maps: TrackRows<MapItem>,
    configured: bool,
}
// Cold metadata checks shared by driving, scenario AI, observations and replay.
fn validate_surface_bindings(w: &World, surfaces: &[String]) -> Result<(), &'static str> {
    if !w.configured || w.geometry.sections.is_empty() {
        return Err("Native track bindings require configured geometry");
    }
    if surfaces.is_empty()
        || surfaces.len() > 4096
        || !surfaces[0].is_empty()
        || surfaces
            .iter()
            .enumerate()
            .any(|(i, s)| s.len() > 256 || surfaces[..i].contains(s))
    {
        return Err("Invalid native route surface bindings");
    }
    for section in w.geometry.sections() {
        let encoded = section.encoded_surface();
        if !encoded.is_finite()
            || encoded < 0.
            || encoded.fract() != 0.
            || encoded >= (surfaces.len() * 2) as f64
        {
            return Err("Native route surface ID is outside the binding table");
        }
        if (encoded as usize & 1 != 0) != surfaces[encoded as usize / 2].contains("rail") {
            return Err("Native route rail bit disagrees with surface binding");
        }
    }
    Ok(())
}
fn validate_section_surface_bindings(w: &World, sections: &[String]) -> Result<(), &'static str> {
    if sections.len() != w.geometry.section_count() {
        return Err("Native section surface bindings do not cover uploaded sections");
    }
    let mut surfaces = vec![String::new()];
    for tag in sections {
        if !surfaces.contains(tag) {
            surfaces.push(tag.clone());
        }
    }
    validate_surface_bindings(w, &surfaces)?;
    for (section, tag) in w.geometry.sections().zip(sections) {
        if &surfaces[section.encoded_surface() as usize / 2] != tag {
            return Err("Native section surface bindings disagree with uploaded IDs");
        }
    }
    Ok(())
}
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
static WORLD: storage::Primary = storage::Primary;
#[cfg(not(feature = "app-world"))]
thread_local! {static WORLD:OwnerCell<World>=OwnerCell::new(World::default());}
#[cfg(not(feature = "app-world"))]
thread_local! {static CAPS:std::cell::RefCell<[u32;512]>=const{std::cell::RefCell::new([0;512])};}
#[cfg(feature = "app-world")]
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
fn with_caps<R>(run: impl FnOnce(&mut [u32; 512]) -> R) -> R {
    storage::with_capacities(run)
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn track_abi_version() -> u32 {
    super::prepare_ecs_domains();
    1
}
#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn track_event_capacities_ptr() -> usize {
    CAPS.with(|c| c.borrow().as_ptr() as usize)
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn track_configure(
    sections: u32,
    frames: u32,
    gates: u32,
    edges: u32,
    events: u32,
    maps: u32,
) -> i32 {
    #[cfg(not(feature = "app-world"))]
    let counts = CAPS.with(|c| *c.borrow());
    #[cfg(feature = "app-world")]
    let counts = with_caps(|caps| *caps);
    WORLD.with(|cell| {
        cell.borrow_mut()
            .configure([sections, frames, gates, edges, events, maps], &counts)
    })
}

impl World {
    fn configure(&mut self, counts: [u32; 6], capacities: &[u32; 512]) -> i32 {
        let [sections, frames, gates, edges, events, maps] = counts;
        if sections == 0
            || sections > 4096
            || frames > 65536
            || gates > 32768
            || edges > 65536
            || events > 512
            || maps > 512
        {
            return -1;
        }
        let counts = &capacities[..events as usize];
        if self.configured
            || counts.iter().any(|n| *n > 32768)
            || counts.iter().map(|n| *n as u64).sum::<u64>() > 131072
        {
            return -1;
        }
        let geometry = Arc::new(Geometry {
            sections: vec![0.0; sections as usize * geometry::SECTION_WORDS],
            frames: vec![0.0; frames as usize * geometry::FRAME_WORDS],
            prefixes: vec![0.0; frames as usize],
            gates: vec![0.0; gates as usize * geometry::GATE_WORDS],
            edges: vec![0; edges as usize * geometry::EDGE_WORDS],
            prefix_ready: false,
        });
        #[cfg(feature = "app-world")]
        let epoch = self
            .epoch
            .checked_add(1)
            .expect("Track generation exhausted");
        *self = Self::with_geometry(geometry, counts, maps);
        #[cfg(feature = "app-world")]
        {
            self.epoch = epoch;
        }
        0
    }

    pub(crate) fn with_geometry(geometry: Arc<Geometry>, counts: &[u32], maps: u32) -> Self {
        let gates = geometry.gate_count();
        Self {
            #[cfg(feature = "app-world")]
            epoch: 0,
            prefix_enabled: geometry.prefix_ready,
            geometry,
            positions: vec![0.0; POINTS * 3],
            actors: (0..ACTORS).map(|_| ActorRouteState::default()).collect(),
            io: TrackIo::configured(),
            jobs: (0..JOBS).map(|_| Job::new(gates as usize)).collect(),
            events: counts
                .iter()
                .map(|count| Event {
                    state: EventState::armed(),
                    geometry: vec![0.0; *count as usize * EVENT_TRIANGLE_WORDS],
                    active: 0,
                    output: [0.0; EFFECT_CAPACITY],
                })
                .collect(),
            maps: (0..maps)
                .map(|_| MapItem {
                    state: MapState::ready(),
                    life: [0.0; 32],
                })
                .collect(),
            configured: true,
        }
    }
}
#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn track_ptr(kind: u32, id: u32) -> usize {
    WORLD.with(|c| {
        let w = c.borrow();
        match kind {
            0 => w.geometry.sections.as_ptr() as usize,
            1 => w.geometry.frames.as_ptr() as usize,
            2 => w.geometry.gates.as_ptr() as usize,
            3 => w.geometry.edges.as_ptr() as usize,
            4 => w.positions.as_ptr() as usize,
            5 => w.io.words().as_ptr() as usize,
            6 => w.actors.get(id as usize).map_or(0, |a| a.as_ptr() as usize),
            7 => w
                .events
                .get(id as usize)
                .map_or(0, |e| e.state.words().as_ptr() as usize),
            8 => w
                .events
                .get(id as usize)
                .map_or(0, |e| e.geometry.as_ptr() as usize),
            9 => w
                .events
                .get(id as usize)
                .map_or(0, |e| e.output.as_ptr() as usize),
            10 => w
                .maps
                .get(id as usize)
                .map_or(0, |m| m.state.words().as_ptr() as usize),
            11 => w
                .maps
                .get(id as usize)
                .map_or(0, |m| m.life.as_ptr() as usize),
            _ => 0,
        }
    })
}
// Preserve the distinct route XZY/sign and event XYZ reduction and rounding
// orders, including zero and NaN. Alternative f32, SIMD or fused paths must
// keep gate and tie behavior, callbacks and cumulative replay identical.
fn add(a: V, b: V) -> V {
    [f(a[0] + b[0]), f(a[1] + b[1]), f(a[2] + b[2])]
}
fn scale(a: V, s: f64) -> V {
    [f(a[0] * s), f(a[1] * s), f(a[2] * s)]
}
fn dot(a: V, b: V) -> f64 {
    f(f(f(a[0] * b[0]) + f(a[1] * b[1])) + f(a[2] * b[2]))
}
fn rdot(a: V, b: V) -> f64 {
    f(f(f(a[0] * b[0]) + f(f(-a[2]) * f(-b[2]))) + f(a[1] * b[1]))
}
fn rlength(a: V) -> f64 {
    f(f(f(f(a[0] * a[0]) + f(a[2] * a[2])) + f(a[1] * a[1])).sqrt())
}
fn unit(a: V) -> V {
    let n = rlength(a);
    if n == 0.0 {
        [1.0, 1.0, -1.0]
    } else {
        [f(a[0] / n), f(a[1] / n), f(-f(f(-a[2]) / n))]
    }
}
fn rcross(a: V, b: V) -> V {
    let c = cross([a[0], f(-a[2]), a[1]], [b[0], f(-b[2]), b[1]]);
    [c[0], c[2], f(-c[1])]
}
fn triangle(t: &[f64], origin: V, direction: V) -> Option<f64> {
    let e1 = sub(v(t, 3), v(t, 0));
    let e2 = sub(v(t, 6), v(t, 0));
    let p = rcross(direction, e2);
    let det = rdot(e1, p);
    if det > -f(0.0001) && det < 0.0001 {
        return None;
    }
    let inv = f(1.0 / det);
    let relative = sub(origin, v(t, 0));
    let u = f(rdot(relative, p) * inv);
    if u < 0.0 || u > 1.0 {
        return None;
    }
    let q = rcross(relative, e1);
    let b = f(rdot(direction, q) * inv);
    if b < 0.0 || f(u + b) > 1.0 {
        return None;
    }
    let fraction = f(rdot(e2, q) * inv);
    (fraction >= 0.0 && fraction <= 1.0).then_some(fraction)
}
fn crossing(g: Gate<'_>, from: V, to: V) -> i32 {
    gate_hit(g, from, to).map_or(0, |(direction, _)| direction)
}
fn gate_hit(g: Gate<'_>, from: V, to: V) -> Option<(i32, f64)> {
    let direction = sub(to, from);
    let [first, second] = g.triangles();
    let fraction =
        triangle(first, from, direction).or_else(|| triangle(second, from, direction))?;
    Some((
        if rdot(direction, g.forward()) >= 0.0 {
            1
        } else {
            -1
        },
        fraction,
    ))
}
fn project(w: &World, section: usize, position: V) -> f64 {
    let s = w.geometry.section(section);
    let start = s.frame_start();
    let count = s.frame_count();
    if count == 0 {
        return 0.0;
    }
    let frame = |i: usize| w.geometry.frame(start + i);
    let mut end = 0;
    while end < count && !(rdot(sub(position, frame(end).position()), frame(end).forward()) < 0.0) {
        end += 1;
    }
    if end == 0 {
        return 0.0;
    }
    let mut distance = 0.0;
    let mut index = 0;
    // Prefixes cache this same ordered f32 fold, never a reassociated sum.
    // The uncached path remains available for independent optimization A/B.
    if w.prefix_enabled {
        index = end - 1;
        distance = w.geometry.prefixes[start + index];
    } else {
        while index + 1 < end {
            distance = f(distance
                + f(rlength(sub(
                    frame(index + 1).position(),
                    frame(index).position(),
                ))));
            index += 1;
        }
    }
    let mut local;
    if end == count {
        local = rdot(
            sub(position, frame(index).position()),
            frame(index).forward(),
        );
    } else {
        let edge = sub(frame(end).position(), frame(index).position());
        if rlength(edge) > f(0.10000000149011612) {
            local = rdot(sub(position, frame(index).position()), unit(edge));
            if local < 0.0 {
                local = 0.0;
            }
        } else {
            local = rdot(
                sub(position, frame(index).position()),
                frame(index).forward(),
            );
        }
    }
    distance = f(distance + f(local));
    if distance > s.length() {
        s.length()
    } else {
        distance
    }
}
fn nearest(w: &World, position: V) -> Option<usize> {
    let mut selected = None;
    let mut best = 999999.0;
    for (section, s) in w.geometry.sections().enumerate() {
        let start = s.frame_start();
        let count = s.frame_count();
        for index in 0..count.saturating_sub(1) {
            let a = w.geometry.frame(start + index);
            let b = w.geometry.frame(start + index + 1);
            let edge = sub(a.position(), b.position());
            let relative = sub(position, b.position());
            let projection = dot(edge, relative);
            let (distance, up, offset, endpoint) = if projection < 0.0 {
                (dot(relative, relative), b.up(), relative, true)
            } else {
                let from = sub(position, a.position());
                if dot(scale(edge, -1.0), from) < 0.0 {
                    (dot(from, from), a.up(), from, true)
                } else {
                    let weight = projection / dot(edge, edge);
                    let point = add(b.position(), scale(edge, weight));
                    let offset = sub(position, point);
                    (dot(offset, offset), b.up(), offset, false)
                }
            };
            if distance < best
                && dot(up, add(offset, scale(up, f(0.20000000298023224)))) > -f(0.10000000149011612)
            {
                best = distance;
                selected = if endpoint { None } else { Some(section) };
            }
        }
    }
    selected
}
fn sample(w: &mut World, owner: usize) -> i32 {
    let section = w.actors.read(owner).section();
    let local = w.actors.read(owner).local_distance();
    let distance = w.io[route_io::SAMPLE_DISTANCE];
    let branch = w.io[route_io::SAMPLE_BRANCH] as u32;
    sample_from(w, section, local, distance, branch)
}
fn seed_actor(w: &mut World, id: usize, position: V) {
    let sec = w.io[route_io::START_SECTION] as usize;
    let local = project(w, sec, position);
    let completed = -w.geometry.section(sec).length();
    let mut state = ActorRouteState::default();
    state.set_progress(sec, 0., local, completed, f(completed + local));
    *w.actors.write(id) = state;
}
fn relocate_actor(w: &mut World, id: usize) -> i32 {
    let current = w.actors.read(id).section();
    let maze = (w.io[route_io::RULE_FLAGS] as u32 & 2) != 0 && w.actors.write(id).lap() == 0.;
    let sec = if maze {
        w.io[route_io::FINISH_SECTION] as usize
    } else {
        current
    };
    let s = w.geometry.section(sec);
    if s.raw_frame_count() == 0. {
        return -5;
    }
    let frame = w.geometry.frame(s.frame_start());
    let p = add(
        frame.position(),
        scale(
            frame.forward(),
            f(if maze { -0.1 } else { 0.10000000149011612 }),
        ),
    );
    w.io.write_pose(p, frame);
    0
}
fn sample_from(
    w: &mut World,
    mut section: usize,
    mut local: f64,
    distance: f64,
    branch: u32,
) -> i32 {
    let mut remaining = f(super::kart::max(0.0, distance));
    // Only a run of non-progressing edges can cycle. Ordinary lookahead
    // never needs a visited set, even when it crosses several sections.
    let mut visited = None;
    while remaining > 0.0 {
        let s = w.geometry.section(section);
        if f(local + remaining) <= s.length() {
            break;
        }
        let next = f(remaining - f(s.length() - local));
        if next < remaining {
            visited = None;
        } else {
            let words = visited.get_or_insert_with(|| [0u64; 4096 / 64]);
            let bit = 1u64 << (section % 64);
            let word = &mut words[section / 64];
            if *word & bit != 0 {
                return -3;
            }
            *word |= bit;
        }
        remaining = next;
        let count = s.outgoing_count();
        if count == 0 {
            return -4;
        }
        let edge = s.outgoing_start() + (branch as usize % count);
        section = w.geometry.edge(edge).destination();
        local = 0.0;
    }
    local = f(local + remaining);
    w.io[route_io::SAMPLED_SECTION] = section as f64;
    w.io[route_io::SAMPLE_FOUND] = 0.0;
    let s = w.geometry.section(section);
    let start = s.frame_start();
    let count = s.frame_count();
    let mut distance = 0.0;
    for i in 0..count.saturating_sub(1) {
        let a = w.geometry.frame(start + i);
        let b = w.geometry.frame(start + i + 1);
        let length = rlength(sub(b.position(), a.position()));
        let end = f(distance + length);
        if local >= distance && local <= end {
            let weight = f(f(local - distance) / length);
            for (axis, (from, to)) in a.axes().into_iter().zip(b.axes()).enumerate() {
                let value = add(from, scale(sub(to, from), weight));
                w.io.set_sample_axis(axis, value);
            }
            w.io[route_io::SAMPLE_FOUND] = 1.0;
            return 0;
        }
        distance = end;
    }
    0
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn track_query(operation: u32, owner: u32) -> i32 {
    WORLD.with(|cell| track_query_state(&mut cell.borrow_mut(), operation, owner))
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn track_route_begin(owner: u32, count: u32) -> i32 {
    WORLD.with(|c| route_begin(&mut c.borrow_mut(), owner, count))
}
pub(crate) fn route_begin(w: &mut World, owner: u32, count: u32) -> i32 {
    let owner = owner as usize;
    let count = count as usize;
    if !w.configured || owner >= ACTORS || count == 0 || count > POINTS {
        return -1;
    }
    let Some(id) = w.jobs.iter().position(|j| !j.active) else {
        return -2;
    };
    let state = *w.actors.read(owner);
    let World {
        positions, jobs, ..
    } = &mut *w;
    let mut job_guard = jobs.write(id);
    let j = job_guard.deref_mut();
    #[cfg(feature = "app-world")]
    {
        j.generation = j
            .generation
            .checked_add(1)
            .expect("Track job generation exhausted");
    }
    j.active = true;
    j.owner = owner;
    j.original = state;
    j.count = count;
    j.segment = 1;
    j.section = state.section();
    j.lap = state.lap();
    j.completed = state.completed_distance();
    j.forward = false;
    j.reverse = false;
    j.iterations = 0;
    j.stage = 0;
    j.pending = None;
    j.visited.fill(false);
    j.positions[..count * 3].copy_from_slice(&positions[..count * 3]);
    id as i32
}

pub(crate) fn route_step(w: &mut World, id: usize) -> i32 {
    route_step_with(w, id, |_, _, _, _| {})
}

// The same traversal drives both the route state and the optional timing tap.
// A lookahead transition may repair section progress but has no physical hit
// on the skipped gate. Never borrow a neighbouring triangle's fraction.
fn route_step_with(w: &mut World, id: usize, mut accepted: impl FnMut(u32, f64, u32, bool)) -> i32 {
    if id >= w.jobs.len() || !w.jobs.read(id).active {
        return -1;
    }
    loop {
        if w.jobs.read(id).segment >= w.jobs.read(id).count {
            {
                let j = w.jobs.read(id);
                let p = v(&j.positions, (j.count - 1) * 3);
                let local = project(w, j.section, p);
                let mut state = j.original;
                state.set_progress(j.section, j.lap, local, j.completed, f(j.completed + local));
                let owner = j.owner;
                *w.actors.write(owner) = state;
            }
            w.jobs.write(id).active = false;
            return 0;
        }
        if w.jobs.read(id).stage != 0 {
            let pending = w.jobs.read(id).pending.as_ref().unwrap().clone();
            if w.jobs.write(id).stage == 1 {
                let mut job_guard = w.jobs.write(id);
                let j = job_guard.deref_mut();
                let mut state = j.original;
                state.set_progress(
                    pending.next,
                    pending.lap,
                    0.,
                    pending.completed,
                    pending.completed,
                );
                *w.actors.write(j.owner) = state;
                j.stage = 2;
                let a = w.geometry.section(pending.previous).encoded_surface();
                let b = w.geometry.section(pending.next).encoded_surface();
                if a != b && b != 0.0 {
                    w.io[route_io::TRANSITION_SECTION] = pending.next as f64;
                    w.io[route_io::TRANSITION_DIRECTION] = if pending.reverse { -1.0 } else { 1.0 };
                    return 2;
                }
            }
            let mut job_guard = w.jobs.write(id);
            let j = job_guard.deref_mut();
            j.stage = 0;
            j.pending = None;
            if pending.previous == pending.next {
                j.segment += 1;
                j.reverse = false;
                j.forward = false;
                j.iterations = 0;
                j.visited.fill(false);
                continue;
            }
            let iterations = j.iterations;
            j.iterations += 1;
            if iterations > w.geometry.section_count() * 2 {
                return if pending.reverse { -7 } else { -6 };
            }
            continue;
        }
        let (reverse, selected) = {
            let j = w.jobs.read(id);
            let s = w.geometry.section(j.section);
            let from = v(&j.positions, (j.segment - 1) * 3);
            let to = v(&j.positions, j.segment * 3);
            let reverse = j.reverse;
            let edges = if reverse { s.incoming() } else { s.outgoing() };
            let mut selected = None;
            for edge in edges {
                let next = w.geometry.edge(edge).destination();
                let gate = w.geometry.edge(edge).gate();
                // One displacement consumes each gate once, in either direction.
                // Maze (2) and strict content gates (4) both disable forward lookahead.
                if j.visited[gate] {
                    continue;
                }
                let direct = gate_hit(w.geometry.gate(gate), from, to)
                    .filter(|(direction, _)| (*direction < 0) == reverse)
                    .map(|(_, fraction)| fraction);
                let mut hit = direct.is_some();
                if !hit && !reverse && (w.io[route_io::RULE_FLAGS] as u32 & (2 | 4)) == 0 {
                    let n = w.geometry.section(next);
                    for other in n.encoded_outgoing() {
                        let other = w.geometry.edge(other).gate();
                        if !j.visited[other] && crossing(w.geometry.gate(other), from, to) > 0 {
                            hit = true;
                            break;
                        }
                    }
                }
                if hit {
                    selected = Some((next, gate, direct));
                    break;
                }
            }
            (reverse, selected)
        };
        let Some((next, gate, direct)) = selected else {
            let mut job_guard = w.jobs.write(id);
            let j = job_guard.deref_mut();
            if !reverse && !j.forward {
                j.reverse = true;
                continue;
            }
            j.segment += 1;
            j.reverse = false;
            j.forward = false;
            j.iterations = 0;
            j.visited.fill(false);
            continue;
        };
        let mut job_guard = w.jobs.write(id);
        let j = job_guard.deref_mut();
        let previous = j.section;
        let lap = if reverse {
            if previous == w.io[route_io::FINISH_SECTION] as usize {
                super::kart::max(0.0, j.lap - 1.0)
            } else {
                j.lap
            }
        } else if next == w.io[route_io::FINISH_SECTION] as usize
            || w.geometry.gate(gate).lap_trigger() != 0.0
                && w.io[route_io::ENABLE_FINAL_GATE] != 0.0
                && j.original.lap() == w.io[route_io::LAP_TARGET]
        {
            j.lap + 1.0
        } else {
            j.lap
        };
        let completed = if reverse {
            f(j.completed - w.geometry.section(next).length())
        } else {
            f(j.completed + w.geometry.section(previous).length())
        };
        if let Some(fraction) = direct.filter(|_| !reverse) {
            let target = w.io[route_io::LAP_TARGET];
            accepted(
                gate as u32,
                fraction,
                lap as u32,
                j.lap <= target && lap > target,
            );
        }
        j.section = next;
        j.lap = lap;
        j.completed = completed;
        j.visited[gate] = true;
        if !reverse {
            j.forward = true;
        }
        j.pending = Some(Pending {
            previous,
            next,
            lap,
            completed,
            reverse,
        });
        j.stage = 1;
        let a = w.geometry.section(previous).encoded_surface();
        let b = w.geometry.section(next).encoded_surface();
        if a != b && a != 0.0 {
            w.io[route_io::TRANSITION_SECTION] = previous as f64;
            w.io[route_io::TRANSITION_DIRECTION] = if reverse { -1.0 } else { 1.0 };
            return 1;
        }
    }
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn track_route_step(id: u32) -> i32 {
    WORLD.with(|c| route_step(&mut c.borrow_mut(), id as usize))
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn track_route_cancel(id: u32) {
    WORLD.with(|c| route_cancel(&mut c.borrow_mut(), id));
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn track_dispose() {
    WORLD.with(|c| {
        let mut w = c.borrow_mut();
        w.dispose();
    });
}

fn route_cancel(world: &mut World, id: u32) {
    if let Some(mut job_guard) = world.jobs.get_mut(id as usize) {
        let job = job_guard.deref_mut();
        job.active = false;
        job.pending = None;
    }
}

impl World {
    pub(crate) fn dispose(&mut self) {
        #[cfg(feature = "app-world")]
        let epoch = self
            .epoch
            .checked_add(1)
            .expect("Track generation exhausted");
        *self = Self::default();
        #[cfg(feature = "app-world")]
        {
            self.epoch = epoch;
        }
    }
}

fn emin(values: [f64; 3]) -> f64 {
    super::kart::min(super::kart::min(values[0], values[1]), values[2])
}
fn emax(values: [f64; 3]) -> f64 {
    super::kart::max(super::kart::max(values[0], values[1]), values[2])
}
fn event_overlap(t: &[f64], q: &TrackIo) -> bool {
    let mut points = [[0.0; 3]; 3];
    for i in 0..3 {
        let relative = sub(v(t, i * 3), q.box_center());
        for axis in 0..3 {
            points[i][axis] = dot(relative, q.box_axis(axis));
        }
    }
    let edges = [
        sub(points[1], points[0]),
        sub(points[2], points[1]),
        sub(points[0], points[2]),
    ];
    let half = q.box_half_extent();
    for edge in edges {
        for axis in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
            let a = cross(edge, axis);
            let p = [dot(points[0], a), dot(points[1], a), dot(points[2], a)];
            let radius =
                f(f(half[0] * a[0].abs()) + f(f(half[1] * a[1].abs()) + f(half[2] * a[2].abs())));
            if emin(p) > radius || -radius > emax(p) {
                return false;
            }
        }
    }
    for axis in 0..3 {
        let p = [points[0][axis], points[1][axis], points[2][axis]];
        if emin(p) > half[axis] || -half[axis] > emax(p) {
            return false;
        }
    }
    let n = cross(edges[0], sub(points[2], points[0]));
    let distance = f(-dot(n, points[0]));
    let minimum = [
        if n[0] >= 0.0 { -half[0] } else { half[0] },
        if n[1] >= 0.0 { -half[1] } else { half[1] },
        if n[2] >= 0.0 { -half[2] } else { half[2] },
    ];
    let maximum = [-minimum[0], -minimum[1], -minimum[2]];
    f(dot(n, minimum) + distance) <= 0.0 && f(dot(n, maximum) + distance) >= 0.0
}
fn event_consume(e: &mut Event, tick: u32, duration: u32) -> i32 {
    let count = e.state[EventField::EffectCount] as usize;
    if e.state
        .effect_times(count)
        .iter()
        .any(|start| tick.wrapping_sub(*start as u32) < duration)
    {
        return 0;
    }
    if count == EFFECT_CAPACITY {
        return -2;
    }
    e.state.set_effect_time(count, tick as f64);
    e.state[EventField::EffectCount] += 1.0;
    1
}
pub(crate) fn event_distance(a: V, b: V) -> f64 {
    let d = sub(a, b);
    f(f(d[0] * d[0]) + f(f(d[1] * d[1]) + f(d[2] * d[2])))
}
fn event_radius(radius: f64, margin: f64) -> f64 {
    let expanded = f(f(f(radius) * f(2.0)) + f(margin));
    f(expanded * expanded)
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn track_event(operation: u32, id: u32) -> i32 {
    WORLD.with(|cell| track_event_state(&mut cell.borrow_mut(), operation, id))
}

#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn track_event_geometry_count(id: u32, count: u32) -> i32 {
    WORLD.with(|cell| track_event_geometry_count_state(&mut cell.borrow_mut(), id, count))
}

fn event_unknown(e: &mut Event, tick: f64) -> i32 {
    if e.state[EventField::HasUnresolvedResidue] == 0.0 {
        e.state[EventField::HasUnresolvedResidue] = 1.0;
        e.state[EventField::UnresolvedResidueSince] = tick;
        return 1;
    }
    if super::kart::uint(tick - e.state[EventField::UnresolvedResidueSince]) <= 3000 {
        return 1;
    }
    e.state[EventField::HasRearmAnchor] = 1.0;
    e.state[EventField::RearmAnchor] = 0.0;
    e.state[EventField::HasUnresolvedResidue] = 0.0;
    3
}
fn event_rearm(e: &mut Event, tick: f64, anchor: f64) -> i32 {
    if anchor == 0.0 {
        if e.state[EventField::Armed] != 0.0 {
            return 0;
        }
        e.state[EventField::HasRearmAnchor] = 1.0;
        e.state[EventField::RearmAnchor] = tick;
        return 2;
    }
    if super::kart::uint(tick - anchor) <= 3000 {
        return 1;
    }
    let result = if e.state[EventField::Armed] != 0.0 {
        3
    } else {
        4
    };
    e.state[EventField::Armed] = 1.0;
    e.state[EventField::HasRearmAnchor] = 1.0;
    e.state[EventField::RearmAnchor] = 0.0;
    result
}

#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn track_map(op: u32, id: u32) -> i32 {
    WORLD.with(|cell| track_map_state(&mut cell.borrow_mut(), op, id))
}

#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn track_prepare_prefixes() -> i32 {
    WORLD.with(|cell| cell.borrow_mut().prepare_prefixes())
}

impl World {
    fn prepare_prefixes(&mut self) -> i32 {
        if !self.configured {
            return -1;
        }
        let status = Arc::make_mut(&mut self.geometry).prepare_prefixes();
        if status == 0 {
            self.prefix_enabled = true;
        }
        status
    }
}

impl Geometry {
    pub(crate) fn prepare_prefixes(&mut self) -> i32 {
        if self.prefix_ready {
            return -1;
        }
        for index in 0..self.section_count() {
            let section = self.section(index);
            let start = section.frame_start();
            let count = section.frame_count();
            if start + count > self.prefixes.len() {
                return -2;
            }
            let mut sum = 0.0;
            for i in 0..count {
                if i > 0 {
                    sum = f(sum
                        + f(rlength(sub(
                            self.frame(start + i).position(),
                            self.frame(start + i - 1).position(),
                        ))));
                }
                self.prefixes[start + i] = sum;
            }
        }
        self.prefix_ready = true;
        0
    }
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn track_prefix_mode(enabled: u32) -> i32 {
    WORLD.with(|cell| cell.borrow_mut().prefix_mode(enabled))
}

impl World {
    fn prefix_mode(&mut self, enabled: u32) -> i32 {
        if !self.geometry.prefix_ready || enabled > 1 {
            return -1;
        }
        self.prefix_enabled = enabled != 0;
        0
    }
}

#[cfg(feature = "app-world")]
pub(crate) fn command_in_world(world: &mut bevy_ecs::world::World, op: u32, args: &[f64]) -> i32 {
    let word = |at: usize| args[at] as u32;
    let counts = (op == 51).then(|| {
        world
            .get_resource_or_insert_with(storage::Capacities::default)
            .0
    });
    storage::with_phase_in(world, |phase| {
        let track = &mut *phase.state;
        Ok(match op {
            51 => track.configure(std::array::from_fn(word), counts.as_ref().unwrap()),
            52 => {
                track.dispose();
                0
            }
            53 => track_event_state(track, word(0), word(1)),
            54 => track_event_geometry_count_state(track, word(0), word(1)),
            55 => track_map_state(track, word(0), word(1)),
            56 => track.prefix_mode(word(0)),
            57 => track.prepare_prefixes(),
            58 => track_query_state(track, word(0), word(1)),
            59 => route_begin(track, word(0), word(1)),
            60 => {
                route_cancel(track, word(0));
                0
            }
            61 => route_step(track, word(0) as usize),
            _ => unreachable!(),
        })
    })
    .unwrap_or(-1)
}

// Internal simulation consumers use the same configured actor/query protocol.
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(super) fn simulation_query(
    operation: u32,
    actor: u32,
    input: &[f64],
) -> Result<[f64; 23], i32> {
    WORLD.with(|cell| cell.borrow_mut().simulation_query(operation, actor, input))
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(super) fn simulation_rail(section: usize) -> bool {
    WORLD.with(|cell| cell.borrow().simulation_rail(section))
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(super) fn simulation_event(
    id: u32,
    box_values: &[f64],
    time: f64,
    duration: f64,
    present: f64,
) -> i32 {
    WORLD.with(|cell| {
        cell.borrow_mut()
            .simulation_event(id, box_values, time, duration, present)
    })
}
impl World {
    pub(crate) fn simulation_query(
        &mut self,
        operation: u32,
        owner: u32,
        input: &[f64],
    ) -> Result<[f64; 23], i32> {
        self.io.write_input_prefix(input);
        let code = track_query_state(self, operation, owner);
        if code < 0 {
            return Err(code);
        }
        Ok(self.io.query_reply(code))
    }

    pub(crate) fn simulation_rail(&self, section: usize) -> bool {
        self.geometry.section(section).encoded_surface() as u32 & 1 != 0
    }

    pub(crate) fn simulation_event(
        &mut self,
        id: u32,
        values: &[f64],
        time: f64,
        duration: f64,
        present: f64,
    ) -> i32 {
        self.io.write_event_box(values);
        self.io[event_io::CONTACT_TICK] = time;
        self.io[event_io::CONTACT_EFFECT_DURATION] = duration;
        self.io[event_io::HAS_CONTACT_EFFECT] = present;
        track_event_state(self, 6, id)
    }
}

#[cfg(any(feature = "app-world", not(feature = "bevy-ecs")))]
impl World {
    pub(crate) fn with_direction_frames<R>(
        &self,
        actor: usize,
        read: impl FnOnce(&[(V, V)]) -> R,
    ) -> Result<R, &'static str> {
        let section = self.actors.read(actor).section();
        let geometry = &self.geometry;
        let section = geometry.get_section(section).ok_or("Stale route section")?;
        let outgoing = section.outgoing();
        let incoming = section.incoming();
        let count = outgoing.len() * incoming.len();
        let mut frames = Vec::new();
        for out in outgoing {
            let next = geometry.section(geometry.edge(out).destination());
            for inc in incoming.clone() {
                let previous = geometry.section(geometry.edge(inc).destination());
                if next.raw_frame_count() == 0. || previous.raw_frame_count() == 0. {
                    return Err("AI course direction lacks authored frames");
                }
                let pair = (
                    geometry.frame(next.frame_start()).position(),
                    geometry
                        .frame(previous.frame_start() + previous.frame_count() - 1)
                        .position(),
                );
                // Most sections have exactly one entry and one exit. Branches
                // still validate every authored pair before the reader runs.
                if count == 1 {
                    return Ok(read(&[pair]));
                }
                frames.push(pair);
            }
        }
        Ok(read(&frames))
    }

    pub(crate) fn configure_course(&mut self, start: u32, finish: u32, laps: u32, position: V) {
        self.io[route_io::FINISH_SECTION] = finish as f64;
        self.io[route_io::START_SECTION] = start as f64;
        self.io[route_io::LAP_TARGET] = laps as f64;
        self.io[route_io::ENABLE_FINAL_GATE] = 1.;
        seed_actor(self, 0, position);
    }

    #[cfg(test)]
    pub(crate) fn test_io_words(&self) -> &[f64] {
        self.io.words()
    }

    #[cfg(test)]
    pub(crate) fn test_install_legacy(&self) {
        WORLD.with(|root| {
            let mut live = root.borrow_mut();
            *live = World::with_geometry(self.geometry.clone(), &[], 0);
            live.io.words_mut().copy_from_slice(self.io.words());
            *live.actors.write(0) = self.actor_progress(0);
        });
    }

    pub(crate) fn actor_progress(&self, actor: usize) -> ActorRouteState {
        *self.actors.read(actor)
    }

    pub(crate) fn advance_owned(&mut self, previous: V, current: V) -> Result<(), &'static str> {
        self.positions[..3].copy_from_slice(&previous);
        self.positions[3..6].copy_from_slice(&current);
        let slot = route_begin(self, 0, 2);
        if slot < 0 {
            return Err("Owned route admission rejected");
        }
        loop {
            match route_step(self, slot as usize) {
                0 => return Ok(()),
                1 | 2 => {}
                _ => {
                    self.jobs.write(slot as usize).active = false;
                    return Err("Owned route transition rejected");
                }
            }
        }
    }
}

#[cfg(all(test, any(feature = "app-world", not(feature = "bevy-ecs"))))]
pub(crate) fn test_legacy_segment(previous: V, current: V) {
    WORLD.with(|owner| owner.borrow_mut().advance_owned(previous, current).unwrap());
}

#[cfg(all(test, any(feature = "app-world", not(feature = "bevy-ecs"))))]
pub(crate) fn test_append_legacy_bits(out: &mut Vec<u64>) {
    WORLD.with(|owner| {
        let track = owner.borrow();
        out.extend(
            track
                .positions
                .iter()
                .chain(track.io.words())
                .chain(&track.actor_progress(0).into_wire())
                .map(|value| value.to_bits()),
        );
    });
}

#[cfg(feature = "bevy-ecs")]
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(super) fn prepare_ecs() {
    WORLD.with(|w| {
        drop(w.borrow());
    });
}
#[cfg(feature = "bevy-ecs")]
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(super) fn ecs_entities(kind: u32) -> u32 {
    #[cfg(feature = "app-world")]
    {
        return if kind == 0 {
            WORLD.with(|cell| cell.records())
        } else {
            0
        };
    }
    #[cfg(not(feature = "app-world"))]
    WORLD.with(|c| {
        let w = c.borrow();
        match kind {
            0 => c.records(),
            1 => w.actors.entities(),
            2 => w.jobs.entities(),
            3 => w.events.entities(),
            4 => w.maps.entities(),
            _ => 0,
        }
    })
}

#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_access_buffer<A: crate::app_runtime::BufferAccess>(
    domain: u32,
    kind: u32,
    id: u32,
    access: &A,
) -> crate::app_runtime::Result<A::Output> {
    if domain == 8 {
        return with_caps(|caps| access.access(caps));
    }
    WORLD.with(|cell| access_buffer_state(&mut cell.borrow_mut(), kind, id, access))
}

#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_caps_records() -> u32 {
    storage::capacities_records()
}

pub mod replay;

/// Viewing cameras query a local route sample without allocating or overwriting
/// a participant actor. Reuses the same nearest/project/sample owner and restores
/// shared query IO before returning; no simulation state advances.
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub fn camera_anchor(position: [f64; 3], distance: f64) -> Option<([f64; 3], [f64; 3])> {
    WORLD.with(|cell| camera_anchor_state(&mut cell.borrow_mut(), position, distance))
}
fn camera_anchor_state(
    mut w: &mut World,
    position: [f64; 3],
    distance: f64,
) -> Option<([f64; 3], [f64; 3])> {
    if !w.configured || position.iter().any(|n| !n.is_finite()) || !distance.is_finite() {
        return None;
    }
    let section = nearest(&w, position)?;
    let local = project(&w, section, position);
    let saved = w.io.clone();
    let code = sample_from(&mut w, section, local, distance, 0);
    let sampled = code == 0 && w.io[route_io::SAMPLE_FOUND] != 0.;
    let result = if sampled {
        Some((
            w.io.vector(route_io::SAMPLE_POSITION),
            w.io.vector(route_io::SAMPLE_FORWARD),
        ))
    } else {
        None
    };
    w.io.words_mut().copy_from_slice(saved.words());
    result
}

pub(crate) fn track_query_state(mut w: &mut World, operation: u32, owner: u32) -> i32 {
    let id = owner as usize;
    if !w.configured || id >= ACTORS {
        return -1;
    }
    let position = w.io.vector(route_io::POSITION);
    let section = w.io[route_io::SECTION_OR_GATE] as usize;
    match operation {
        0 => {
            if section >= w.geometry.section_count() {
                return -1;
            }
            w.io[route_io::PROJECTED_DISTANCE] = project(&w, section, position);
        }
        1 => return sample(&mut w, id),
        2 => w.io[route_io::NEAREST_SECTION] = nearest(&w, position).map_or(-1.0, |n| n as f64),
        3 => {
            let Some(next) = nearest(&w, position) else {
                return 1;
            };
            let local = project(&w, next, position);
            let distance = f(w.actors.read(id).completed_distance() + local);
            let mut state = w.actors.write(id);
            let state = state.deref_mut();
            state.set_section(next);
            state.set_local_progress(local, distance);
        }
        4 => {
            let sec = w.actors.read(id).section();
            let local = project(&w, sec, position);
            let distance = f(w.actors.read(id).completed_distance() + local);
            w.actors.write(id).set_local_progress(local, distance);
        }
        5 => {
            seed_actor(&mut w, id, position);
        }
        6 => {
            let result = relocate_actor(&mut w, id);
            if result != 0 {
                return result;
            }
        }
        7 => {
            let phase = w.io[route_io::RESET_PHASE];
            let start = w.io[route_io::RESET_START] as u32;
            let time = w.io[route_io::RESET_NOW] as u32;
            let mut next = phase;
            let mut anchor = start;
            let mut actions = [0.0; 4];
            let mut count = 0;
            if phase != 0.0 {
                if start == 0 {
                    anchor = time;
                } else if time < start || phase < 1.0 || phase > 3.0 {
                    next = 0.0;
                    anchor = 0;
                    actions[0] = 0.0;
                    actions[1] = 1.0;
                    count = 2;
                } else {
                    if next == 1.0 && time > start.wrapping_add(500) {
                        actions[count] = 2.0;
                        count += 1;
                        actions[count] = 1.0;
                        count += 1;
                        next = 2.0;
                    }
                    if next == 2.0 && time > start.wrapping_add(1000) {
                        actions[count] = 3.0;
                        count += 1;
                        next = 3.0;
                    }
                    if next != 1.0 && next != 2.0 && time > start.wrapping_add(2000) {
                        actions[count] = 0.0;
                        count += 1;
                        next = 0.0;
                        anchor = 0;
                    }
                }
            }
            w.io[route_io::NEXT_RESET_PHASE] = next;
            w.io[route_io::NEXT_RESET_START] = anchor as f64;
            w.io[route_io::RESET_ACTION_COUNT] = count as f64;
            w.io.write_reset_actions(actions);
        }
        8 => {
            if section >= w.geometry.section_count() {
                return -1;
            }
            let old = *w.actors.read(id);
            let rule = w.io[route_io::TRANSFER_LAP_RULE] as u32;
            let completed = if w.io[route_io::TRANSFER_DISTANCE_RULE] == 2.0 {
                if w.io[route_io::TRANSFER_COMPLETED_DISTANCE] != 0.0 {
                    0.0
                } else {
                    -w.geometry.section(section).length()
                }
            } else if w.io[route_io::TRANSFER_DISTANCE_RULE] != 0.0 {
                w.io[route_io::TRANSFER_COMPLETED_DISTANCE]
            } else {
                f(old.completed_distance() + w.geometry.section(old.section()).length())
            };
            let local = if w.io[route_io::TRANSFER_ZERO_LOCAL] != 0.0 {
                0.0
            } else {
                project(&w, section, w.io.vector(route_io::OTHER_POSITION))
            };
            let lap = if rule == 3 {
                1.0
            } else if (rule == 1 || rule == 2) && section == w.io[route_io::FINISH_SECTION] as usize
                || rule == 2
                    && w.io[route_io::TRANSFER_LAP_GATE] != 0.0
                    && w.io[route_io::ENABLE_FINAL_GATE] != 0.0
                    && old.lap() == w.io[route_io::LAP_TARGET]
            {
                old.lap() + 1.0
            } else {
                old.lap()
            };
            w.actors
                .write(id)
                .set_progress(section, lap, local, completed, f(completed + local));
            if w.io[route_io::TRANSFER_CLEAR_RESET] != 0.0 {
                w.actors.write(id).clear_reset_auxiliaries();
            }
        }
        9 => w.actors.write(id).clear_reset_auxiliaries(),
        10 => {
            if section >= w.geometry.section_count() {
                return -1;
            }
            let distance = f(w.actors.read(id).completed_distance());
            let mut state = w.actors.write(id);
            let state = state.deref_mut();
            state.set_section(section);
            state.set_local_progress(0., distance);
        }
        11 => {
            if section >= w.geometry.gate_count() {
                return -1;
            }
            w.io[route_io::CROSSED_GATE] = crossing(
                w.geometry.gate(section),
                position,
                w.io.vector(route_io::OTHER_POSITION),
            ) as f64;
        }
        12 => {
            w.io[route_io::NEXT_RESET_PHASE] = if w.io[route_io::RESET_PHASE] == 0.0 {
                1.0
            } else {
                w.io[route_io::RESET_PHASE]
            };
            w.io[route_io::NEXT_RESET_START] = if w.io[route_io::RESET_PHASE] == 0.0 {
                0.0
            } else {
                w.io[route_io::RESET_START]
            };
        }
        14 => {
            if section >= w.geometry.section_count() {
                w.io[route_io::SINGLE_EXIT_STATUS] = 1.0;
                return 0;
            }
            let s = w.geometry.section(section);
            if s.encoded_surface() != 0.0 {
                w.io[route_io::SINGLE_EXIT_STATUS] = 2.0;
                return 0;
            }
            if s.raw_outgoing_count() != 1.0 {
                w.io[route_io::SINGLE_EXIT_STATUS] = 3.0;
                return 0;
            }
            let next = w.geometry.edge(s.outgoing_start()).destination();
            if next == section {
                w.io[route_io::SINGLE_EXIT_STATUS] = 1.0;
                return 0;
            }
            let target = w.geometry.section(next);
            if target.encoded_surface() != 0.0 {
                w.io[route_io::SINGLE_EXIT_STATUS] = 2.0;
                return 0;
            }
            if target.raw_incoming_count() != 1.0
                || w.geometry.edge(target.incoming_start()).destination() != section
                || target.raw_outgoing_count() != 1.0
            {
                w.io[route_io::SINGLE_EXIT_STATUS] = 4.0;
                return 0;
            }
            w.io[route_io::SINGLE_EXIT_STATUS] = 0.0;
            w.io[route_io::SINGLE_EXIT_SECTION] = next as f64;
        }
        15 => {
            let a = *w.actors.read(id);
            let s = w.geometry.section(a.section());
            if s.encoded_surface() != 0.0
                || s.raw_outgoing_count() != 1.0
                || w.io[route_io::ENABLE_FINAL_GATE] == 0.0
                || a.lap() > w.io[route_io::LAP_TARGET]
            {
                return 1;
            }
            let edge = s.outgoing_start();
            let next = w.geometry.edge(edge).destination();
            let gate = w.geometry.edge(edge).gate();
            if (next == w.io[route_io::FINISH_SECTION] as usize
                || w.geometry.gate(gate).lap_trigger() != 0.0)
                && a.lap() >= w.io[route_io::LAP_TARGET]
            {
                return 1;
            }
        }
        16 => {
            let a = *w.actors.read(id);
            let s = w.geometry.section(a.section());
            let mut best =
                f(w.io[route_io::RAIL_CAPTURE_RADIUS] * w.io[route_io::RAIL_CAPTURE_RADIUS]);
            let mut selected = -1.0;
            for index in 0..s.outgoing_count() {
                let edge = s.outgoing_start() + index;
                let target = w.geometry.edge(edge).destination();
                let n = w.geometry.section(target);
                if n.encoded_surface() as u32 & 1 == 0 {
                    continue;
                }
                for i in 0..(n.frame_count()).saturating_sub(1) {
                    let from = w.geometry.frame(n.frame_start() + i).position();
                    let to = w.geometry.frame(n.frame_start() + i + 1).position();
                    let direction = sub(to, from);
                    let length = dot(direction, direction);
                    let weight = if length > 0.0 {
                        super::kart::max(
                            0.0,
                            super::kart::min(1.0, dot(sub(position, from), direction) / length),
                        )
                    } else {
                        0.0
                    };
                    let offset = sub(position, add(from, scale(direction, weight)));
                    let distance = dot(offset, offset);
                    if distance < best {
                        best = distance;
                        selected = index as f64;
                    }
                }
            }
            w.io[route_io::CAPTURED_RAIL_EXIT] = selected;
        }
        17 => {
            if section >= w.geometry.section_count()
                || w.geometry.section(section).raw_frame_count() == 0.0
            {
                return -5;
            }
            let frame = w.geometry.frame(w.geometry.section(section).frame_start());
            let offset = f(0.20000000298023224);
            let position = frame.position();
            let forward = frame.forward();
            let mut p = sub(position, scale(forward, offset));
            p[2] = f(-f(f(-position[2]) - f(f(-forward[2]) * offset)));
            w.io.write_pose(p, frame);
        }
        18 => {
            let old = *w.actors.read(id);
            let after = w.io[route_io::PATH_DESTINATION] as usize;
            let count = w.io[route_io::PATH_COUNT] as usize;
            if after >= w.geometry.section_count() || count == 0 || count > 2 {
                return -1;
            }
            let mut current = old.section();
            let mut completed = old.completed_distance();
            let mut lap = old.lap();
            for i in 0..count {
                let next = if i == 0 && count == 2 {
                    w.io[route_io::PATH_INTERMEDIATE] as usize
                } else {
                    after
                };
                let s = w.geometry.section(current);
                let mut final_gate = false;
                let mut found = false;
                for edge in s.encoded_outgoing() {
                    if w.geometry.edge(edge).destination() == next {
                        found = true;
                        final_gate =
                            w.geometry.gate(w.geometry.edge(edge).gate()).lap_trigger() != 0.0;
                        break;
                    }
                }
                if !found {
                    return -1;
                }
                completed = f(completed + s.length());
                if next == w.io[route_io::FINISH_SECTION] as usize
                    || final_gate
                        && w.io[route_io::ENABLE_FINAL_GATE] != 0.0
                        && lap == w.io[route_io::LAP_TARGET]
                {
                    lap += 1.0;
                }
                current = next;
            }
            let local = project(&w, after, w.io.vector(route_io::OTHER_POSITION));
            w.actors
                .write(id)
                .set_progress(after, lap, local, completed, f(completed + local));
        }
        _ => return -1,
    }
    0
}

fn track_event_state(w: &mut World, operation: u32, id: u32) -> i32 {
    let World { io, events, .. } = w;
    let Some(mut guard) = events.get_mut(id as usize) else {
        return -1;
    };
    let e = guard.deref_mut();
    let tick = super::kart::uint(io[event_io::TICK]);
    match operation {
        0 => {
            if io[event_io::SKIP_REARM] != 0.0 {
                5
            } else if e.state[EventField::HasRearmAnchor] == 0.0 {
                event_unknown(e, tick as f64)
            } else {
                event_rearm(e, tick as f64, e.state[EventField::RearmAnchor])
            }
        }
        1 => {
            if e.state[EventField::Armed] == 0.0 || e.state[EventField::HasRearmAnchor] == 0.0 {
                return 0;
            }
            e.state[EventField::Armed] = 0.0;
            1
        }
        2 => event_consume(e, tick, super::kart::uint(io[event_io::EFFECT_DURATION])),
        3 => {
            let count = e.state[EventField::EffectCount] as usize;
            let mut kept = 0;
            for i in 0..count {
                let start = e.state.effect_time(i);
                if tick <= super::kart::uint(start + io[event_io::EFFECT_DURATION]) {
                    e.state.set_effect_time(kept, start);
                    kept += 1;
                }
            }
            e.state[EventField::EffectCount] = kept as f64;
            (count - kept) as i32
        }
        4 => {
            let count = e.state[EventField::EffectCount] as usize;
            let mut kept = 0;
            for i in 0..count {
                let start = e.state.effect_time(i);
                if tick <= super::kart::uint(start + io[event_io::EFFECT_DURATION]) {
                    e.output[kept] = tick.wrapping_sub(start as u32) as f64;
                    kept += 1;
                }
            }
            kept as i32
        }
        5 => {
            if e.geometry
                .chunks_exact(EVENT_TRIANGLE_WORDS)
                .take(e.active)
                .any(|t| event_overlap(t, io))
            {
                1
            } else {
                0
            }
        }
        6 => {
            if e.state[EventField::HasRearmAnchor] == 0.0
                || !e
                    .geometry
                    .chunks_exact(EVENT_TRIANGLE_WORDS)
                    .take(e.active)
                    .any(|t| event_overlap(t, io))
                || e.state[EventField::Armed] == 0.0
            {
                return 0;
            }
            e.state[EventField::Armed] = 0.0;
            let consumed = if io[event_io::HAS_CONTACT_EFFECT] != 0.0 {
                event_consume(
                    e,
                    super::kart::uint(io[event_io::CONTACT_TICK]),
                    super::kart::uint(io[event_io::CONTACT_EFFECT_DURATION]),
                )
            } else {
                0
            };
            if consumed < 0 {
                return consumed;
            }
            1 | if consumed != 0 { 2 } else { 0 }
        }
        7 => {
            if io[event_io::HAS_CACHED_POSITION] == 0.0
                || tick.wrapping_sub(super::kart::uint(io[event_io::GEOMETRY_TICK])) >= 333
            {
                return 0;
            }
            if event_distance(
                io.vector(event_io::CENTER),
                io.vector(event_io::CACHED_POSITION),
            ) > event_radius(io[event_io::RADIUS], 10.0)
            {
                1
            } else {
                0
            }
        }
        8 => {
            if event_distance(
                io.vector(event_io::CENTER),
                io.vector(event_io::CACHED_POSITION),
            ) < event_radius(io[event_io::RADIUS], 0.0)
            {
                1
            } else {
                0
            }
        }
        11 => {
            let throttled = io[event_io::HAS_CACHED_POSITION] != 0.0
                && tick.wrapping_sub(super::kart::uint(io[event_io::GEOMETRY_TICK])) < 333
                && event_distance(
                    io.vector(event_io::CENTER),
                    io.vector(event_io::CACHED_POSITION),
                ) > event_radius(io[event_io::RADIUS], 10.0);
            if throttled {
                13
            } else if e.state[EventField::HasRearmAnchor] == 0.0 {
                event_unknown(e, tick as f64)
            } else {
                event_rearm(e, tick as f64, e.state[EventField::RearmAnchor])
            }
        }
        9 => event_unknown(e, io[event_io::TICK]),
        10 => event_rearm(e, io[event_io::TICK], io[event_io::REARM_ANCHOR]),
        _ => -1,
    }
}

fn track_event_geometry_count_state(w: &mut World, id: u32, count: u32) -> i32 {
    let Some(mut event_guard) = w.events.get_mut(id as usize) else {
        return -1;
    };
    let e = event_guard.deref_mut();
    if count as usize > e.geometry.len() / EVENT_TRIANGLE_WORDS {
        return -1;
    }
    e.active = count as usize;
    0
}

fn track_map_state(w: &mut World, op: u32, id: u32) -> i32 {
    let World { maps, io, .. } = w;
    let Some(mut guard) = maps.get_mut(id as usize) else {
        return -1;
    };
    let m = guard.deref_mut();
    let now = super::kart::uint(io[map_io::TICK]);
    let phase = m.state[MapField::Phase];
    let Some(kind) = MapItemKind::from_word(m.state[MapField::Kind]) else {
        return -1;
    };
    let water = kind == MapItemKind::WaterMine;
    let banana = kind == MapItemKind::Banana;
    let force_zone = kind == MapItemKind::ForceZone;
    match op {
        0 => {
            if m.state[MapField::ContactReserved] != 0.0 {
                return 0;
            }
            m.state[MapField::Tick] = now as f64;
            if m.state[MapField::HasPhaseStart] == 0.0 {
                m.state[MapField::HasPhaseStart] = 1.0;
                m.state[MapField::PhaseStart] = now as f64;
                return 2;
            }
            1
        }
        1 => {
            if phase < 0.0 || phase >= 32.0 || phase.trunc() != phase {
                return -1;
            }
            let life = m.life[phase as usize];
            let end = super::kart::uint(m.state[MapField::PhaseStart] + life);
            io[map_io::PHASE_END] = end as f64;
            if life > 0.0 && end <= m.state[MapField::Tick] as u32 {
                1
            } else {
                0
            }
        }
        2 => {
            if phase == 1.0 {
                m.state[MapField::HasPhaseStart] = 1.0;
                m.state[MapField::PhaseStart] = now as f64;
                0
            } else if water && phase == 2.0 {
                5
            // Mine profiles take the AfterBoost branch at the exact phase
            // deadline.
            } else if matches!(kind, MapItemKind::Mine | MapItemKind::HiddenMine) && phase == 2.0 {
                3
            } else if force_zone && phase == 2.0 {
                4
            } else {
                1
            }
        }
        3 => {
            if !water && phase == 2.0 {
                1
            } else {
                0
            }
        }
        4 => {
            m.state[MapField::Phase] = io[map_io::NEXT_PHASE];
            m.state[MapField::HasPhaseStart] = 1.0;
            m.state[MapField::PhaseStart] = now as f64;
            if io[map_io::NEXT_PHASE] == 1.0 {
                m.state[MapField::WaterContactRegistered] = 0.0;
            }
            0
        }
        5 => {
            if m.state[MapField::EffectActive] == 0.0 {
                return 0;
            }
            let end = super::kart::uint(
                m.state[MapField::EffectStart] + m.life[if water { 3 } else { MAP_CONTACT_PHASE }],
            );
            io[map_io::EFFECT_SAMPLE_TIME] = super::kart::min(io[map_io::TICK], end as f64);
            io[map_io::EFFECT_END] = end as f64;
            if end as f64 <= io[map_io::TICK] {
                2
            } else {
                1
            }
        }
        6 => {
            if m.state[MapField::ContactReserved] != 0.0 {
                return 0;
            }
            m.state[MapField::Tick] = now as f64;
            if water && phase == 2.0 {
                if m.state[MapField::WaterContactRegistered] == 0.0 {
                    1
                } else {
                    0
                }
            } else if phase == 1.0 {
                2 | if banana { 4 } else { 0 }
                    | if !water && !force_zone { 8 } else { 0 }
                    | if !water { 16 } else { 0 }
            } else {
                0
            }
        }
        7 => {
            m.state[MapField::WaterContactRegistered] = 1.0;
            0
        }
        8 => {
            if io[map_io::CAN_AFFECT] == 0.0 {
                if banana {
                    5
                } else if force_zone {
                    4
                } else {
                    7
                }
            } else {
                2
            }
        }
        9 => {
            m.state[MapField::EffectActive] = 1.0;
            m.state[MapField::EffectStart] = now as f64;
            0
        }
        10 => {
            if m.state[MapField::EffectActive] == 0.0 {
                return 0;
            }
            m.state[MapField::EffectActive] = 0.0;
            1
        }
        11 => {
            m.state[MapField::Tick] = now as f64;
            0
        }
        12 => {
            m.state[MapField::ContactReserved] = 0.0;
            m.state[MapField::WaterContactRegistered] = 0.0;
            0
        }
        13 => {
            if m.state[MapField::ContactReserved] != 0.0 {
                return 0;
            }
            m.state[MapField::ContactReserved] = 1.0;
            1
        }
        14 => {
            if m.state[MapField::ContactReserved] != 0.0 {
                return 0;
            }
            m.state[MapField::Tick] = now as f64;
            if m.state[MapField::HasPhaseStart] == 0.0 {
                m.state[MapField::HasPhaseStart] = 1.0;
                m.state[MapField::PhaseStart] = now as f64;
                return 2;
            }
            if phase < 0.0 || phase >= 32.0 || phase.trunc() != phase {
                return -1;
            }
            let life = m.life[phase as usize];
            let due = life > 0.0 && super::kart::uint(m.state[MapField::PhaseStart] + life) <= now;
            if !due && m.state[MapField::EffectActive] == 0.0 {
                3
            } else {
                1
            }
        }
        _ => -1,
    }
}

#[cfg(feature = "app-world")]
pub(crate) fn access_buffer_state<A: crate::app_runtime::BufferAccess>(
    w: &mut World,
    kind: u32,
    id: u32,
    access: &A,
) -> crate::app_runtime::Result<A::Output> {
    match kind {
        0 => access.shared(&mut w.geometry, |g| &g.sections, |g| &mut g.sections),
        1 => access.shared(&mut w.geometry, |g| &g.frames, |g| &mut g.frames),
        2 => access.shared(&mut w.geometry, |g| &g.gates, |g| &mut g.gates),
        3 => access.shared(&mut w.geometry, |g| &g.edges, |g| &mut g.edges),
        4 => access.access(&mut w.positions),
        5 => access.access(w.io.words_mut()),
        6 => access.access(
            w.actors
                .get_mut(id as usize)
                .ok_or("Stale route actor")?
                .words_mut(),
        ),
        7 => access.access(
            w.events
                .get_mut(id as usize)
                .ok_or("Stale event")?
                .state
                .words_mut(),
        ),
        8 => access.access(&mut w.events.get_mut(id as usize).ok_or("Stale event")?.geometry),
        9 => access.access(&mut w.events.get_mut(id as usize).ok_or("Stale event")?.output),
        10 => access.access(
            w.maps
                .get_mut(id as usize)
                .ok_or("Stale map item")?
                .state
                .words_mut(),
        ),
        11 => access.access(&mut w.maps.get_mut(id as usize).ok_or("Stale map item")?.life),
        _ => Err("Unknown track buffer"),
    }
}

#[test]
fn lookahead_detects_cycles_and_resets_after_progress() {
    let mut world = World::default();
    assert_eq!(world.configure([65, 0, 0, 2, 0, 0], &[0; 512]), 0);
    let geometry = Arc::make_mut(&mut world.geometry);
    // Sections zero and 64 share a bit index in different words.
    geometry.sections[4] = 1.;
    let start = 64 * geometry::SECTION_WORDS;
    geometry.sections[start + 3] = 1.;
    geometry.sections[start + 4] = 1.;
    geometry.edges[0] = 64;
    assert_eq!(sample_from(&mut world, 0, 0., 3., 0), -3);
    Arc::make_mut(&mut world.geometry).sections[start] = 1.;
    assert_eq!(sample_from(&mut world, 0, 0., 3., 0), 0);
    assert_eq!(world.io[route_io::SAMPLED_SECTION], 64.);
}

#[cfg(test)]
mod m1_gate {
    use super::*;
    fn course() -> World {
        let mut w = World::default();
        assert_eq!(w.configure([3, 0, 2, 4, 0, 0], &[0; 512]), 0);
        let g = Arc::make_mut(&mut w.geometry);
        g.sections.copy_from_slice(&[
            2., 0., 0., 0., 1., 0., 0., 0., 4., 0., 0., 1., 1., 2., 1., 0., 2., 0., 0., 0., 0., 3.,
            1., 0.,
        ]);
        g.edges.copy_from_slice(&[1, 0, 2, 1, 0, 0, 1, 1]);
        for (gate, z) in g.gates.chunks_mut(22).zip([2., 6.]) {
            gate.copy_from_slice(&[
                -2., -2., z, 2., -2., z, 2., 2., z, -2., -2., z, 2., 2., z, -2., 2., z, 0., 0., 1.,
                0.,
            ]);
        }
        w.io[route_io::FINISH_SECTION] = 2.;
        w.io[route_io::LAP_TARGET] = 1.;
        w.actors.write(0).set_progress(0, 1., 0., 0., 0.);
        w
    }
    fn step(w: &mut World, from: f64, to: f64) -> Vec<(u32, f64, u32, bool)> {
        w.positions[..6].copy_from_slice(&[0., 1., from, 0., 1., to]);
        let slot = route_begin(w, 0, 2);
        assert!(slot >= 0);
        let mut hits = vec![];
        assert_eq!(
            route_step_with(w, slot as usize, |g, f, l, finish| hits
                .push((g, f, l, finish))),
            0
        );
        hits
    }
    #[test]
    fn multiple_gates_and_reverse_use_the_accepted_direction() {
        let mut w = course();
        assert_eq!(
            step(&mut w, 0., 8.),
            [(0, 0.25, 1, false), (1, 0.75, 2, true)]
        );
        assert_eq!(w.actors.read(0).section(), 2);
        assert!(step(&mut w, 8., 0.).is_empty());
        assert_eq!(w.actors.read(0).section(), 0);
    }
    #[test]
    fn content_gate_requires_direct_crossings() {
        let mut w = course();
        w.io[route_io::RULE_FLAGS] = 4.;
        assert!(step(&mut w, 4., 8.).is_empty());
        assert_eq!(w.actors.read(0).section(), 0);
        assert_eq!(
            step(&mut w, 0., 8.),
            [(0, 0.25, 1, false), (1, 0.75, 2, true)]
        );
        assert!(step(&mut w, 8., 0.).is_empty());
        assert_eq!(w.actors.read(0).section(), 0);
    }
    #[test]
    fn a_shortcut_does_not_fabricate_a_skipped_gate_time() {
        let mut w = course();
        w.io[route_io::RULE_FLAGS] = 2.;
        assert!(step(&mut w, 4., 8.).is_empty());
        assert_eq!(w.actors.read(0).section(), 0);
        w.io[route_io::RULE_FLAGS] = 0.;
        // Ordinary lookahead can repair the skipped section. Only gate 1
        // actually intersected the displacement.
        assert_eq!(step(&mut w, 4., 8.), [(1, 0.5, 2, true)]);
    }
}
