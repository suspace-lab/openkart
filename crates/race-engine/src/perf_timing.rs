//! Optional CPU wall-clock diagnostics. All threads share the same time origin.
use std::{fmt::Arguments, sync::OnceLock, time::Instant};

pub fn event(message: Arguments<'_>) {
    static START: OnceLock<Instant> = OnceLock::new();
    let us = START.get_or_init(Instant::now).elapsed().as_micros();
    eprintln!("perf t_us={us} {message}");
}

pub struct Span(&'static str, Instant);

impl Span {
    pub fn start(name: &'static str) -> Self {
        Self(name, Instant::now())
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        event(format_args!(
            "{} elapsed_us={}",
            self.0,
            self.1.elapsed().as_micros()
        ));
    }
}
