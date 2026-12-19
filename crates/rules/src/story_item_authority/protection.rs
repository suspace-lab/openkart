//! Legacy shield and angel deadlines.
use super::*;

pub(super) struct ProtectionDeadline {
    pub(super) player: String,
    pub(super) until: f64,
}

impl Serialize for ProtectionDeadline {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        (&self.player, self.until).serialize(serializer)
    }
}

pub(super) fn set_protection_deadline(
    rows: &mut Vec<ProtectionDeadline>,
    player: String,
    until: f64,
) {
    if let Some(row) = rows.iter_mut().find(|row| row.player == player) {
        row.until = until;
    } else {
        rows.push(ProtectionDeadline { player, until });
    }
}
