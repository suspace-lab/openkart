//! Bounded loose and packed content discovery and validation. No runtime or device access.
#![forbid(unsafe_code)]
mod course;
mod identity;
mod vehicle;
pub use course::CourseData;
pub use identity::RaceIdentity;
pub use vehicle::{DrivingProfile, VehicleData};
mod document;
mod glb;
mod media;
mod package;
mod packed;
pub mod storage;
pub use packed::PackedSource;
mod source;
pub use document::{
    qualified_id, Attachments, Character, Dependency, Frame, Kart, Package, Physics, Route,
    Section, Track,
};
pub use package::*;
pub use source::LooseSource;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: &'static str,
    pub field: String,
    pub message: String,
}
impl Error {
    fn at(mut self, path: &str) -> Self {
        if self.field.is_empty() || self.field.starts_with('#') {
            self.field.insert_str(0, path);
        }
        self
    }
    pub fn exit_code(&self) -> u8 {
        match self.code {
            "not_found" | "missing_asset" => 3,
            "already_exists" | "unsafe_target" | "stale_revision" => 5,
            "io_error" => 6,
            _ => 4,
        }
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}: {}", self.code, self.field, self.message)
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;
fn err(code: &'static str, message: impl Into<String>) -> Error {
    Error {
        code,
        field: String::new(),
        message: message.into(),
    }
}
fn check(ok: bool, code: &'static str, message: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(err(code, message))
    }
}
const LIMIT: &str = "limit";
const DOC: &str = "invalid_document";
const BAD_PATH: &str = "unsafe_path";
const MIB: u64 = 1 << 20;
