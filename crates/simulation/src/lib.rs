//! Collision and road query ABI: static index/centers and ordered queries.
//! Every wire input and numeric intermediate keeps an explicit f32 rounding
//! site so collision ordering and thresholds stay stable.
#[cfg(feature = "bevy-ecs")]
mod ecs_storage;
#[cfg(feature = "bevy-ecs")]
use ecs_storage::Cell as OwnerCell;
#[cfg(all(feature = "bevy-ecs", not(feature = "app-world")))]
use ecs_storage::Rows;
#[cfg(not(feature = "bevy-ecs"))]
type OwnerCell<T> = std::cell::RefCell<T>;
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn ecs_registry_stat(kind: u32) -> u32 {
    #[cfg(feature = "bevy-ecs")]
    {
        match kind {
            0 => 1,
            1 => ecs_storage::registry_entities(),
            _ => 0,
        }
    }
    #[cfg(not(feature = "bevy-ecs"))]
    {
        let _ = kind;
        0
    }
}

#[cfg(feature = "app-world")]
pub mod app_runtime;
pub mod boost_blur;
#[cfg(any(feature = "app-world", not(feature = "bevy-ecs")))]
mod checkpoint;
pub mod driving_camera;
mod dynamic;

/// Scaled vector magnitude used by simulation and playback, preserving
/// overflow and underflow handling for extreme inputs.
pub fn hypot3(value: [f64; 3]) -> f64 {
    dynamic::hypot(value)
}
mod kart;
pub use kart::substep::outer_frame::{event_scale, flatten_restore, ModeFrame};
#[cfg(feature = "test-fixtures")]
pub use kart::{simulate_driving_probe, DrivingProbe};
pub mod kart_basis;
pub mod peer_driving;
#[cfg(feature = "app-world")]
mod road_columns;
mod road_query;
mod scene;
#[cfg(any(feature = "app-world", not(feature = "bevy-ecs")))]
pub mod session;
#[cfg(any(feature = "app-world", not(feature = "bevy-ecs")))]
mod wrong_way;
#[cfg(feature = "app-world")]
pub(crate) use scene::{math as scene_math, prs as scene_prs};
pub mod track;
use std::{collections::HashMap, sync::Arc};

type V = [f64; 3];
fn f(x: f64) -> f64 {
    // Round every intermediate at the f32 boundary. A pure f32 pipeline would
    // round non-f32 wire inputs earlier, shifting thresholds and contact ties;
    // preserves the accumulated physics trajectory.
    (x as f32) as f64
}
fn sub(a: V, b: V) -> V {
    [f(a[0] - b[0]), f(a[1] - b[1]), f(a[2] - b[2])]
}
fn cross(a: V, b: V) -> V {
    [
        f(f(a[1] * b[2]) - f(a[2] * b[1])),
        f(f(a[2] * b[0]) - f(a[0] * b[2])),
        f(f(a[0] * b[1]) - f(a[1] * b[0])),
    ]
}
fn dot(a: V, b: V) -> f64 {
    // Accumulate the dot product left to right with an f32 rounding after each
    // product and sum; fused multiply-add or a reordered reduction changes
    // contact ordering and trajectories.
    f(f(f(a[0] * b[0]) + f(a[1] * b[1])) + f(a[2] * b[2]))
}
fn v(a: &[f64], i: usize) -> V {
    [a[i], a[i + 1], a[i + 2]]
}
fn cell(value: f64) -> i64 {
    // A float-to-integer cast already truncates toward zero.
    (value * 0.25) as f32 as i64
}
fn key(x: i64, y: i64) -> i64 {
    x * 67108864 + y
}
// Shared native origin generator: static batches and merged-world vehicle
// probes use the same ordered scale/add sequence.
fn wheel_queries(
    position: V,
    right: V,
    forward: V,
    up: V,
    width: f64,
    length: f64,
    wheel_position: f64,
) -> [(V, V); 4] {
    let scale = |a: V, s: f64| a.map(|x| f(x * s));
    let add = |a: V, b: V| std::array::from_fn(|i| f(a[i] + b[i]));
    let side = scale(scale(right, f(width)), wheel_position);
    let end = scale(scale(forward, f(length)), wheel_position);
    let offset = scale(up, 0.5);
    let direction = scale(up, -1.0);
    std::array::from_fn(|wheel| {
        let side_sign = if wheel % 2 == 0 { 1.0 } else { -1.0 };
        let end_sign = if wheel < 2 { 1.0 } else { -1.0 };
        (
            add(
                add(add(position, offset), scale(side, side_sign)),
                scale(end, end_sign),
            ),
            direction,
        )
    })
}
type P2 = [f64; 2];
fn edge_side(polygon: &[P2], start: P2, end: P2) -> i32 {
    let dx = f(end[0] - start[0]);
    let dy = f(end[1] - start[1]);
    let negative_dx = f(-dx);
    let (mut positive, mut negative) = (false, false);
    for p in polygon {
        let side = f(f(f(p[1] - end[1]) * negative_dx) + f(f(p[0] - end[0]) * dy));
        if side == 0.0 {
            return 0;
        }
        positive |= side > 0.0;
        negative |= side < 0.0;
        if positive && negative {
            return 0;
        }
    }
    if positive {
        1
    } else {
        -1
    }
}
fn separates(first: &[P2], second: &[P2]) -> bool {
    let mut previous = first[first.len() - 1];
    for &point in first {
        if edge_side(second, previous, point) > 0 {
            return true;
        }
        previous = point;
    }
    false
}
fn triangle_center(t: &[f64]) -> V {
    // Average vertices with a fixed f32 rounding order and the reference
    // centroid scale; a generic 1/3 centroid or vectorized sum changes contact
    // positions and signed zeros.
    let component = |a: f64, b: f64, c: f64| f(f(f(f(a) + f(b)) + f(c)) * f(0.3333300054073334));
    [
        component(t[0], t[3], t[6]),
        component(t[1], t[4], t[7]),
        f(-component(-t[2], -t[5], -t[8])),
    ]
}
// Only operate in f32 after the corresponding wire values have reached
// their original rounding sites. In particular a ray may carry f64 inputs.
type V32 = [f32; 3];

fn dot32(a: V32, b: V32) -> f32 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}

fn cross32(a: V32, b: V32) -> V32 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline(always)]
fn ray(t: &[f64], origin: V, direction: V) -> Option<f64> {
    ray_impl::<false>(t, origin, direction)
}

// Suspension directions have already crossed the f32 rounding boundary.
// For those rays, products and their ordered sums can stay in f32. Vertex
// differences must still be computed in f64 before their first rounding.
#[inline(always)]
fn ray_impl<const ROUNDED: bool>(t: &[f64], origin: V, direction: V) -> Option<f64> {
    let vertex = v(t, 0);
    let e1 = sub(v(t, 3), vertex).map(|x| x as f32);
    let e2 = sub(v(t, 6), vertex);
    let p = if ROUNDED {
        cross32(direction.map(|x| x as f32), e2.map(|x| x as f32))
    } else {
        cross(direction, e2).map(|x| x as f32)
    };
    let det = dot32(e1, p);
    if det > -0.0001 && det < 0.0001 {
        return None;
    }
    let inverse = (1.0 / f64::from(det)) as f32;
    let relative = sub(origin, vertex).map(|x| x as f32);
    let u = dot32(relative, p) * inverse;
    if u < 0.0 || u > 1.0 {
        return None;
    }
    let q = cross32(relative, e1);
    let w = if ROUNDED {
        dot32(direction.map(|x| x as f32), q)
    } else {
        dot(direction, q.map(f64::from)) as f32
    } * inverse;
    if w < 0.0 || u + w > 1.0 {
        return None;
    }
    let fraction = dot32(e2.map(|x| x as f32), q) * inverse;
    (0.0..=1.0)
        .contains(&fraction)
        .then_some(f64::from(fraction))
}

fn sat(a: V32, b: V32, c: V32, h: V32) -> bool {
    let edge = |p: V32, q: V32| [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
    let ab = edge(a, b);
    let bc = edge(b, c);
    let ca = edge(c, a);
    // Keep the selected pair of vertices per axis. Substituting the other
    // endpoint of an edge can change the final rounded projection.
    let separates = |e: V32, i: usize, j: usize, p: V32, q: V32| {
        let project = |v: V32| {
            if (i, j) == (0, 2) {
                -e[j] * v[i] + e[i] * v[j]
            } else {
                e[j] * v[i] - e[i] * v[j]
            }
        };
        let (x, y) = (project(p), project(q));
        let (lo, hi) = if y > x { (x, y) } else { (y, x) };
        let radius = e[j].abs() * h[i] + e[i].abs() * h[j];
        lo > radius || -radius > hi
    };
    if separates(ab, 1, 2, a, c)
        || separates(ab, 0, 2, a, c)
        || separates(ab, 0, 1, b, c)
        || separates(bc, 1, 2, a, c)
        || separates(bc, 0, 2, a, c)
        || separates(bc, 0, 1, a, b)
        || separates(ca, 1, 2, a, b)
        || separates(ca, 0, 2, a, b)
        || separates(ca, 0, 1, b, c)
    {
        return false;
    }
    for i in 0..3 {
        if a[i].min(b[i]).min(c[i]) > h[i] || -h[i] > a[i].max(b[i]).max(c[i]) {
            return false;
        }
    }
    let normal = cross32(ab, bc);
    let offset = -dot32(normal, a);
    let low = std::array::from_fn(|i| if normal[i] > 0.0 { -h[i] } else { h[i] });
    if dot32(normal, low) + offset > 0.0 {
        return false;
    }
    dot32(normal, low.map(|x| -x)) + offset >= 0.0
}

fn intersects(t: &[f64], b: &[f64]) -> bool {
    let project = |i: usize| {
        let p = [
            t[i] as f32 - b[0] as f32,
            -t[i + 2] as f32 - -b[2] as f32,
            t[i + 1] as f32 - b[1] as f32,
        ];
        [
            dot32([b[3] as f32, -b[5] as f32, b[4] as f32], p),
            dot32([-b[6] as f32, b[8] as f32, -b[7] as f32], p),
            dot32([b[9] as f32, -b[11] as f32, b[10] as f32], p),
        ]
    };
    sat(
        project(0),
        project(3),
        project(6),
        v(b, 12).map(|x| x as f32),
    )
}
fn bounds(b: &[f64]) -> [f64; 6] {
    let center = [f(b[0]), f(-b[2]), f(b[1])];
    let axes = [
        [f(b[3]), f(-b[6]), f(b[9])],
        [f(-b[5]), f(b[8]), f(-b[11])],
        [f(b[4]), f(-b[7]), f(b[10])],
    ];
    let h = v(b, 12).map(f);
    let mut result = [0.0; 6];
    // Each rounded multiply/add is monotone on the admitted finite range.
    // The extreme corners therefore choose the signs of this row and its
    // negation. Keep dot's rounding sequence and the first corner's zero sign.
    for (j, axis) in axes.into_iter().enumerate() {
        let radius = dot(axis.map(f64::abs), h);
        if radius == 0. {
            let first = f(dot(axis, h.map(|x| -x)) + center[j]);
            result[j] = first;
            result[j + 3] = first;
        } else {
            result[j] = f(-radius + center[j]);
            result[j + 3] = f(radius + center[j]);
        }
    }
    result
}
#[derive(Clone)]
struct RoadGeometry {
    triangles: Vec<f64>,
    centers: Vec<f64>,
    indices: Vec<u32>,
    grid: HashMap<i64, (usize, usize)>,
}

impl RoadGeometry {
    #[inline(always)]
    fn nearest<const ROUNDED: bool>(
        &self,
        ids: &[u32],
        origin: V,
        direction: V,
        walls: bool,
    ) -> (f64, f64) {
        let mut nearest = f64::INFINITY;
        let mut best = -1.0;
        let triangles = self.triangles.as_chunks::<12>().0;
        for &id in ids {
            let t = &triangles[id as usize];
            if !walls && t[10].abs() < 0.6499999761581421 {
                continue;
            }
            if let Some(fraction) = ray_impl::<ROUNDED>(t, origin, direction) {
                // Last equal-distance candidate wins in authored order.
                if fraction > nearest {
                    continue;
                }
                best = id as f64;
                nearest = fraction;
            }
        }
        (best, nearest)
    }
}

// The grid is immutable after seal. Cache only the ordered triangle IDs, never
// the hit or geometry: every ray and box still tests the current vertices.
#[derive(Default)]
struct RoadCandidates {
    cells: [Option<(i64, usize, usize)>; 4],
    area: Option<[i64; 4]>,
    seen: Vec<u32>,
    ids: Vec<u32>,
    epoch: u32,
}

impl RoadCandidates {
    // Neighboring wheels commonly straddle a 2 x 2 block. Check the full key
    // on every lookup, including for negative coordinates and empty cells.
    #[inline(always)]
    fn cell<'a>(&mut self, geometry: &'a RoadGeometry, x: i64, y: i64) -> &'a [u32] {
        let k = key(x, y);
        let slot = &mut self.cells[((x & 1) | ((y & 1) << 1)) as usize];
        if let Some((last, start, len)) = *slot {
            if last == k {
                return &geometry.indices[start..start + len];
            }
        }
        let (start, len) = geometry.grid.get(&k).copied().unwrap_or_default();
        *slot = Some((k, start, len));
        &geometry.indices[start..start + len]
    }

    #[inline(always)]
    fn gather<'a>(
        &'a mut self,
        geometry: &'a RoadGeometry,
        x0: i64,
        x1: i64,
        y0: i64,
        y1: i64,
    ) -> Option<&'a [u32]> {
        if x0 == x1 && y0 == y1 {
            // A triangle occurs at most once per cell. A wheel ray can borrow
            // that cell without touching the multi-cell contact scratch.
            return Some(self.cell(geometry, x0, y0));
        }
        self.gather_area(geometry, [x0, x1, y0, y1])
    }

    fn gather_area<'a>(
        &'a mut self,
        geometry: &'a RoadGeometry,
        area: [i64; 4],
    ) -> Option<&'a [u32]> {
        let [x0, x1, y0, y1] = area;
        if self.area == Some(area) {
            return Some(&self.ids);
        }
        if x1 < x0 || y1 < y0 || (x1 - x0 + 1) * (y1 - y0 + 1) > 4096 {
            return None;
        }
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.seen.fill(0);
            self.epoch = 1;
        }
        self.ids.clear();
        for y in y0..=y1 {
            for x in x0..=x1 {
                for &id in self.cell(geometry, x, y) {
                    let stamp = &mut self.seen[id as usize];
                    if *stamp != self.epoch {
                        *stamp = self.epoch;
                        self.ids.push(id);
                    }
                }
            }
        }
        self.area = Some(area);
        Some(&self.ids)
    }
}

pub struct World {
    geometry: Arc<RoadGeometry>,
    input: Vec<f64>,
    output: Vec<f64>,
    query: RoadCandidates,
    batch: usize,
    sealed: bool,
}
impl World {
    fn new(triangles: usize, batch: usize) -> Self {
        Self::with_geometry(
            Arc::new(RoadGeometry {
                triangles: vec![0.; triangles * 12],
                centers: vec![0.; triangles * 3],
                indices: Vec::new(),
                grid: HashMap::new(),
            }),
            batch,
            false,
        )
    }

    fn with_geometry(geometry: Arc<RoadGeometry>, batch: usize, sealed: bool) -> Self {
        let triangles = geometry.triangles.len() / 12;
        Self {
            geometry,
            input: vec![0.; (batch * 7).max(15)],
            output: vec![0.; (batch * 2).max(triangles + 1)],
            query: RoadCandidates {
                seen: vec![0; triangles],
                ids: Vec::with_capacity(triangles),
                ..Default::default()
            },
            batch,
            sealed,
        }
    }

    fn build_index(&mut self) -> i32 {
        if self.sealed {
            return -1;
        }
        let geometry = Arc::make_mut(&mut self.geometry);
        if !geometry
            .triangles
            .iter()
            .all(|x| x.is_finite() && x.abs() <= 1_000_000.0)
        {
            return -2;
        }
        let mut buckets: HashMap<i64, Vec<u32>> = HashMap::new();
        let mut visits = 0_i64;
        let mut references = 0;
        for (id, t) in geometry.triangles.chunks_exact(12).enumerate() {
            let mut polygon = [[t[0], -t[2]], [t[3], -t[5]], [t[6], -t[8]]];
            let mut low = polygon[0];
            let mut high = polygon[0];
            for p in &polygon[1..] {
                for axis in 0..2 {
                    if p[axis] < low[axis] {
                        low[axis] = p[axis];
                    }
                    if p[axis] > high[axis] {
                        high[axis] = p[axis];
                    }
                }
            }
            let (x0, x1, y0, y1) = (cell(low[0]), cell(high[0]), cell(low[1]), cell(high[1]));
            visits += (x1 - x0 + 1) * (y1 - y0 + 1);
            if visits > 2_000_000 {
                return -3;
            }
            if t[10] < 0.0 {
                polygon.swap(1, 2);
            }
            // Deferred optimization (index-predicate): retain the ordered f32
            // polygon test and truncating cells. A geometry/spatial-tree library
            // may change boundary membership or tie order. Gain is not yet
            // measured; require full independent index fingerprints and query/physics A/B.
            for x in x0..=x1 {
                for y in y0..=y1 {
                    let (px, py) = ((x * 4) as f64, (y * 4) as f64);
                    let square = [
                        [px, py],
                        [px + 4.0, py],
                        [px + 4.0, py + 4.0],
                        [px, py + 4.0],
                    ];
                    if separates(&square, &polygon) || separates(&polygon, &square) {
                        continue;
                    }
                    buckets.entry(key(x, y)).or_default().push(id as u32);
                    references += 1;
                    if buckets.len() > 250_000 || references > 2_000_000 {
                        return -3;
                    }
                }
            }
        }
        geometry.indices = Vec::with_capacity(references);
        let mut ordered: Vec<_> = buckets.into_iter().collect();
        ordered.sort_unstable_by_key(|(key, _)| *key);
        geometry.grid.reserve(ordered.len());
        for (key, ids) in ordered {
            let start = geometry.indices.len();
            geometry.grid.insert(key, (start, ids.len()));
            geometry.indices.extend(ids);
        }
        for (id, t) in geometry.triangles.chunks_exact(12).enumerate() {
            geometry.centers[id * 3..id * 3 + 3].copy_from_slice(&triangle_center(t));
        }
        self.sealed = true;
        0
    }
    fn index_stats(&mut self) -> i32 {
        if !self.sealed {
            return -1;
        }
        // Explicit diagnostic, outside the frame ABI. Sorting allocates here;
        // ray/OBB/wheel queries themselves remain allocation-free.
        let mut keys: Vec<_> = self.geometry.grid.keys().copied().collect();
        keys.sort_unstable();
        let mut hash = 0xcbf29ce484222325_u64;
        let mut mix = |value: u64| {
            hash = (hash ^ value).wrapping_mul(0x100000001b3);
        };
        for key in keys {
            let (start, len) = self.geometry.grid[&key];
            mix(key as u64);
            mix(len as u64);
            for id in &self.geometry.indices[start..start + len] {
                mix(*id as u64);
            }
        }
        self.output[0] = self.geometry.grid.len() as f64;
        self.output[1] = self.geometry.indices.len() as f64;
        self.output[2] = (hash as u32) as f64;
        self.output[3] = (hash >> 32) as f64;
        0
    }
    fn wheel_rays(&mut self) -> i32 {
        if !self.sealed || self.batch < 4 {
            return -1;
        }
        if !self.input[..16]
            .iter()
            .all(|x| x.is_finite() && x.abs() <= 1_000_000.0)
            || self.input[12..14].iter().any(|x| *x < 0.0 || *x > 1024.0)
            || ![0.0, 1.0].contains(&self.input[15])
        {
            return -2;
        }
        let queries = wheel_queries(
            v(&self.input, 0),
            v(&self.input, 3),
            v(&self.input, 6),
            v(&self.input, 9),
            self.input[12],
            self.input[13],
            self.input[14],
        );
        let walls = self.input[15];
        let origins = queries.map(|(origin, _)| origin);
        let direction = queries[0].1;
        for (wheel, (origin, direction)) in queries.into_iter().enumerate() {
            self.input[wheel * 7..wheel * 7 + 3].copy_from_slice(&origin);
            self.input[wheel * 7 + 3..wheel * 7 + 6].copy_from_slice(&direction);
            self.input[wheel * 7 + 6] = walls;
        }
        let status = self.rays(4);
        if status != 0 {
            return status;
        }
        let pairs: [f64; 8] = self.output[..8].try_into().unwrap();
        for (wheel, origin) in origins.into_iter().enumerate() {
            let id = pairs[wheel * 2];
            let fraction = pairs[wheel * 2 + 1];
            self.output[wheel * 5] = id;
            self.output[wheel * 5 + 1] = fraction;
            for axis in 0..3 {
                self.output[wheel * 5 + 2 + axis] = if id < 0.0 {
                    0.0
                } else {
                    f(origin[axis] + f(direction[axis] * fraction))
                };
            }
        }
        0
    }
    fn rays(&mut self, count: usize) -> i32 {
        if !self.sealed || count > self.batch {
            return -1;
        }
        for i in 0..count {
            let b = i * 7;
            let walls = self.input[b + 6];
            if ![0.0, 1.0].contains(&walls) {
                return -2;
            }
            let hit = match self.cast_ray(v(&self.input, b), v(&self.input, b + 3), walls != 0.) {
                Ok(hit) => hit,
                Err(code) => return code,
            };
            self.output[i * 2] = hit.0;
            self.output[i * 2 + 1] = hit.1;
        }
        0
    }

    fn cast_ray(&mut self, origin: V, direction: V, walls: bool) -> Result<(f64, f64), i32> {
        if !origin
            .into_iter()
            .chain(direction)
            .all(|x| x.abs() <= 1_000_000.)
        {
            return Err(-2);
        }
        // Cell conversion is monotone for the validated coordinates. Most
        // suspension rays stay in one cell, so only order split endpoints.
        let x = cell(origin[0]);
        let y = cell(-origin[2]);
        let end_x = cell(f(origin[0] + direction[0]));
        let end_y = cell(-f(origin[2] + direction[2]));
        let ids = if x == end_x && y == end_y {
            self.query.cell(&self.geometry, x, y)
        } else {
            self.query
                .gather_area(
                    &self.geometry,
                    [x.min(end_x), x.max(end_x), y.min(end_y), y.max(end_y)],
                )
                .ok_or(-3)?
        };
        let geometry = &self.geometry;
        Ok(if direction == direction.map(f) {
            geometry.nearest::<true>(ids, origin, direction, walls)
        } else {
            geometry.nearest::<false>(ids, origin, direction, walls)
        })
    }

    fn obb(&mut self) -> i32 {
        if !self.sealed {
            return -1;
        }
        if !self.input[..15]
            .iter()
            .all(|x| x.is_finite() && x.abs() <= 1_000_000.0)
            || self.input[12..15].iter().any(|x| *x < 0.0 || *x > 1024.0)
        {
            return -2;
        }
        let b = bounds(&self.input);
        let Some(ids) = self.query.gather(
            &self.geometry,
            cell(b[0]),
            cell(b[3]),
            cell(b[1]),
            cell(b[4]),
        ) else {
            return -3;
        };
        let mut count = 0;
        for &id in ids {
            let id = id as usize;
            let t = &self.geometry.triangles[id * 12..id * 12 + 12];
            if t[1].max(t[4]).max(t[7]) < b[2] || b[5] < t[1].min(t[4]).min(t[7]) {
                continue;
            }
            if intersects(t, &self.input) {
                self.output[count + 1] = id as f64;
                count += 1;
            }
        }
        self.output[0] = count as f64;
        0
    }
}
#[cfg(not(feature = "app-world"))]
thread_local! { static WORLD: OwnerCell<Option<World>> = OwnerCell::new(None); }
#[cfg(feature = "app-world")]
static WORLD: kart::storage::Primary<road_columns::RoadColumns> = kart::storage::Primary::new();
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn abi_version() -> u32 {
    prepare_ecs_domains();
    4
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn configure(triangles: u32, batch: u32) -> i32 {
    WORLD.with(|state| World::configure(&mut state.borrow_mut(), triangles, batch))
}

impl World {
    fn configure(state: &mut Option<Self>, triangles: u32, batch: u32) -> i32 {
        let (t, b) = (triangles as usize, batch as usize);
        if t == 0 || t > 100_000 || b == 0 || b > 256 {
            return -2;
        }
        if state.is_some() {
            return -1;
        }
        *state = Some(Self::new(t, b));
        0
    }
}
macro_rules! pointer {
    ($name:ident,$($field:ident).+) => {
        #[cfg(not(feature = "app-world"))]
        #[cfg_attr(not(feature = "app-world"), no_mangle)]
        pub extern "C" fn $name() -> usize {
            WORLD.with(|s| {
                s.borrow()
                    .as_ref()
                    .map_or(0, |w| w.$($field).+.as_ptr() as usize)
            })
        }
    };
}
pointer!(triangles_ptr, geometry.triangles);
pointer!(centers_ptr, geometry.centers);
pointer!(input_ptr, input);
pointer!(output_ptr, output);
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn seal() -> i32 {
    WORLD.with(|s| s.borrow_mut().as_mut().map_or(-1, |w| w.build_index()))
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn index_stats() -> i32 {
    WORLD.with(|s| s.borrow_mut().as_mut().map_or(-1, |w| w.index_stats()))
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn rays(count: u32) -> i32 {
    WORLD.with(|s| {
        s.borrow_mut()
            .as_mut()
            .map_or(-1, |w| w.rays(count as usize))
    })
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn obb() -> i32 {
    WORLD.with(|s| s.borrow_mut().as_mut().map_or(-1, |w| w.obb()))
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn wheel_rays() -> i32 {
    WORLD.with(|s| s.borrow_mut().as_mut().map_or(-1, |w| w.wheel_rays()))
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn dispose() {
    WORLD.with(|s| {
        *s.borrow_mut() = None;
    });
}

// Internal consumers reuse the same ordered index and query scratch as the
// public ABI. No second collision implementation or temporary contact Vec.
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
fn simulation_ray(origin: V, direction: V, walls: bool) -> Result<Option<(usize, f64, V)>, i32> {
    WORLD.with(|cell| {
        let mut cell = cell.borrow_mut();
        let w = cell.as_mut().ok_or(-20)?;
        w.simulation_ray(origin, direction, walls)
    })
}
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
fn simulation_contacts(box_values: &[f64], consume: impl FnMut(V)) -> Result<(), i32> {
    WORLD.with(|cell| {
        let mut cell = cell.borrow_mut();
        cell.as_mut()
            .ok_or(-20)?
            .simulation_contacts(box_values, consume)
    })
}

#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
fn simulation_normals(box_values: &[f64], output: &mut [V]) -> Result<usize, i32> {
    WORLD.with(|cell| {
        cell.borrow_mut()
            .as_mut()
            .ok_or(-20)?
            .simulation_normals(box_values, output)
    })
}

#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
fn prepare_ecs_domains() {
    #[cfg(feature = "bevy-ecs")]
    {
        kart::prepare_ecs();
        track::prepare_ecs();
        scene::prepare_ecs();
        WORLD.with(|w| {
            drop(w.borrow());
        });
    }
}
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn ecs_runtime_version() -> u32 {
    if cfg!(feature = "bevy-ecs") {
        3
    } else {
        0
    }
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn ecs_domain_records(kind: u32) -> u32 {
    #[cfg(feature = "bevy-ecs")]
    {
        match kind {
            0 => WORLD.with(|w| w.records()),
            1 => kart::ecs_entities(0),
            2 => kart::ecs_entities(1),
            3 => track::ecs_entities(0),
            4 => track::ecs_entities(1),
            5 => track::ecs_entities(2),
            6 => track::ecs_entities(3),
            7 => track::ecs_entities(4),
            8 => scene::ecs_entities(0),
            9 => scene::ecs_entities(1),
            _ => 0,
        }
    }
    #[cfg(not(feature = "bevy-ecs"))]
    {
        let _ = kind;
        0
    }
}

#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_access_buffer<A: crate::app_runtime::BufferAccess>(
    kind: u32,
    access: &A,
) -> crate::app_runtime::Result<A::Output> {
    WORLD.with(|cell| {
        let mut value = cell.borrow_mut();
        let w = value.as_mut().ok_or("Road not configured")?;
        w.access_buffer(kind, access)
    })
}
#[cfg(feature = "app-world")]
pub mod race_driver;
