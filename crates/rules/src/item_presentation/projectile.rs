//! Projectile trajectory interpolation and item cube animation math.
//! Covers rocket, waterFly and waterBomb flights, moving UFOs, and item cube
//! anchors with explicit f32 float-store rounding boundaries.

pub type Vec3 = [f64; 3];
pub type Mat4 = [f64; 16];

#[inline]
pub fn fround(v: f64) -> f64 {
    v as f32 as f64
}

#[inline]
fn add(a: Vec3, b: Vec3) -> Vec3 {
    [
        fround(a[0] + b[0]),
        fround(a[1] + b[1]),
        fround(a[2] + b[2]),
    ]
}

#[inline]
fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [
        fround(a[0] - b[0]),
        fround(a[1] - b[1]),
        fround(a[2] - b[2]),
    ]
}

#[inline]
fn scale(a: Vec3, s: f64) -> Vec3 {
    [fround(a[0] * s), fround(a[1] * s), fround(a[2] * s)]
}

#[inline]
fn square_length(v: Vec3) -> f64 {
    v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
}

#[inline]
fn unit(v: Vec3) -> Vec3 {
    let length = fround(fround(square_length(v)).sqrt());
    [
        fround(v[0] / length),
        fround(v[1] / length),
        fround(v[2] / length),
    ]
}

#[inline]
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        fround(a[1] * b[2] - a[2] * b[1]),
        fround(a[2] * b[0] - a[0] * b[2]),
        fround(a[0] * b[1] - a[1] * b[0]),
    ]
}

#[inline]
pub fn mat4_position(m: &Mat4) -> Vec3 {
    [m[12], m[13], m[14]]
}

#[inline]
pub fn mat4_set_position(m: &mut Mat4, p: Vec3) {
    m[12] = p[0];
    m[13] = p[1];
    m[14] = p[2];
}

#[inline]
fn mat4_column(m: &Mat4, index: usize) -> Vec3 {
    [m[index * 4], m[index * 4 + 1], m[index * 4 + 2]]
}

#[inline]
fn flat_col1(m: &Mat4) -> Vec3 {
    let mut v = mat4_column(m, 1);
    v[2] = 0.0;
    if square_length(v) < 1e-12 {
        [0., 1., 0.]
    } else {
        unit(v)
    }
}

/// Ordered cubic Bézier path evaluation for item flight control points.
pub fn cubic_item_path(points: [Vec3; 4], t: f64, inverse: f64) -> Vec3 {
    let a = scale(scale(scale(points[3], t), t), t);
    let b = scale(scale(scale(scale(points[2], 3.0), inverse), t), t);
    let c = scale(scale(scale(scale(points[1], 3.0), inverse), inverse), t);
    let d = scale(scale(scale(points[0], inverse), inverse), inverse);
    add(add(add(d, c), b), a)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum FlightKind {
    Rocket,
    WaterFly,
    WaterBomb,
}

impl FlightKind {
    pub fn parse(s: &str) -> Result<Self, &'static str> {
        match s {
            "rocket" => Ok(Self::Rocket),
            "waterFly" => Ok(Self::WaterFly),
            "waterBomb" => Ok(Self::WaterBomb),
            _ => Err("Unknown item flight kind"),
        }
    }
}

/// Stateful projectile trajectory in client coordinates.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ItemFlightState {
    pub kind: FlightKind,
    pub at: f64,
    pub life: f64,
    pub matrix: Mat4,
    launch: Mat4,
    base: Vec3,
    start: Option<Vec3>,
    control: Option<Vec3>,
    destination: Option<Vec3>,
    last_rocket_tick: f64,
}

impl ItemFlightState {
    pub fn new(
        kind: FlightKind,
        at: f64,
        life: f64,
        source: Mat4,
        destination: Option<Vec3>,
    ) -> Result<Self, &'static str> {
        if !at.is_finite()
            || !life.is_finite()
            || life.fract() != 0.0
            || life <= 0.0
            || (kind == FlightKind::WaterFly && life <= 400.0)
            || !source.iter().all(|v| v.is_finite())
            || destination.is_some_and(|d| !d.iter().all(|v| v.is_finite()))
        {
            return Err("Invalid item flight");
        }
        let mut launch = source;
        if kind == FlightKind::WaterBomb {
            let p = sub(mat4_position(&source), scale(mat4_column(&source, 1), 2.0));
            mat4_set_position(&mut launch, p);
        }
        let mut matrix = launch;
        let base = mat4_position(&source);
        if kind == FlightKind::Rocket {
            mat4_set_position(&mut matrix, add(base, [0.0, 0.0, 1.0]));
        }
        Ok(Self {
            kind,
            at,
            life,
            matrix,
            launch,
            base,
            start: None,
            control: None,
            destination,
            last_rocket_tick: f64::NEG_INFINITY,
        })
    }

    /// Advance rocket on the race clock (idempotent for repeated ticks <= last_rocket_tick).
    pub fn update_rocket(&mut self, now: f64, target: Option<&Mat4>) -> Mat4 {
        if self.kind != FlightKind::Rocket || now <= self.last_rocket_tick {
            return self.matrix;
        }
        let result = self.update(now, &self.launch.clone(), target);
        self.last_rocket_tick = now;
        result
    }

    /// Core trajectory update for the current race-clock sample.
    pub fn update(&mut self, now: f64, source: &Mat4, target: Option<&Mat4>) -> Mat4 {
        self.update_with_launch(now, source, target, false)
    }

    pub(crate) fn update_with_launch(
        &mut self,
        now: f64,
        source: &Mat4,
        target: Option<&Mat4>,
        raised_fly_launch: bool,
    ) -> Mat4 {
        if !now.is_finite() || now < self.at {
            return self.matrix;
        }
        let elapsed = (now - self.at).trunc().min(self.life);
        match self.kind {
            FlightKind::WaterBomb => {
                let half = ((self.life as u32) >> 1) as f64;
                let point = if elapsed <= half {
                    Some(sub(
                        mat4_position(&self.launch),
                        scale(
                            mat4_column(&self.launch, 1),
                            fround(elapsed * fround(0.02) + 2.0),
                        ),
                    ))
                } else {
                    self.destination
                };
                if let Some(p) = point {
                    mat4_set_position(&mut self.matrix, p);
                }
            }
            FlightKind::Rocket => {
                let Some(target) = target else {
                    return self.matrix;
                };
                let previous = mat4_position(&self.matrix);
                let u = fround(elapsed / self.life);
                let target_pos = mat4_position(target);
                self.base = add(self.base, scale(scale(sub(target_pos, self.base), u), u));
                let height = fround(
                    ((-4.0 * 3.0) / self.life / self.life) * elapsed * (elapsed - self.life),
                );
                let point = add(self.base, [0.0, 0.0, fround(height + 1.0)]);
                let delta = sub(point, previous);
                if square_length(delta) > 0.01 {
                    let y = scale(unit(delta), -1.0);
                    // On final approach horizontal travel can round to zero
                    // in f32. A vertical tangent needs a different reference axis.
                    let side = cross(y, [0.0, 0.0, 1.0]);
                    let x = if square_length(side) < 1e-12 {
                        unit(cross(y, [0., 1., 0.]))
                    } else {
                        unit(side)
                    };
                    let z = unit(cross(x, y));
                    // Column-major basis matrix from the travel tangent and its perpendicular.
                    self.matrix = [
                        x[0], x[1], x[2], 0.0, y[0], y[1], y[2], 0.0, z[0], z[1], z[2], 0.0, 0.0,
                        0.0, 0.0, 1.0,
                    ];
                }
                mat4_set_position(&mut self.matrix, point);
            }
            FlightKind::WaterFly => {
                if elapsed < 400.0 {
                    // Both launches join the same path at 400 ms. The raised
                    // one uses a 500 ms divisor and single-precision products.
                    let height = if raised_fly_launch {
                        let q = (400.0 - elapsed) as f32 * 0.002;
                        f64::from(2.0 * (1.0 - q * q * q * q))
                    } else {
                        let raw = (400.0 - elapsed) * fround(0.0025);
                        let q = fround(raw);
                        fround(2.0 * (1.0 - raw * q * q * q))
                    };
                    mat4_set_position(
                        &mut self.matrix,
                        add(mat4_position(source), [0.0, 0.0, height]),
                    );
                } else if let Some(target) = target {
                    if self.start.is_none() {
                        let start = mat4_position(&self.matrix);
                        self.control = Some(sub(start, scale(flat_col1(&self.matrix), 200.0)));
                        self.start = Some(start);
                    }
                    let t = elapsed - 400.0;
                    let life = self.life - 400.0;
                    let u = fround(t / life);
                    let q = fround(u * u);
                    let r = fround(1.0 - u * u);
                    let end = mat4_position(target);
                    let ctrl = sub(end, scale(flat_col1(target), 50.0));
                    let point = cubic_item_path(
                        [self.start.unwrap(), self.control.unwrap(), ctrl, end],
                        q,
                        r,
                    );
                    let height = fround(((-4.0 * 5.0) / life / life) * t * (t - life));
                    mat4_set_position(&mut self.matrix, add(point, [0.0, 0.0, height]));
                }
            }
        }
        self.matrix
    }
}

/// Moving UFO state whose translation tracks its target player.
#[derive(Clone, Debug)]
pub struct MovingUfoState {
    pub event_id: u32,
    pub target_player: String,
    pub position: Vec3,
    pub at: f64,
    pub until: f64,
    elapsed: f64,
}

impl MovingUfoState {
    pub fn new(
        event_id: u32,
        target_player: String,
        position: Vec3,
        at: f64,
        until: f64,
    ) -> Result<Self, &'static str> {
        if !position.iter().all(|v| v.is_finite()) || !at.is_finite() || !until.is_finite() {
            return Err("Invalid native moving UFO");
        }
        Ok(Self {
            event_id,
            target_player,
            position,
            at,
            until,
            elapsed: 0.0,
        })
    }

    pub fn update(&mut self, now: f64, target: Vec3) -> Vec3 {
        let elapsed = (now - self.at).trunc().max(0.0);
        let delta = elapsed - self.elapsed;
        if delta <= 0.0 {
            return self.position;
        }
        let p = self.position;
        let v = [
            fround(target[0] - p[0]),
            fround(target[1] - p[1]),
            fround(target[2] - p[2]),
        ];
        let distance = fround(fround(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt());
        if distance > 0.0 {
            let direction = [
                fround(v[0] / distance),
                fround(v[1] / distance),
                fround(v[2] / distance),
            ];
            let speed = fround(fround(0.025) + distance * fround(0.0001));
            let cross_xy = [direction[1], -direction[0], 0.0];
            let length =
                fround(fround(cross_xy[0] * cross_xy[0] + cross_xy[1] * cross_xy[1]).sqrt());
            let bucket = (elapsed / 500.0).floor() as i64;
            const SIGNS: [i32; 9] = [0, 1, 1, 0, 0, 1, 1, 0, 0];
            let lateral = if bucket > 8 || bucket < 0 {
                1.0
            } else if SIGNS[bucket as usize] == 0 {
                -1.0
            } else {
                1.0
            };
            for axis in 0..3 {
                let forward = fround(fround(direction[axis] * speed) * fround(delta));
                let side = if length != 0.0 {
                    fround(
                        fround(fround(fround(cross_xy[axis] / length) * lateral) * fround(0.005))
                            * fround(delta),
                    )
                } else {
                    0.0
                };
                self.position[axis] = fround(self.position[axis] + fround(forward + side));
            }
        }
        self.elapsed = elapsed;
        self.position
    }
}

/// Item cube anchor rotation matrix in client coordinates.
#[allow(dead_code)]
pub fn item_cube_anchor(position: Vec3, now: f64) -> Mat4 {
    let ticks = (now.trunc() as i64 as u32) % 4000;
    let angle = fround((ticks as f64) * 0.0005000000237487257 * 3.141592025756836);
    let cosine = fround(angle.cos());
    let sine = fround(angle.sin());
    // Column-major rotation matrix matching the item cube anchor layout.
    [
        cosine,
        sine,
        0.0,
        0.0,
        -sine,
        cosine,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        position[0],
        position[1],
        position[2],
        1.0,
    ]
}

/// Infected/pumpkin PostAffect ARGB color pulse.
#[allow(dead_code)]
pub fn devil_color(now: f64, at: f64) -> u32 {
    let diff = (now.trunc() as i64).wrapping_sub(at.trunc() as i64) as u32;
    let step = (diff % 1024) / 3;
    let alpha = 84 + if step > 171 { 342 - step } else { step };
    (alpha << 24) | 0xaa00aa
}

#[allow(dead_code)]
pub fn infected_post_color(now: f64, at: f64, pumpkin: bool) -> u32 {
    (devil_color(now, at) & 0xff000000) | if pumpkin { 0xdd720a } else { 0x0add0a }
}
