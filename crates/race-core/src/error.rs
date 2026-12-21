use std::fmt;

/// A diagnostic produced by the Rust runtime.
#[derive(Debug)]
pub struct RuntimeError(String, bool);

impl RuntimeError {
    pub fn is_surface_retry(&self) -> bool {
        self.1
    }
}

/// Internal host operations kept off the renderer's public error type.
pub trait RuntimeErrorExt {
    fn message(message: &str) -> Self;
    fn into_message(self) -> String;
}

impl RuntimeErrorExt for RuntimeError {
    fn message(message: &str) -> Self {
        Self::from(message)
    }

    fn into_message(self) -> String {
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
        Self(message.to_owned(), false)
    }
}

impl From<String> for RuntimeError {
    fn from(message: String) -> Self {
        Self(message, false)
    }
}

/// Host adapter for errors whose retry policy depends on the graphics backend.
pub fn runtime_error(message: String, surface_retry: bool) -> RuntimeError {
    RuntimeError(message, surface_retry)
}
