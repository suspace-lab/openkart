//! Camera facts passed between view phases without a positional wire packet.
#[derive(Clone, Copy, Debug)]
pub struct ViewCamera {
    pub projection: [f64; 16],
    pub view: [f64; 16],
    pub world: [f64; 16],
    pub frustum: [f64; 4],
    pub occlusion: f64,
}
impl ViewCamera {
    pub fn decode(values: &[f64]) -> Result<Self, &'static str> {
        if values.len() != 53 || values.iter().any(|v| !v.is_finite()) {
            return Err("Invalid map camera/time");
        }
        Ok(Self {
            projection: values[..16].try_into().unwrap(),
            view: values[16..32].try_into().unwrap(),
            world: values[32..48].try_into().unwrap(),
            frustum: values[48..52].try_into().unwrap(),
            occlusion: values[52],
        })
    }
    /// Round-trip observation for the camera wire-boundary test.
    #[cfg(test)]
    pub fn words(self) -> [f64; 53] {
        let mut words = [0.; 53];
        words[..16].copy_from_slice(&self.projection);
        words[16..32].copy_from_slice(&self.view);
        words[32..48].copy_from_slice(&self.world);
        words[48..52].copy_from_slice(&self.frustum);
        words[52] = self.occlusion;
        words
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_boundary_preserves_every_word_and_rejects_invalid_shape() {
        let mut words: [f64; 53] = std::array::from_fn(|i| i as f64);
        words[17] = -0.;
        let c = ViewCamera::decode(&words).unwrap();
        assert_eq!(c.frustum, [48., 49., 50., 51.]);
        for (a, b) in words.iter().zip(c.words()) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
        assert!(ViewCamera::decode(&words[..52]).is_err());
        words[52] = f64::NAN;
        assert!(ViewCamera::decode(&words).is_err());
    }
}
