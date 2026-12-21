//! Existing checkpoint transfer eligibility/geometry using shared core queries.
use openkart_simulation::app_runtime as core;
use serde::Deserialize;
type Result<T> = std::result::Result<T, &'static str>;
fn f(v: f64) -> f64 {
    v as f32 as f64
}
type V = [f64; 3];
pub(crate) use crate::number_math::hypot3 as number_hypot3;

fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| f(a[i] + b[i]))
}
fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| f(a[i] - b[i]))
}
fn scale(a: V, b: f64) -> V {
    a.map(|v| f(v * b))
}
fn dot(a: V, b: V) -> f64 {
    f(f(f(a[0] * b[0]) + f(a[1] * b[1])) + f(a[2] * b[2]))
}
// PARITY-LOCK(transfer-number-hypot): preserve Number hypot normalization; Rust
// sqrt/SIMD/FMA replacement needs transfer eligibility/corner oracle and CPU A/B,
// including signed zero and near-boundary rejection. NOT_MEASURED.
fn unit(a: V) -> Option<V> {
    let length = number_hypot3(a[0], a[1], a[2]);
    (length.is_finite() && length > 0.).then(|| a.map(|v| f(v / length)))
}
fn get<K: core::Kernel>(
    kernel: &mut K,
    domain: u32,
    kind: u32,
    id: u32,
    offset: usize,
    count: usize,
) -> Result<Vec<f64>> {
    kernel.buffer(domain, kind, id, offset, count, None)
}
fn put<K: core::Kernel>(
    kernel: &mut K,
    domain: u32,
    kind: u32,
    id: u32,
    offset: usize,
    v: &[f64],
) -> Result<()> {
    kernel
        .buffer(domain, kind, id, offset, v.len(), Some(v))
        .map(|_| ())
}
fn query<K: core::Kernel>(kernel: &mut K, op: u32, actor: u32) -> Result<i32> {
    let value = kernel.track_query(op, actor);
    if value < 0 {
        Err("Native transfer route rejected")
    } else {
        Ok(value)
    }
}
#[derive(Clone, Deserialize)]
pub struct Envelope {
    min: V,
    max: V,
}
#[derive(Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Bindings {
    #[serde(default)]
    pub dynamic_ids: Vec<u32>,
    #[serde(default)]
    pub envelopes: Vec<Envelope>,
    #[serde(default)]
    pub unsupported_envelope: bool,
}
#[derive(Clone)]
struct Hit {
    position: V,
    normal: V,
    rail: bool,
}
impl Bindings {
    fn ray<K: core::Kernel>(&self, kernel: &mut K, origin: V, direction: V) -> Result<Option<Hit>> {
        let Some(hit) = kernel
            .static_ray(origin, direction)
            .map_err(|_| "Native transfer road ray")?
        else {
            return Ok(None);
        };
        let fraction = hit.fraction;
        for id in &self.dynamic_ids {
            if kernel
                .dynamic_ray(*id, origin, direction)
                .map_err(|_| "Native transfer dynamic ray")?
                .is_some_and(|value| value.fraction <= fraction)
            {
                return Ok(None);
            }
        }
        let id = hit.triangle;
        let normal = hit.normal;
        let descriptor = get(kernel, 2, 1, 0, id * 4, 1)?[0] as usize;
        let rail = get(kernel, 2, 2, 0, descriptor * 12 + 3, 1)?[0] != 0.;
        Ok(Some(Hit {
            position: add(origin, scale(direction, fraction)),
            normal,
            rail,
        }))
    }
    fn safe<K: core::Kernel>(
        &self,
        kernel: &mut K,
        position: V,
        forward: V,
        shape: [f64; 3],
    ) -> Result<Option<[f64; 9]>> {
        let Some(hit) = self.ray(
            kernel,
            [position[0], position[1] + 1., position[2]],
            [0., -3., 0.],
        )?
        else {
            return Ok(None);
        };
        if hit.normal[1] < 0.8 || hit.rail {
            return Ok(None);
        }
        let ground = hit.position;
        let (Some(up), Some(initial)) = (unit(hit.normal), unit(forward)) else {
            return Ok(None);
        };
        let Some(direction) = unit(sub(initial, scale(up, dot(initial, up)))) else {
            return Ok(None);
        };
        let Some(right) = unit([
            direction[1] * up[2] - direction[2] * up[1],
            direction[2] * up[0] - direction[0] * up[2],
            direction[0] * up[1] - direction[1] * up[0],
        ]) else {
            return Ok(None);
        };
        let axes = [right, direction, up];
        let boxes = [
            (
                add(ground, scale(up, f(shape[2] / 2. + 0.02))),
                [shape[0], shape[1], shape[2] / 2.],
            ),
            (
                add(ground, scale(up, f(shape[2]))),
                [
                    f(shape[0]),
                    f(shape[1]),
                    f(f(0.699999988079071) * f(shape[2])),
                ],
            ),
        ];
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        for (center, half) in boxes {
            for axis in 0..3 {
                let radius = axes
                    .iter()
                    .enumerate()
                    .map(|(i, v)| v[axis].abs() * half[i])
                    .sum::<f64>();
                min[axis] = min[axis].min(center[axis] - radius - 0.05);
                max[axis] = max[axis].max(center[axis] + radius + 0.05);
            }
        }
        min[1] -= 1.;
        if self.unsupported_envelope
            || self
                .envelopes
                .iter()
                .any(|bounds| (0..3).all(|i| min[i] <= bounds.max[i] && max[i] >= bounds.min[i]))
        {
            return Ok(None);
        }
        for (center, half) in boxes {
            let mut q = center.to_vec();
            for axis in axes {
                q.extend(axis);
            }
            q.extend(half);
            let values: [f64; 15] = q.try_into().unwrap();
            for normal in kernel
                .static_contacts(&values)
                .map_err(|_| "Native transfer wall query")?
            {
                if dot(normal, up) < 0.8 {
                    return Ok(None);
                }
            }
            for id in &self.dynamic_ids {
                if !kernel
                    .dynamic_contacts(*id, &values)
                    .map_err(|_| "Native transfer obstacle query")?
                    .is_empty()
                {
                    return Ok(None);
                }
            }
        }
        for side in [-1., 1.] {
            for end in [-1., 1.] {
                let corner = add(
                    add(ground, scale(right, shape[0] * side)),
                    scale(direction, shape[1] * end),
                );
                let Some(hit) = self.ray(
                    kernel,
                    [corner[0], corner[1] + 0.5, corner[2]],
                    [0., -1., 0.],
                )?
                else {
                    return Ok(None);
                };
                if hit.normal[1] < 0.8 || (hit.position[1] - corner[1]).abs() > 0.25 || hit.rail {
                    return Ok(None);
                }
            }
        }
        Ok(Some([
            ground[0],
            ground[1],
            ground[2],
            direction[0],
            direction[1],
            direction[2],
            up[0],
            up[1],
            up[2],
        ]))
    }
    pub fn next_checkpoint_kernel<K: core::Kernel>(
        &self,
        kernel: &mut K,
        actor: u32,
        shape: [f64; 3],
    ) -> Result<Option<[f64; 9]>> {
        if shape.iter().any(|v| !v.is_finite() || *v <= 0.) {
            return Ok(None);
        }
        if query(kernel, 15, actor)? != 0 {
            return Ok(None);
        }
        let route = get(kernel, 3, 6, actor, 0, 9)?;
        put(kernel, 3, 5, 0, 0, &[route[0]])?;
        query(kernel, 14, actor)?;
        let out = get(kernel, 3, 5, 0, 10, 2)?;
        if out[1] != 0. {
            return Ok(None);
        }
        let next = out[0] as u32;
        let current = get(kernel, 3, 0, 0, route[0] as usize * 8, 8)?;
        let edge = get(kernel, 3, 3, 0, current[3] as usize * 2, 2)?;
        let section = get(kernel, 3, 0, 0, next as usize * 8, 8)?;
        let initial = get(kernel, 3, 1, 0, section[1] as usize * 9, 9)?;
        let Some(forward) = unit(initial[3..6].try_into().unwrap()) else {
            return Ok(None);
        };
        let position = add(
            initial[..3].try_into().unwrap(),
            scale(forward, f(shape[1] + 0.2)),
        );
        let Some(frame) = self.safe(kernel, position, forward, shape)? else {
            return Ok(None);
        };
        let gate = get(kernel, 3, 2, 0, edge[1] as usize * 22, 22)?;
        if dot(
            sub(
                frame[..3].try_into().unwrap(),
                gate[..3].try_into().unwrap(),
            ),
            gate[18..21].try_into().unwrap(),
        ) <= 0.
        {
            return Ok(None);
        }
        let front = add(frame[..3].try_into().unwrap(), scale(forward, shape[1]));
        let outgoing = get(
            kernel,
            3,
            3,
            0,
            section[3] as usize * 2,
            section[4] as usize * 2,
        )?;
        for edge in outgoing.chunks_exact(2) {
            let mut io = vec![edge[1]];
            io.extend(&initial[..3]);
            io.extend(front);
            put(kernel, 3, 5, 0, 0, &io)?;
            query(kernel, 11, actor)?;
            if get(kernel, 3, 5, 0, 10, 1)?[0] != 0. {
                return Ok(None);
            }
        }
        // Original prepare/commit rechecks the geometry before publishing route.
        let Some(frame) = self.safe(
            kernel,
            frame[..3].try_into().unwrap(),
            frame[3..6].try_into().unwrap(),
            shape,
        )?
        else {
            return Ok(None);
        };
        let mut io = vec![next as f64, 1., 0., 0.];
        io.extend(&frame[..3]);
        io.extend([1., 0., 0.]);
        put(kernel, 3, 5, 0, 0, &io)?;
        query(kernel, 8, actor)?;
        Ok(Some(frame))
    }
}
