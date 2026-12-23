use super::*;
type V = [f32; 3];
pub type Triangle = [V; 3];
pub struct CollisionFaces {
    pub roads: Vec<Triangle>,
    pub walls: Vec<Triangle>,
}
pub fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}
fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[2] * b[2] + a[1] * b[1]
}
pub fn length(a: V) -> f32 {
    dot(a, a).sqrt()
}
pub fn normal([a, b, c]: Triangle) -> V {
    let u = sub(b, a);
    let v = sub(c, a);
    std::array::from_fn(|i| {
        let j = (i + 1) % 3;
        let k = (i + 2) % 3;
        u[j] * v[k] - u[k] * v[j]
    })
}

// Median-split bounds avoid a full triangle scan for each authored point.
struct Roads {
    bounds: [(f64, f64); 3],
    children: Option<Box<[Roads; 2]>>,
    faces: Vec<Triangle>,
}
impl Roads {
    fn build(mut faces: Vec<Triangle>) -> Self {
        let bounds = std::array::from_fn(|i| {
            faces
                .iter()
                .flatten()
                .map(|p| p[i] as f64)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                    (lo.min(x), hi.max(x))
                })
        });
        let children = if faces.len() > 12 {
            let axis = if bounds[0].1 - bounds[0].0 > bounds[2].1 - bounds[2].0 {
                0
            } else {
                2
            };
            let mid = faces.len() / 2;
            faces.select_nth_unstable_by(mid, |a, b| a[0][axis].total_cmp(&b[0][axis]));
            let right = faces.split_off(mid);
            Some(Box::new([
                Self::build(std::mem::take(&mut faces)),
                Self::build(right),
            ]))
        } else {
            None
        };
        Self {
            bounds,
            children,
            faces,
        }
    }
    fn hit(&self, p: [f64; 3]) -> Option<f64> {
        if (0..3).any(|i| p[i] < self.bounds[i].0 - 0.26 || p[i] > self.bounds[i].1 + 0.26) {
            return None;
        }
        if let Some(pair) = &self.children {
            return pair.iter().filter_map(|r| r.hit(p)).max_by(f64::total_cmp);
        }
        self.faces
            .iter()
            .filter_map(|t| {
                let [a, b, c] = t.map(|q| q.map(f64::from));
                let area = |u: [f64; 3], v: [f64; 3]| {
                    (u[0] - a[0]) * (v[2] - a[2]) - (v[0] - a[0]) * (u[2] - a[2])
                };
                let det = area(b, c);
                let u = area(p, c) / det;
                let v = area(b, p) / det;
                let w = 1. - u - v;
                let y = a[1] * w + b[1] * u + c[1] * v;
                ([u, v, w].iter().all(|x| (-1e-7..=1.0000001).contains(x))
                    && (p[1] - y).abs() <= 0.25)
                    .then_some(y)
            })
            .max_by(f64::total_cmp)
    }
    fn supports(&self, p: V) -> bool {
        self.hit(p.map(f64::from))
            .is_some_and(|y| (p[1] as f64 - y).abs() <= 0.05)
    }
}
const BAD: &str = "invalid_route";
pub struct CourseData {
    pub triangles: Vec<[f64; 12]>,
    pub descriptors: Vec<[f64; 4]>,
    pub sections: Vec<[f64; 8]>,
    pub frames: Vec<[f64; 9]>,
    pub gates: Vec<[f64; 22]>,
    pub edges: Vec<[f64; 2]>,
    pub route: [f64; 5],
    pub slots: Vec<[f64; 3]>,
    pub basis: [f64; 9],
    half_gate: f32,
    roads: Roads,
    walls: Vec<Triangle>,
}
fn xyz(p: V) -> [f64; 3] {
    p.map(|x| f64::from(x + 0.))
}
pub fn compile(mut route: Route, faces: CollisionFaces, laps: u32) -> Result<CourseData> {
    let sections = &mut route.sections;
    // Preserve the admission decision and canonical road-first upload order.
    let CollisionFaces { roads, walls } = faces;
    let mut triangles = Vec::with_capacity(roads.len() + walls.len());
    for &t in roads.iter().chain(&walls) {
        let n = normal(t);
        let len = length(n);
        let unit = n.map(|x| x / len);
        let mut row = [0.; 12];
        for (dst, v) in row.chunks_exact_mut(3).zip(t.into_iter().chain([unit])) {
            dst.copy_from_slice(&xyz(v));
        }
        triangles.push(row);
    }
    let roads = Roads::build(roads);
    let mut compiled = Vec::new();
    let mut frames = Vec::new();
    let mut gates = Vec::new();
    let mut edges = Vec::new();
    let mut centers = std::collections::BTreeSet::new();
    for (i, s) in sections.iter_mut().enumerate() {
        for (j, f) in s.frames.iter_mut().enumerate() {
            let ptr = format!("#/sections/{i}/frames/{j}");
            let n = length(f.forward);
            check(
                (n as f64 - 1.).abs() <= 0.0001,
                BAD,
                "Expected a horizontal unit vector",
            )
            .map_err(|e| e.at(&format!("{ptr}/forward")))?;
            f.forward = f.forward.map(|x| x / n);
            check(roads.supports(f.position), BAD, "Unsupported frame")
                .map_err(|e| e.at(&format!("{ptr}/position")))?;
        }
        let Frame {
            position: p,
            forward: f,
        } = s.frames[0];
        let right = [f[2], 0., -f[0]];
        let reset = std::array::from_fn(|k| p[k] + 0.1 * f[k]);
        check(
            centers.insert(p.map(|x| (x + 0.).to_bits()))
                && roads.supports(reset)
                && p[1] >= -8191.
                && p[1] <= 8188.
                && [0, 2]
                    .iter()
                    .all(|&k| p[k].abs() + right[k].abs() * (s.gate_width / 2.) <= 8192.),
            BAD,
            "Invalid gate or relocation point",
        )
        .map_err(|e| e.at(&format!("#/sections/{i}")))?;
    }
    for (i, s) in sections.iter().enumerate() {
        let next = &sections[(i + 1) % sections.len()].frames[0];
        let p = s.frames[0].position;
        let f = s.frames[0].forward;
        let r = [f[2], 0., -f[0]];
        let corner = |sign: f32, h: f32| {
            xyz(std::array::from_fn(|i| {
                p[i] + sign * (s.gate_width / 2.) * r[i] + if i == 1 { h } else { 0. }
            }))
        };
        let (a, b, c, d) = (
            corner(-1., -1.),
            corner(1., -1.),
            corner(-1., 4.),
            corner(1., 4.),
        );
        let mut gate = [0.; 22];
        gate[..21].copy_from_slice([a, b, c, b, d, c, xyz(f)].as_flattened());
        gate[21] = f64::from(i == 0);
        gates.push(gate);
        let n = sections.len();
        edges.push([((i + 1) % n) as f64; 2]);
        edges.push([((i + n - 1) % n) as f64, i as f64]);
        let first = frames.len();
        for frame in s.frames.iter().chain([next]) {
            let mut row = [0.; 9];
            row[..3].copy_from_slice(&xyz(frame.position));
            row[3..6].copy_from_slice(&xyz(frame.forward));
            row[7] = 1.;
            frames.push(row);
        }
        let mut sum = 0.;
        for (j, (a, b)) in s
            .frames
            .iter()
            .zip(s.frames.iter().skip(1).chain([next]))
            .enumerate()
        {
            let d = sub(b.position, a.position);
            let n = length(d);
            check(
                (0.1..=100.).contains(&n)
                    && sum + n > sum
                    && dot(d, a.forward) > 0.
                    && dot(d, b.forward) > 0.,
                BAD,
                "Invalid spacing or reversed tangent",
            )
            .map_err(|e| e.at(&format!("#/sections/{i}/frames/{j}")))?;
            sum += n;
        }
        compiled.push([
            sum as f64,
            first as f64,
            (frames.len() - first) as f64,
            (2 * i) as f64,
            1.,
            (2 * i + 1) as f64,
            1.,
            0.,
        ]);
    }
    let start = &sections[0].frames[0];
    let last = &sections.last().unwrap().frames;
    let f = start.forward;
    let mut slots = Vec::new();
    for (i, p) in route.spawns.iter().enumerate() {
        let mut snapped = *p;
        snapped[1] = roads
            .hit(xyz(*p))
            .filter(|y| (*y - p[1] as f64).abs() <= 0.05)
            .ok_or_else(|| err(BAD, "Unsupported spawn").at(&format!("#/spawns/{i}")))?
            as f32;
        slots.push(xyz(snapped));
        let d = sub(*p, start.position);
        let end = last
            .iter()
            .position(|a| dot(sub(*p, a.position), a.forward) < 0.)
            .unwrap_or(last.len());
        let positive = end > 1
            || (end == 1
                && dot(
                    sub(*p, last[0].position),
                    sub(last.get(1).unwrap_or(start).position, last[0].position),
                ) > 0.);
        check(
            positive
                && dot(d, f) <= -0.5
                && dot(d, [f[2], 0., -f[0]]).abs() < sections[0].gate_width / 2.,
            BAD,
            "Unsupported spawn or outside start grid",
        )
        .map_err(|e| e.at(&format!("#/spawns/{i}")))?;
    }
    let mut basis = [0.; 9];
    basis[..3].copy_from_slice(&xyz([f[2], 0., -f[0]]));
    basis[3..6].copy_from_slice(&xyz(f));
    basis[7] = 1.;
    Ok(CourseData {
        descriptors: vec![[0., 0., 1., 0.]; triangles.len()],
        triangles,
        sections: compiled,
        frames,
        gates,
        edges,
        slots,
        basis,
        roads,
        walls,
        half_gate: sections[0].gate_width / 2.,
        route: [0., (sections.len() - 1) as f64, laps as f64, 4., 1.],
    })
}

impl CourseData {
    /// Min/max X and Z of the admitted road faces, excluding walls.
    pub fn road_bounds_xz(&self) -> [(f64, f64); 2] {
        [self.roads.bounds[0], self.roads.bounds[2]]
    }

    /// Validate just the selected oriented footprints before creating any actors.
    pub fn grid(&self, vehicle: &VehicleData, slots: &[u8]) -> Result<Vec<[f64; 3]>> {
        self.grid_for(slots, &vec![vehicle; slots.len()])
    }

    /// Validate each starting footprint against its own body and neighbours.
    pub fn grid_for(&self, slots: &[u8], vehicles: &[&VehicleData]) -> Result<Vec<[f64; 3]>> {
        check(vehicles.len() == slots.len(), BAD, "Missing grid vehicles")?;
        let origin = std::array::from_fn(|i| self.frames[0][i] as f32);
        let r = std::array::from_fn(|i| self.basis[i] as f32);
        let f = std::array::from_fn(|i| self.basis[i + 3] as f32);
        let mut grid = Vec::<[f64; 3]>::new();
        check(
            !slots.is_empty() && slots.len() <= 8,
            BAD,
            "Expected 1–8 slots",
        )?;
        for (&slot, vehicle) in slots.iter().zip(vehicles) {
            let w = vehicle.values[257] as f32;
            let l = vehicle.values[258] as f32;
            let &pos = self
                .slots
                .get(slot as usize)
                .ok_or_else(|| err(BAD, format!("Missing grid slot {slot}")))?;
            let p = pos.map(|x| x as f32);
            for (other, prior) in grid.iter().zip(vehicles) {
                let delta = sub(p, other.map(|x| x as f32));
                check(
                    dot(delta, r).abs() >= w + prior.values[257] as f32 + 0.1
                        || dot(delta, f).abs() >= l + prior.values[258] as f32 + 0.1,
                    BAD,
                    "Grid footprints overlap or lack clearance",
                )?;
            }
            for side in [-w, w] {
                for end in [-l, l] {
                    let q = std::array::from_fn(|i| p[i] + side * r[i] + end * f[i]);
                    check(
                        q.iter().all(|x| x.abs() <= 8192.)
                            && self.roads.supports(q)
                            && dot(sub(q, origin), r).abs() + 0.1 <= self.half_gate,
                        BAD,
                        "Unsupported grid corner or insufficient gate margin",
                    )?;
                }
            }
            for wall in &self.walls {
                let local = wall.map(|v| {
                    let d = sub(v, p);
                    [dot(d, r), d[1] - 0.5, dot(d, f)]
                });
                check(
                    !intersects(local, [w, 0.5, l]),
                    BAD,
                    "Grid footprint intersects wall",
                )?;
            }
            grid.push(pos);
        }
        Ok(grid)
    }
}

// Separating axes of the box, triangle and every edge pair. Touching counts.
fn intersects(t: Triangle, half: V) -> bool {
    let separates = |axis: V| {
        let radius = dot(half, axis.map(f32::abs));
        let d = t.map(|v| dot(v, axis));
        d.iter().all(|x| *x > radius) || d.iter().all(|x| *x < -radius)
    };
    let axes = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    if axes.into_iter().any(separates) || separates(normal(t)) {
        return false;
    }
    for i in 0..3 {
        let edge = sub(t[(i + 1) % 3], t[i]);
        if axes
            .into_iter()
            .any(|axis| separates(normal([[0.; 3], edge, axis])))
        {
            return false;
        }
    }
    true
}
