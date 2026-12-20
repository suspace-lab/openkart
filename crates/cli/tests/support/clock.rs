// The desktop capture clock includes four seconds of presentation before
// the countdown. Keep input scripts and checkpoints on the countdown clock.
pub fn capture_tick(tick: u32) -> u32 {
    tick + 4_000 / 16
}

pub fn capture_ranges(script: &str) -> String {
    script
        .split(',')
        .map(|range| {
            range
                .split(':')
                .map(|value| {
                    if value.is_empty() {
                        String::new()
                    } else {
                        capture_tick(value.parse().unwrap()).to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(":")
        })
        .collect::<Vec<_>>()
        .join(",")
}
