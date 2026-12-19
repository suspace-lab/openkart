//! Compile the existing application GLSL in Rust; never substitute an effect.
//! The caller supplies a versioned Vulkan-GLSL interface (UBO/attributes and
//! separate textures/samplers). Naga validates it before any pipeline is used.
pub fn compile(source: &str, vertex: bool) -> Result<String, String> {
    if source.len() > 262_144 {
        return Err("Shader source budget exceeded".into());
    }
    let stage = if vertex {
        naga::ShaderStage::Vertex
    } else {
        naga::ShaderStage::Fragment
    };
    let module = naga::front::glsl::Frontend::default()
        .parse(&naga::front::glsl::Options::from(stage), source)
        .map_err(|e| e.emit_to_string(source))?;
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .map_err(|e| e.emit_to_string(source))?;
    let wgsl = naga::back::wgsl::write_string(
        &module,
        &info,
        naga::back::wgsl::WriterFlags::EXPLICIT_TYPES,
    )
    .map_err(|e| e.to_string())?;
    // The original GLSL SMAA search samples non-mipmapped edge textures inside
    // data-dependent loops. Keep the original sampling control flow with
    // WGSL's explicit derivative-uniformity directive.
    // Optimization note (m4-smaa-sampling): explicit-level search samples could avoid
    // this directive, but change implicit derivative/LOD semantics. Gains
    // NOT_MEASURED; verify mip/filter behavior and both-backend AA images first.
    Ok(if vertex {
        wgsl
    } else {
        format!("diagnostic(off, derivative_uniformity);\n{wgsl}")
    })
}
// Optimization note (m4-shader-library): reuse original effect/AA algorithms and Naga
// instead of hand-writing optimized WGSL variants. Specialization/pipeline-cache
// gains NOT_MEASURED; require every admitted shader, alpha/depth/UV, GL/GPU image
// and cold/full-frame A/B before replacing a source or changing rounding order.
