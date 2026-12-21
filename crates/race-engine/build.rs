//! Build the fixed zlib encoder used by canonical replay serialization.
fn main() {
    if std::env::var_os("CARGO_FEATURE_DESKTOP").is_some()
        && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
    {
        println!("cargo:rerun-if-changed=src/preview/metal.m");
        println!("cargo:rerun-if-changed=../../examples/preview/openkart_preview.h");
        cc::Build::new()
            .file("src/preview/metal.m")
            .include("../../examples/preview")
            .flag("-fobjc-arc")
            .compile("openkart_preview");
        for framework in ["Metal", "Foundation", "IOSurface"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
    const SOURCE: &str = "vendor/zlib-1.3.2";
    println!("cargo:rerun-if-changed={SOURCE}");
    println!("cargo:rerun-if-changed=src/canonical_zlib.c");
    let mut build = cc::Build::new();
    build.include(SOURCE).opt_level(3);
    if std::env::var_os("CARGO_FEATURE_DESKTOP").is_some()
        && std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32")
    {
        println!("cargo:rerun-if-env-changed=KART_ZLIB_CLANG");
        if let Some(compiler) = std::env::var_os("KART_ZLIB_CLANG") {
            build.compiler(compiler);
        }
        build
            .flag("-ffreestanding")
            .flag("-fno-builtin")
            .flag("-fvisibility=hidden");
    }
    for file in ["adler32.c", "deflate.c", "trees.c", "zutil.c"] {
        build.file(format!("{SOURCE}/{file}"));
    }
    for flag in ["Z_SOLO", "NO_GZIP", "Z_PREFIX"] {
        build.define(flag, None);
    }
    build
        .file("src/canonical_zlib.c")
        .compile("openkart_canonical_zlib");
}
