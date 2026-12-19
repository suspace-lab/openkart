//! Clocked boost blur state and quantized feedback sampling.

const TRANSITION_MS: u32 = 500;

#[derive(Clone, Copy, Default)]
pub struct BoostBlurTransition {
    pub enabled: bool,
    pub drawable: bool,
    pub start: u32,
    pub previous: u32,
}

impl BoostBlurTransition {
    pub fn advance(&mut self, time: u32, state: u32, speed_kmh: f64, allowed: bool) {
        // Boost blur enters strictly above 150 km/h and stays active at
        // exactly 150 km/h once engaged.
        let enabled = allowed
            && self.previous != 0
            && if self.enabled {
                speed_kmh >= 150.
            } else {
                matches!(state, 3..=7 | 9) && speed_kmh > 150.
            };
        self.previous = state;
        if enabled != self.enabled {
            self.enabled = enabled;
            self.drawable = true;
            let elapsed = time.wrapping_sub(self.start);
            self.start = time.wrapping_sub(TRANSITION_MS.saturating_sub(elapsed));
        }
    }

    pub fn opacity(&mut self, time: u32) -> Option<f32> {
        if !self.drawable {
            return None;
        }
        let elapsed = time.wrapping_sub(self.start);
        let ratio = elapsed.min(TRANSITION_MS) as f32 / TRANSITION_MS as f32;
        let opacity = if self.enabled { ratio } else { 1. - ratio };
        if !self.enabled && opacity == 0. {
            self.drawable = false;
            None
        } else {
            Some(opacity)
        }
    }
}

pub fn blur_capture_opacity(previous: Option<u32>, time: u32, duration: u32) -> Option<f32> {
    let Some(previous) = previous else {
        return Some(1.);
    };
    let elapsed = time.wrapping_sub(previous);
    if elapsed >= duration {
        return Some(1.);
    }
    let interval = duration / 100;
    if interval == 0 || elapsed < interval {
        return None;
    }
    let count = elapsed / interval;
    let mut remaining = 1f32;
    for _ in 0..count {
        remaining *= f32::from_bits(0x3f666666);
    }
    // The feedback alpha is truncated to a single byte.
    Some((((1. - remaining) * 255.).trunc() as f64 / 255.) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_speed_boundary_and_reversed_fade_keep_the_same_clock() {
        let mut blur = BoostBlurTransition::default();
        let above = f32::from_bits(150_f32.to_bits() + 1) as f64;
        let below = f32::from_bits(150_f32.to_bits() - 1) as f64;
        blur.advance(1000, 3, above, true);
        assert_eq!(blur.opacity(1000), None);
        blur.advance(1016, 3, 150., true);
        assert_eq!(blur.opacity(1016), None);
        blur.advance(1032, 3, above, true);
        assert_eq!(blur.opacity(1032), Some(0.));
        blur.advance(1157, 3, 150., true);
        assert_eq!(blur.opacity(1157), Some(0.25));
        blur.advance(1157, 3, below, true);
        assert_eq!(blur.opacity(1157), Some(0.25));
        assert!(blur.opacity(1281).unwrap() > 0.);
        assert_eq!(blur.opacity(1282), None);
        assert!(!blur.drawable);
    }

    #[test]
    fn layer_feedback_uses_unsigned_elapsed_and_byte_floor() {
        assert_eq!(blur_capture_opacity(None, 5, 1300), Some(1.));
        let previous = Some(u32::MAX - 12);
        assert_eq!(blur_capture_opacity(previous, u32::MAX - 1, 1300), None);
        assert_eq!(blur_capture_opacity(previous, 0, 1300), Some(25_f32 / 255.));
        assert_eq!(
            blur_capture_opacity(previous, 13, 1300),
            Some(48_f32 / 255.)
        );
        assert_eq!(blur_capture_opacity(previous, 1287, 1300), Some(1.));
    }
}
