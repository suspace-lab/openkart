//! Browser Number operations used at authored numeric parity boundaries.
//! Native runs the same evaluation order and f32 rounding with host libm.
#[cfg(all(target_arch = "wasm32", feature = "browser-host"))]
pub(crate) use js_sys::Math::{acos, atan, atan2, cos, exp, hypot, log, pow, sin, tan};

#[cfg(all(target_arch = "wasm32", feature = "browser-host"))]
pub(crate) fn hypot3(x: f64, y: f64, z: f64) -> f64 {
    use js_sys::{Function, Object, Reflect, Undefined};

    // The js-sys Math.hypot binding takes two arguments. Use one call with all
    // three arguments to preserve the browser's rounding.
    thread_local! {
        static HYPOT: Function = {
            let math: Object = Reflect::get_str(&js_sys::global(), &"Math".into())
                .expect("read global Math")
                .expect("global Math exists")
                .into();
            Reflect::get_str(&math, &"hypot".into())
                .expect("read Math.hypot")
                .expect("Math.hypot exists")
                .into()
        };
    }

    HYPOT.with(|hypot| {
        hypot
            .call3(
                Undefined::UNDEFINED.as_ref(),
                &x.into(),
                &y.into(),
                &z.into(),
            )
            .expect("call Math.hypot")
            .as_f64()
            .expect("Math.hypot returns a number")
    })
}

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
    pub(crate) fn hypot3(x: f64, y: f64, z: f64) -> f64 {
        x.hypot(y).hypot(z)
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
