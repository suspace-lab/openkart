//! MorphController ordered f32 position accumulation and retained UV blends.
use crate::{
    actor_math::{f, Reader},
    world_animation::Controller,
    asset::geometry::Geometry,
};
#[derive(Clone)]
pub struct Morph {
    pub geometry: usize,
    channel: usize,
    weights: Vec<Controller>,
    targets: Vec<Vec<f64>>,
    last: Option<u32>,
}
impl Morph {
    pub fn read(r: &mut Reader, geometries: &mut [Geometry]) -> Result<Self, &'static str> {
        let geometry = r.index(geometries.len())?;
        let channel = r.count(1)?;
        let n = r.count(256)?;
        let mut weights = vec![];
        let mut targets = vec![];
        let size = if channel == 0 { 3 } else { 2 };
        for _ in 0..n {
            let len = r.count(400017)?;
            let mut values = vec![];
            for _ in 0..len {
                values.push(r.take()?);
            }
            weights.push(Controller::parse(&values)?);
            let len = r.count(2_000_000)?;
            if len != geometries[geometry].vertices.len() / 9 * size {
                return Err("Morph target geometry mismatch");
            }
            let mut target = vec![];
            for _ in 0..len {
                target.push(r.take()?);
            }
            targets.push(target);
        }
        geometries[geometry].dynamic = true;
        Ok(Self {
            geometry,
            channel,
            weights,
            targets,
            last: None,
        })
    }
    pub fn frame(&mut self, time: u32, g: &mut Geometry) -> Result<(), &'static str> {
        if self.last == Some(time) {
            return Ok(());
        }
        self.last = Some(time);
        let size = if self.channel == 0 { 3 } else { 2 };
        if self.channel == 0 {
            for v in g.vertices.chunks_exact_mut(9) {
                v[..3].fill(0.);
            }
        }
        for (controller, target) in self.weights.iter_mut().zip(&self.targets) {
            let weight = controller.update(time)?;
            let retained = f(1. - weight);
            for (i, v) in target.iter().enumerate() {
                let at = i / size * 9 + i % size + if self.channel == 0 { 0 } else { 3 };
                let old = g.vertices[at] as f64;
                g.vertices[at] = if self.channel == 0 {
                    f(old + f(*v * weight)) as f32
                } else {
                    f(f(*v * weight) + f(old * retained)) as f32
                };
            }
        }
        Ok(())
    }
    pub fn command(
        &mut self,
        op: u32,
        time: u32,
        arg: f64,
        g: &mut Geometry,
    ) -> Result<(), &'static str> {
        if op == 3 {
            self.frame(time, g)?;
        }
        for c in &mut self.weights {
            c.command(op, time, arg)?;
        }
        if op <= 1 {
            self.last = None;
        }
        Ok(())
    }
    pub fn reset(&mut self, time: u32) -> Result<(), &'static str> {
        self.last = None;
        for c in &mut self.weights {
            c.command(0, time, 0.)?;
        }
        Ok(())
    }
}
// Optimization note (actor-morph-compute): retain ordered accumulation and UV history
// instead of parallel reductions/GPU compute. Gain NOT_MEASURED; prove zero,
// signed weights, repeat/reverse times, reset, bounds and image/full-frame A/B.

impl Morph {
    pub(crate) fn instance_geometry(&mut self, geometry: usize) {
        self.geometry = geometry;
    }
}
