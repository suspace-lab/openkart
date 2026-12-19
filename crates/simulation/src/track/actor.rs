//! Per-actor route progress. The compatibility buffer includes four original
//! relocation auxiliaries after the five progress values.
#[repr(transparent)]
#[derive(Clone, Copy, Default)]
pub struct ActorRouteState([f64; 9]);

impl ActorRouteState {
    #[cfg(feature = "app-world")]
    pub(crate) fn from_wire(words: [f64; 9]) -> Self {
        Self(words)
    }
    pub(crate) fn into_wire(self) -> [f64; 9] {
        self.0
    }
    #[cfg(not(feature = "app-world"))]
    pub(super) fn as_ptr(&self) -> *const f64 {
        self.0.as_ptr()
    }
    #[cfg(feature = "app-world")]
    pub(super) fn words_mut(&mut self) -> &mut [f64; 9] {
        &mut self.0
    }

    pub fn section(self) -> usize {
        self.0[0] as usize
    }
    pub fn lap(self) -> f64 {
        self.0[1]
    }
    pub fn local_distance(self) -> f64 {
        self.0[2]
    }
    pub fn completed_distance(self) -> f64 {
        self.0[3]
    }
    pub fn continuous_distance(self) -> f64 {
        self.0[4]
    }

    pub(super) fn set_section(&mut self, section: usize) {
        self.0[0] = section as f64;
    }
    pub(super) fn set_progress(
        &mut self,
        section: usize,
        lap: f64,
        local: f64,
        completed: f64,
        distance: f64,
    ) {
        self.0[..5].copy_from_slice(&[section as f64, lap, local, completed, distance]);
    }
    pub(super) fn set_local_progress(&mut self, local: f64, distance: f64) {
        self.0[2] = local;
        self.0[4] = distance;
    }
    pub(super) fn clear_reset_auxiliaries(&mut self) {
        self.0[5..9].fill(0.);
    }
}
