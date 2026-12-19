//! Flag-race timing shared by the flag authority and HUD. The service owns possession.
pub const REGULATION_MS: f64 = 180_000.;

pub fn regulation_deadline(start: f64) -> f64 {
    start + REGULATION_MS
}

pub fn regulation_clock(start: f64, now: f64) -> f64 {
    now.min(regulation_deadline(start))
}

// Preserve fractional live time until the display formats it. The authority
// credits completed holds in integer milliseconds.
pub fn hold_ms(total: f64, now: f64, picked_at: Option<f64>) -> f64 {
    let current = picked_at.map_or(0., |picked| (now - picked).max(0.));
    (total + current).min(REGULATION_MS)
}
