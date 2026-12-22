use super::*;
type V = [f32; 3];
pub type Triangle = [V; 3];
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
pub fn validate(mut route: Route, faces: Vec<Triangle>) -> Result<()> {
    let sections = &mut route.sections;
    let roads = Roads::build(faces);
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
    }
    let start = &sections[0].frames[0];
    let last = &sections.last().unwrap().frames;
    let f = start.forward;
    for (i, p) in route.spawns.iter().enumerate() {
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
                && roads.supports(*p)
                && dot(d, f) <= -0.5
                && dot(d, [f[2], 0., -f[0]]).abs() < sections[0].gate_width / 2.,
            BAD,
            "Unsupported spawn or outside start grid",
        )
        .map_err(|e| e.at(&format!("#/spawns/{i}")))?;
    }
    Ok(())
}
