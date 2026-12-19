#[derive(Clone, Copy, Debug)]
pub struct InputEdge {
    pub action: f64,
    pub down: f64,
    pub event_at: Option<f64>,
}
impl InputEdge {
    pub fn words(self) -> [f64; 2] {
        [self.action, self.down]
    }
}
