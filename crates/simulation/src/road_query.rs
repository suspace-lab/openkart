use crate::{World, V};

impl World {
    pub(crate) fn simulation_contacts(
        &mut self,
        values: &[f64],
        mut consume: impl FnMut([f64; 3]),
    ) -> Result<(), i32> {
        self.input[..15].copy_from_slice(&values[..15]);
        let code = self.obb();
        if code != 0 {
            return Err(code);
        }
        for i in 0..self.output[0] as usize {
            let id = self.output[i + 1] as usize;
            consume(crate::v(&self.geometry.triangles, id * 12 + 9));
        }
        Ok(())
    }
    pub(crate) fn simulation_normals(
        &mut self,
        values: &[f64],
        output: &mut [V],
    ) -> Result<usize, i32> {
        let mut count = 0;
        let mut overflow = false;
        self.simulation_contacts(values, |normal| {
            if count < output.len() {
                output[count] = normal;
                count += 1;
            } else {
                overflow = true;
            }
        })?;
        if overflow {
            Err(-22)
        } else {
            Ok(count)
        }
    }
    /// Same input/output scratch publication and ordered selector as ABI rays.
    pub(crate) fn simulation_ray(
        &mut self,
        origin: [f64; 3],
        direction: [f64; 3],
        walls: bool,
    ) -> Result<Option<(usize, f64, [f64; 3])>, i32> {
        self.input[..3].copy_from_slice(&origin);
        self.input[3..6].copy_from_slice(&direction);
        self.input[6] = if walls { 1. } else { 0. };
        let code = self.rays(1);
        if code != 0 {
            return Err(code);
        }
        let id = self.output[0];
        Ok(if id < 0. {
            None
        } else {
            let id = id as usize;
            Some((
                id,
                self.output[1],
                crate::v(&self.geometry.triangles, id * 12 + 9),
            ))
        })
    }
}
// Static and vehicle road queries share the ordered grid traversal, scratch
// publication and f32 rounding boundaries. Batched or SIMD queries must keep
// exact hit/tie identifiers, input/output aliasing, failed rays and accumulated
// drift and vehicle trajectories.
