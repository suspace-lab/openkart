//! Compatibility offsets for the outer frame header and its authored tables.
pub(crate) const TIME: usize = 0;
pub(crate) const THROTTLE: usize = 1;
pub(crate) const REVERSE: usize = 2;
#[cfg(test)]
pub(crate) const STEERING: usize = 3;
#[cfg(test)]
pub(crate) const RAW_STEERING: usize = 4;
pub(crate) const COLLISION_X: usize = 6;
pub(crate) const COLLISION_Y: usize = 7;
pub(crate) const COLLISION_HEIGHT: usize = 8;
pub(crate) const WHEEL_POSITION: usize = 9;
pub(crate) const SUSPENSION_SPRING: usize = 10;
pub(crate) const BOOSTER_HELD: usize = 13;
#[cfg(feature = "app-world")]
pub(crate) const DUAL_AUTO_ARM: usize = 14;
#[cfg(feature = "app-world")]
pub(crate) const DUAL_AUTO: usize = 15;
pub(crate) const TEAM_QUEUE_COUNT: usize = 16;
#[cfg(feature = "app-world")]
pub(crate) const TEAM_QUEUE_FRONT: usize = 17;
pub(crate) const VISUAL_X: usize = 18;
pub(crate) const VISUAL_Y: usize = 19;
pub(crate) const VISUAL_Z: usize = 20;
pub(crate) const HAS_TRANSITION_ANCHOR: usize = 21;
pub(crate) const TRANSITION_ANCHOR_MS: usize = 22;
pub(crate) const PRIMARY_SCALE: usize = 23;
pub(crate) const SECONDARY_SCALE: usize = 26;
pub(crate) const TARGET_SCALE: usize = 29;
pub(crate) const START_SCALE: usize = 32;
pub(crate) const SCALE_RESET_PENDING: usize = 35;
pub(crate) const RAIL_ROWS: usize = 36;
pub(crate) const EVENT_ROWS: usize = 37;
pub(crate) const HEADER_WORDS: usize = 38;
