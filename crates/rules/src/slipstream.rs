//! Multiplayer drafting. Sample each car once per step, then give each follower
//! the other cars' trails from that same step. The race owns roster and clock.
const SAMPLE_SPACING: f32 = 6.;
const HIT_RADIUS: f32 = 6.;
const RANGE: f32 = 50.;
const MIN_SPEED_KMH: f32 = 100.;
const CHARGE_MS: u32 = 2500;
const COOLDOWN_MS: u32 = 3000;

type Point = [f32; 3];

fn difference(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}

fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length(v: Point) -> f32 {
    dot(v, v).sqrt()
}

/// One car's current pose and newest-first history. Clear on roster replacement.
#[derive(Clone, Debug, Default)]
pub struct Trail {
    position: Point,
    forward: Point,
    locked: bool,
    points: [Point; 5],
    count: usize,
}

impl Trail {
    /// Record movement even while driving is locked or another trail is hit.
    pub fn sample(&mut self, position: Point, forward: Point, locked: bool) {
        if !position.iter().chain(&forward).all(|x| x.is_finite()) {
            *self = Self::default();
            return;
        }
        self.position = position;
        self.forward = forward;
        self.locked = locked;
        if self.count == 0 || length(difference(position, self.points[0])) > SAMPLE_SPACING {
            self.count = (self.count + 1).min(self.points.len());
            self.points.copy_within(..self.count - 1, 1);
            self.points[0] = position;
        }
    }

    fn contains(&self, position: Point) -> bool {
        let ahead = difference(self.position, position);
        if self.locked || self.count < 2 || length(ahead) > RANGE {
            return false;
        }
        for (index, &sample) in self.points[..self.count].iter().enumerate() {
            if length(difference(sample, position)) < HIT_RADIUS {
                // A rejected newest hit cannot fall through to an older point.
                return index != 0 || dot(ahead, self.forward) >= 0.;
            }
        }
        false
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Follower {
    pub position: Point,
    /// World velocity in metres per second, including the vertical component.
    pub velocity: Point,
    pub locked: bool,
    pub duration_ms: u32,
    pub multiplier: f32,
}

/// The physics multiplier changes on this step. The HUD reads the burst
/// state on entry, including the first step beyond its deadline.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Output {
    pub scale: f32,
    pub charging: bool,
    pub hud_active: bool,
}

impl Output {
    pub fn is_idle(&self) -> bool {
        *self == Self::default()
    }

    pub fn is_valid(&self) -> bool {
        self.scale.is_finite()
            && self.scale > 0.
            && !(self.charging && self.hud_active)
            && (self.scale == 1. || self.charging || self.hud_active)
    }
}

impl Default for Output {
    fn default() -> Self {
        Self {
            scale: 1.,
            charging: false,
            hud_active: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Slipstream {
    Cooldown(u32),
    Charging(u32),
    Burst(u32),
}

impl Default for Slipstream {
    fn default() -> Self {
        Self::Cooldown(0)
    }
}

impl Slipstream {
    /// Use the same monotonic millisecond clock for every car, including
    /// the initial cooldown. A new race starts with fresh trails and timers.
    pub fn advance<'a>(
        &mut self,
        now: u32,
        driver: Follower,
        others: impl IntoIterator<Item = &'a Trail>,
    ) -> Output {
        let mut out = Output::default();
        if driver.duration_ms == 0 || !driver.multiplier.is_finite() || driver.multiplier <= 0. {
            *self = Self::default();
            return out;
        }
        match *self {
            Self::Burst(start) => {
                out.hud_active = true;
                if now > start.saturating_add(driver.duration_ms) {
                    *self = Self::Cooldown(now);
                } else {
                    out.scale = driver.multiplier;
                }
                return out;
            }
            Self::Cooldown(end) if now < end.saturating_add(COOLDOWN_MS) => return out,
            _ => {}
        }
        let speed_kmh = length(driver.velocity) * 3.6;
        if driver.locked
            || !speed_kmh.is_finite()
            || speed_kmh < MIN_SPEED_KMH
            || !others
                .into_iter()
                .any(|trail| trail.contains(driver.position))
        {
            *self = Self::default();
            return out;
        }
        out.charging = true;
        match *self {
            Self::Charging(start) if now > start.saturating_add(CHARGE_MS) => {
                *self = Self::Burst(now);
                out.scale = driver.multiplier;
            }
            Self::Charging(_) => {}
            _ => *self = Self::Charging(now),
        }
        out
    }
}

#[cfg(test)]
mod tests;
