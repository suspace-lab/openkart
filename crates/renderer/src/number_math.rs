//! Browser Number operations used at authored numeric parity boundaries.
//! Native runs the same evaluation order and f32 rounding with host libm.
#[cfg(all(target_arch = "wasm32", feature = "browser-host"))]
pub(crate) use js_sys::Math::{acos, atan, atan2, cos, exp, hypot, log, pow, sin, tan};

pub(crate) use openkart_race_core::scene::hypot3;

#[cfg(not(all(target_arch = "wasm32", feature = "browser-host")))]
mod native {
    pub(crate) fn acos(value: f64) -> f64 {
        value.acos()
    }
    pub(crate) fn atan(value: f64) -> f64 {
        value.atan()
    }
    pub(crate) fn atan2(y: f64, x: f64) -> f64 {
        y.atan2(x)
    }
    pub(crate) fn cos(value: f64) -> f64 {
        value.cos()
    }
    pub(crate) fn exp(value: f64) -> f64 {
        value.exp()
    }
    pub(crate) fn hypot(x: f64, y: f64) -> f64 {
        x.hypot(y)
    }
    pub(crate) fn log(value: f64) -> f64 {
        value.ln()
    }
    pub(crate) fn pow(base: f64, exponent: f64) -> f64 {
        base.powf(exponent)
    }
    pub(crate) fn sin(value: f64) -> f64 {
        value.sin()
    }
    pub(crate) fn tan(value: f64) -> f64 {
        value.tan()
    }
}

#[cfg(not(all(target_arch = "wasm32", feature = "browser-host")))]
pub(crate) use native::*;

pub(crate) fn parse(value: &str) -> f64 {
    #[cfg(all(target_arch = "wasm32", feature = "browser-host"))]
    {
        value.parse::<js_sys::Number>().unwrap().value_of()
    }
    #[cfg(not(all(target_arch = "wasm32", feature = "browser-host")))]
    {
        openkart_resources::parse_decimal_number(value).unwrap_or(f64::NAN)
    }
}
