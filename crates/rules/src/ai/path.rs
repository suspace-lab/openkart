//! Path progression, orientation, and steering.
use super::*;

pub(super) struct Advancement {
    pub(super) position: V,
    pub(super) direction: V,
    pub(super) index: usize,
}
pub fn nearby(path: &Path, position: V, index: usize) -> usize {
    for i in ((index as i32 - 3)..=(index as i32 + 3)).rev() {
        if i < 0 || i >= path.points.len() as i32 {
            continue;
        }
        let i = i as usize;
        if path.points[i]
            .direction
            .dot(position.sub(path.points[i].position))
            > 0.
        {
            return i;
        }
    }
    index
}
fn look_ahead(path: &Path, position: V, mut index: usize, distance: f64) -> V {
    let mut from = position;
    let mut traversed = 0.;
    let distance = f(distance);
    while distance > traversed {
        if index + 1 >= path.points.len() {
            return path.points.last().unwrap().direction;
        }
        let length = path.points[index + 1].position.sub(from).length();
        if length > f(distance - traversed) {
            return path.points[index].direction;
        }
        traversed = f(length + traversed);
        index += 1;
        from = path.points[index].position;
    }
    V::default()
}
pub(super) fn advance(
    path: &Path,
    state: &State,
    mut index: usize,
    forward: V,
    distance: f64,
    contacting: bool,
) -> Advancement {
    let points = &path.points;
    let distance = f(distance);
    let mut lateral = f(state.lateral);
    let mut from = state.position;
    let mut position = from;
    let mut direction = forward;
    let mut traversed = 0.;
    if index + 1 < points.len() {
        let first = from.sub(points[index].position).length();
        let second = from.sub(points[index + 1].position).length();
        let segment = points[index]
            .position
            .sub(points[index + 1].position)
            .length();
        let semi = f(f(f(first + second) + segment) * 0.5);
        let a = f(semi - first);
        let b = f(semi - second);
        let c = f(semi - segment);
        if a > 0. && b > 0. && c > 0. && segment != 0. {
            let area = f(f(f(f(a * semi) * b) * c).sqrt());
            lateral = f(f(2. * area) / segment);
            if from
                .sub(points[index].position)
                .dot(points[index].direction.cross(UP).unit_copy())
                > 0.
            {
                lateral = f(-lateral);
            }
            if !contacting {
                if lateral > f(0.1) {
                    lateral = f(lateral - state.lateral_decay).max(f(0.1));
                } else if lateral < f(-0.1) {
                    lateral = f(lateral + state.lateral_decay).min(f(-0.1));
                }
            }
        }
    }
    while distance > traversed && index + 1 < points.len() {
        let next = &points[index + 1];
        let mut sideways = next.direction.cross(UP).unit_copy();
        if next.direction.x == 0. && next.direction.y == 0. && next.direction.z.abs() == 1. {
            sideways = V::new(1., 0., 0.);
        }
        if index + 3 >= points.len() {
            break;
        }
        let delta = next.position.sub(sideways.scale(lateral)).sub(from);
        let length = delta.length();
        if length > f(distance - traversed) {
            if f(from.length() - next.position.length()).abs() > 100. {
                position = next.position;
                direction = next.direction;
                index += 1;
            } else {
                position = from.add(delta.unit().scale(f(distance - traversed)));
                direction = points[index].direction;
            }
            break;
        }
        traversed = f(length + traversed);
        index += 1;
        from = points[index].position.sub(sideways.scale(lateral));
    }
    Advancement {
        position,
        direction,
        index,
    }
}
impl State {
    pub(super) fn steer(
        &mut self,
        path: &Path,
        index: usize,
        forward: V,
        dt: f64,
        now: u32,
        corner_low: f64,
    ) {
        if !self.grounded {
            self.corner_factor = 1.;
            return;
        }
        let directions = [2., 40., 110.].map(|d| look_ahead(path, self.position, index, d));
        let sideways = self.direction.scale(-1.).cross(UP);
        let angles = directions.map(|d| f(f(self.direction.dot(d).acos()) * f(57.295792)));
        let sides = directions.map(|d| sideways.dot(d) > 0.);
        let [near, middle, far] = angles;
        let [nl, ml, fl] = sides;
        let mut turn = 0;
        if near >= 5. || middle >= 5. || far >= 5. {
            if near < 10. && middle > 20. && middle < 50. && ml && far > 70. && fl {
                turn = 1;
            } else if near < 10. && middle > 20. && middle < 50. && !ml && far > 70. && !fl {
                turn = 2;
            } else if near < 10. && middle > 60. && middle < 120. && ml && far > 150. {
                turn = 3;
            } else if near < 10. && middle > 60. && middle < 120. && !ml && far > 150. {
                turn = 4;
            } else if near < 10.
                && nl
                && middle > 10.
                && middle < 30.
                && ml
                && far > 30.
                && far < 50.
                && fl
            {
                turn = 6;
            } else if near < 10.
                && !nl
                && middle > 10.
                && middle < 30.
                && !ml
                && far > 30.
                && far < 50.
                && !fl
            {
                turn = 7;
            }
        }
        if !self.turning && (1..=4).contains(&turn) {
            self.turn_started_at = now;
            self.left = turn == 1 || turn == 3;
            self.turning = true;
        }
        if self.turning {
            let elapsed = now.wrapping_sub(self.turn_started_at);
            if elapsed > 3000 && elapsed < 3700 {
                self.turn_counter = 0;
                if self.status != 15 && !self.suppress_turn_status {
                    self.status = 2;
                }
            } else {
                if self.status == 2 {
                    self.status = 0;
                }
                self.turning = false;
            }
        }
        self.turn = turn;
        let ahead = advance(path, self, index, forward, 20., false);
        let delta = ahead.position.sub(self.position);
        let horizontal = V::new(delta.x, delta.y, 0.).unit();
        let alignment = f(horizontal.dot(forward).abs());
        let side = sideways.dot(ahead.direction) > 0.;
        self.steering = if alignment >= f(0.9975) {
            0.
        } else if side {
            1.
        } else {
            -1.
        };
        let mut factor = f(self.corner_factor);
        if alignment < f(0.985) {
            factor = f(factor
                - f(f(f(f(1. - alignment) * dt) * 6.) * f(if self.turning { 1.2 } else { 1. })));
        } else if factor < 1. {
            factor = f(f(dt * f(0.3)) + factor);
        }
        self.corner_factor = f(corner_low).max(factor.min(1.));
    }
}
pub(super) fn orient(
    direction: V,
    up: &mut V,
    matrix: &mut [f64; 9],
    distance: f64,
    direct: bool,
    mut ground: V,
) {
    let mut direction = direction.unit();
    if !direct {
        let previous = axis(matrix, 1).scale(-1.);
        direction = direction.scale(distance).add(previous).unit();
    }
    if direction.x != 0. || direction.y != 0. || direction.z != 1. && direction.z != -1. {
        if !ground.zero() {
            ground = ground.unit();
            *up = up.add(ground.scale(distance)).unit();
        }
        let backward = direction.scale(-1.);
        let right = backward.cross(*up).unit_copy();
        let normal = right.cross(backward).unit_copy();
        *matrix = basis(right, backward, normal);
    }
}
pub struct Collision {
    pub displacement: V,
    pub hard: bool,
    pub contacting: bool,
    pub deadline: u32,
    pub speed: f64,
    pub lateral_decay: f64,
}
pub fn resolve(
    s: &State,
    velocity: V,
    forward: V,
    contacting: bool,
    deadline: u32,
    roads: &[V],
    obstacles: &[(V, V)],
) -> Collision {
    let mut out = Collision {
        displacement: V::default(),
        hard: false,
        contacting,
        deadline,
        speed: s.speed,
        lateral_decay: s.lateral_decay,
    };
    let speed = velocity.length();
    if !(speed >= 0. && speed <= 100.) {
        return out;
    }
    for normal in roads {
        if !(normal.dot(velocity) < 0. && normal.z < f(0.65)) {
            continue;
        }
        out.contacting = false;
        out.deadline = 0;
        let mut direction = *normal;
        if out.displacement.y > direction.y || out.displacement.zero() {
            direction.y = 0.;
            out.displacement = direction.scale(0.5);
        }
        if (direction.dot(forward) < -0.7 || s.force_stop)
            && (out.displacement.y > direction.y || out.displacement.zero())
        {
            direction.y = 0.;
            out.displacement = direction;
            out.hard = true;
            out.speed = 0.;
            return out;
        }
    }
    for (normal, motion) in obstacles {
        let mut normal = *normal;
        let relative = if V::new(normal.x, normal.y, 0.).dot(V::new(motion.x, motion.y, 0.)) < -0.7
        {
            velocity
        } else {
            velocity.sub(motion.scale(f(1.618)))
        };
        if normal.dot(relative) < 0. && normal.z < f(0.65) {
            out.contacting = false;
            out.deadline = 0;
            normal.z = 0.;
            out.displacement = normal.scale(f(0.1));
            if normal.dot(forward) < -0.7 || s.force_stop {
                out.displacement = normal;
                out.hard = true;
                out.speed = 0.;
                return out;
            }
        }
    }
    out.lateral_decay = f(if s.grounded { 0.05 } else { 0.5 });
    out
}
pub(super) fn collision_delta(velocity: f64, other: f64, mass: f64) -> f64 {
    let restitution = f(0.1);
    let weight = f(mass);
    let resolved = f(f(f(f(100. - f(restitution * weight)) * velocity)
        + f(f(f(1. + restitution) * weight) * other))
        / f(100. + weight));
    f(resolved - velocity)
}
pub fn boxes_overlap(
    first: V,
    a: &[V; 3],
    half_a: [f64; 3],
    second: V,
    b: &[V; 3],
    half_b: [f64; 3],
) -> bool {
    let offset = second.sub(first);
    let rotation = a.map(|axis| b.map(|other| axis.dot(other)));
    let absolute = rotation.map(|row| row.map(f64::abs));
    let projected = a.map(|axis| axis.dot(offset));
    let mut parallel = false;
    for i in 0..3 {
        parallel |= absolute[i].iter().any(|v| *v > f(0.99999899));
        let radius = f(
            f(f(half_b[0] * absolute[i][0]) + f(half_b[1] * absolute[i][1]))
                + f(half_b[2] * absolute[i][2]),
        );
        if projected[i].abs() > f(half_a[i] + radius) {
            return false;
        }
    }
    for i in 0..3 {
        let radius = f(
            f(f(half_a[0] * absolute[0][i]) + f(half_a[1] * absolute[1][i]))
                + f(half_a[2] * absolute[2][i]),
        );
        if b[i].dot(offset).abs() > f(radius + half_b[i]) {
            return false;
        }
    }
    if parallel {
        return true;
    }
    for i in 0..3 {
        for j in 0..3 {
            let ni = (i + 1) % 3;
            let li = (i + 2) % 3;
            let nj = (j + 1) % 3;
            let lj = (j + 2) % 3;
            let distance =
                f(f(projected[li] * rotation[ni][j]) - f(projected[ni] * rotation[li][j])).abs();
            let ar = f(f(half_a[ni] * absolute[li][j]) + f(half_a[li] * absolute[ni][j]));
            let br = f(f(half_b[nj] * absolute[i][lj]) + f(half_b[lj] * absolute[i][nj]));
            if distance > f(ar + br) {
                return false;
            }
        }
    }
    true
}

impl State {
    pub fn presentation_quaternion(&self) -> openkart_simulation::kart_basis::Quaternion {
        let m = self.matrix;
        openkart_simulation::kart_basis::quaternion([
            [m[0], m[1], m[2]],
            [m[3], m[4], m[5]],
            [m[6], m[7], m[8]],
        ])
    }
}
