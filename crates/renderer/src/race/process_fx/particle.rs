//! Explicit ReEnchant API. No implicit World tick activates the hidden owner.
use super::{error, f, uint};
use crate::RuntimeError;
pub type SharedParticle = std::sync::Arc<std::sync::Mutex<Particle>>;
pub fn converge(v: &[f64]) -> Vec<f64> {
    let get = |i| v.get(i).copied().unwrap_or(0.);
    let current = [get(0), get(1), get(2)];
    let target = [get(3), get(4), get(5)];
    let [x, y, z] = std::array::from_fn::<_, 3, _>(|i| f(target[i] - current[i]));
    let residual = f(f(f(x * x) + f(y * y)) + f(z * z));
    let done = residual < get(7);
    let step = f(get(6));
    let next = if done {
        target
    } else {
        std::array::from_fn(|i| f(current[i] + f([x, y, z][i] * step)))
    };
    vec![next[0], next[1], next[2], residual, done as u8 as f64]
}
pub fn enabled(v: &[f64]) -> Vec<f64> {
    let grade = v.first().copied().unwrap_or(f64::NAN);
    let active = v.get(1).copied().unwrap_or(0.) != 0.;
    let level = v.get(2).copied().unwrap_or(f64::NAN);
    vec![
        (if grade == 9. {
            level.is_finite() && level.fract() == 0. && (1. ..=5.).contains(&level)
        } else {
            active && grade.is_finite() && grade.fract() == 0. && (0. ..=8.).contains(&grade)
        }) as u8 as f64,
    ]
}
#[test]
fn opening_particle_shrinks_once_per_frame_and_retries() {
    let mut particle = Particle::new(&[1.]).unwrap();
    particle.advance_opening(1, 0, false).unwrap();
    assert!(particle.visible());
    for tick in 1..=72 {
        particle.advance_opening(1, tick, true).unwrap();
        let scale = particle.opening_scale().unwrap();
        assert!((scale - 0.95_f64.powi(tick as i32)).abs() < 0.000001);
        particle.advance_opening(1, tick, true).unwrap();
        assert_eq!(particle.opening_scale(), Some(scale));
        assert!(particle.visible());
    }
    particle.advance_opening(1, 73, true).unwrap();
    assert!(!particle.visible());
    assert_eq!(particle.state[3], 0.);
    particle.advance_opening(2, 73, false).unwrap();
    assert!(particle.visible());
    assert_eq!(particle.opening_scale(), Some(1.));
}

pub struct Particle {
    state: [f64; 10],
    present: bool,
    bases: Vec<[f64; 16]>,
    sampled: Option<u32>,
    published_visible: bool,
    scratch_scale: [f64; 3],
    publication: Publication,
    opening_generation: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Publication {
    Automatic,
    ExplicitCamera,
    Resident,
}

impl Particle {
    pub(crate) fn opening_scale(&self) -> Option<f64> {
        self.opening_generation.map(|_| self.state[4])
    }

    pub(crate) fn advance_opening(
        &mut self,
        generation: u32,
        time: u32,
        shrinking: bool,
    ) -> Result<(), RuntimeError> {
        if self.opening_generation != Some(generation)
            || self.sampled.is_some_and(|last| time < last)
        {
            self.command(4, &[])?;
            self.command(1, &[0., 1.])?;
            self.publication = Publication::Resident;
            self.opening_generation = Some(generation);
        } else if self.sampled == Some(time) || !self.visible() {
            return Ok(());
        }
        self.sampled = Some(time);
        if shrinking {
            self.command(1, &[0., 0.])?;
            if self.command(3, &[])?.get(1) == Some(&1.) {
                self.command(5, &[])?;
                self.command(6, &[])?;
            }
        }
        self.command(13, &[])?;
        Ok(())
    }

    pub fn visible(&self) -> bool {
        self.published_visible
    }
    pub fn frame(&self) -> (bool, Option<u32>) {
        (self.visible(), self.sampled)
    }
    pub fn graphics_auto(&self) -> bool {
        self.publication == Publication::Automatic
    }
    pub fn resident_hierarchy(&self) -> bool {
        self.publication == Publication::Resident
    }
    pub fn new(v: &[f64]) -> Result<Self, RuntimeError> {
        if v.is_empty() || (v.len() - 1) % 16 != 0 {
            return Err(error("Particle root matrix packet"));
        }
        Ok(Self {
            state: [0., 1., 0., 0., 1., 1., 1., 0., 0., 0.],
            present: v[0] != 0.,
            bases: v[1..]
                .chunks_exact(16)
                .map(|a| a.try_into().unwrap())
                .collect(),
            sampled: None,
            published_visible: false,
            scratch_scale: [0.; 3],
            publication: Publication::Automatic,
            opening_generation: None,
        })
    }
    fn state(&self) -> Vec<f64> {
        let mut v = self.state.to_vec();
        v.push(self.published_visible as u8 as f64);
        v
    }
    pub fn command(&mut self, op: u32, v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
        let get = |i| v.get(i).copied().unwrap_or(0.);
        Ok(match op {
            0 => self.state(),
            1 => {
                let active = get(1) != 0.;
                let changed = active != (self.state[0] != 0.);
                self.state[0] = active as u8 as f64;
                if changed {
                    self.state[4..7].fill(1.);
                    if active {
                        self.state[3] = 0.;
                        self.state[2] = self.present as u8 as f64;
                    } else {
                        self.state[3] = (self.present && self.state[2] != 0.) as u8 as f64;
                    }
                }
                let mut out = vec![
                    uint(get(0)) as f64,
                    (changed && active) as u8 as f64,
                    changed as u8 as f64,
                ];
                out.extend(self.state());
                out
            }
            2 => vec![
                ((self.state[0] != 0. || self.state[3] != 0.)
                    && self.present
                    && self.state[2] != 0.) as u8 as f64,
            ],
            3 => {
                if self.state[3] == 0. {
                    vec![0.]
                } else {
                    let mut a = self.state[4..10].to_vec();
                    a.extend([f(0.05), f(0.002)]);
                    let next = converge(&a);
                    self.state[4..7].copy_from_slice(&next[..3]);
                    let mut out = vec![1., next[4]];
                    out.extend(self.state());
                    out
                }
            }
            4 => {
                self.state[0] = 0.;
                self.state[2] = 0.;
                self.state[3] = 0.;
                self.state[4..7].fill(1.);
                let mut out = vec![uint(get(0)) as f64];
                out.extend(self.state());
                out
            }
            5 => {
                self.state[3] = 0.;
                self.state()
            }
            6 => {
                self.state[2] = 0.;
                self.state()
            }
            7 => {
                self.state[1] = get(0);
                self.state()
            }
            8 => {
                let mut scale = [
                    get(0),
                    get(1),
                    if v.get(3).copied().unwrap_or(1.) != 0. {
                        get(2)
                    } else {
                        self.scratch_scale[2]
                    },
                ];
                let mut out = Vec::with_capacity(self.bases.len() * 16);
                for base in &self.bases {
                    let (position, rotation, authored) = decompose(*base);
                    for i in 0..3 {
                        scale[i] = authored[i] * scale[i];
                    }
                    out.extend(crate::actor_math::compose_number(position, rotation, scale));
                }
                if let Some(base) = self.bases.last() {
                    self.scratch_scale = scale;
                    let (position, rotation, authored) = decompose(*base);
                    out.extend(position);
                    out.extend(rotation);
                    out.extend(authored);
                    out.extend(scale);
                }
                out
            }
            9 => {
                let i = get(0) as usize;
                if i >= 10 {
                    return Err(error("Particle state field"));
                }
                self.state[i] = get(1);
                self.state()
            }
            10 => {
                if v.len() != 6 {
                    return Err(error("Particle scale state"));
                }
                self.state[4..10].copy_from_slice(v);
                vec![]
            }
            11 => {
                self.sampled = Some(uint(get(0)));
                vec![]
            }
            12 => vec![
                self.visible() as u8 as f64,
                self.sampled.is_some() as u8 as f64,
                self.sampled.unwrap_or(0) as f64,
            ],
            13 => {
                self.published_visible = self.state[1] != 0. && self.state[2] != 0.;
                vec![self.published_visible as u8 as f64]
            }
            14 => {
                self.publication = match get(0) {
                    0. => Publication::Automatic,
                    1. => Publication::ExplicitCamera,
                    2. => Publication::Resident,
                    _ => return Err(error("Unknown particle publication mode")),
                };
                vec![self.graphics_auto() as u8 as f64]
            }
            _ => return Err(error("Unknown particle modification operation")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resident_hierarchy_uses_the_view_camera_without_changing_the_particle_clock() {
        let mut particle = Particle::new(&[1.]).unwrap();
        particle.command(1, &[120., 1.]).unwrap();
        particle.command(13, &[]).unwrap();
        particle.command(11, &[136.]).unwrap();
        assert!(particle.graphics_auto());
        assert!(!particle.resident_hierarchy());

        particle.command(14, &[1.]).unwrap();
        assert!(!particle.graphics_auto());
        assert!(!particle.resident_hierarchy());

        particle.command(14, &[2.]).unwrap();
        assert!(!particle.graphics_auto());
        assert!(particle.resident_hierarchy());
        assert_eq!(particle.frame(), (true, Some(136)));

        particle.command(14, &[0.]).unwrap();
        assert!(particle.graphics_auto());
        assert!(!particle.resident_hierarchy());
    }
}
fn decompose(m: [f64; 16]) -> ([f64; 3], [f64; 4], [f64; 3]) {
    let len = |i: usize| ((m[i] * m[i] + m[i + 1] * m[i + 1]) + m[i + 2] * m[i + 2]).sqrt();
    let mut sx = len(0);
    let sy = len(4);
    let sz = len(8);
    let [t, n, r, s, a, o, c, l, f, h, d, g, mm, b, u, z] = [
        m[0], m[4], m[8], m[12], m[1], m[5], m[9], m[13], m[2], m[6], m[10], m[14], m[3], m[7],
        m[11], m[15],
    ];
    let det = mm * (((((s * c * h - r * l * h) - s * o * d) + n * l * d) + r * o * g) - n * c * g)
        + b * (((((t * c * g - t * l * d) + s * a * d) - r * a * g) + r * l * f) - s * c * f)
        + u * (((((t * l * h - t * o * g) - s * a * h) + n * a * g) + s * o * f) - n * l * f)
        + z * (((((-r * o * f - t * c * h) + t * o * d) + r * a * h) - n * a * d) + n * c * f);
    if det < 0. {
        sx = -sx;
    }
    let mut normalized = m;
    for (start, scale) in [(0, sx), (4, sy), (8, sz)] {
        let inv = 1. / scale;
        for i in start..start + 3 {
            normalized[i] *= inv;
        }
    }
    (
        [m[12], m[13], m[14]],
        crate::actor_math::quaternion_number(normalized),
        [sx, sy, sz],
    )
}
// PARITY-LOCK(particle-affine-number): exact pinned Three decompose/compose and
// cumulative alias scaling preserve mirrored/sheared/singular root behavior.
// glam/SIMD optimization NOT_MEASURED; require signed-zero, NaN, two-root alias,
// thrown-controller journal, raw attachment images and CPU A/B before changing.
