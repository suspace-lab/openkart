use crate::RuntimeError;

pub(crate) fn surface(error: wgpu::SurfaceError) -> RuntimeError {
    let retry = matches!(
        error,
        wgpu::SurfaceError::Timeout | wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost
    );
    openkart_race_core::runtime_error(error.to_string(), retry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RuntimeErrorExt;

    #[test]
    fn surface_retry_policy_and_diagnostics_are_preserved() {
        use wgpu::SurfaceError::*;
        for (source, retry) in [
            (Timeout, true),
            (Outdated, true),
            (Lost, true),
            (OutOfMemory, false),
            (Other, false),
        ] {
            let expected = source.to_string();
            let error: openkart_race_core::RuntimeError = surface(source);
            assert_eq!(error.is_surface_retry(), retry);
            assert_eq!(error.to_string(), expected);
            assert_eq!(error.into_message(), expected);
        }
    }
}
