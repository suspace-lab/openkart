//! Preserve the host's three-argument rounding for scene and driving math.
#[cfg(all(target_arch = "wasm32", feature = "browser-host"))]
pub fn hypot3(x: f64, y: f64, z: f64) -> f64 {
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
pub fn hypot3(x: f64, y: f64, z: f64) -> f64 {
    x.hypot(y).hypot(z)
}
