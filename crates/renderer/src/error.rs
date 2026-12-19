use std::fmt;

/// A diagnostic produced by the Rust runtime.
#[derive(Debug)]
pub struct RuntimeError(String, bool);

impl RuntimeError {
    pub(crate) fn message(message: &str) -> Self {
        Self(message.to_owned(), false)
    }

    pub(crate) fn surface(error: wgpu::SurfaceError) -> Self {
        Self(
            error.to_string(),
            matches!(
                error,
                wgpu::SurfaceError::Timeout
                    | wgpu::SurfaceError::Outdated
                    | wgpu::SurfaceError::Lost
            ),
        )
    }

    pub fn is_surface_retry(&self) -> bool {
        self.1
    }

    pub(crate) fn into_message(self) -> String {
        self.0
    }
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RuntimeError {}

impl From<&str> for RuntimeError {
    fn from(message: &str) -> Self {
        Self::message(message)
    }
}

impl From<String> for RuntimeError {
    fn from(message: String) -> Self {
        Self(message, false)
    }
}
