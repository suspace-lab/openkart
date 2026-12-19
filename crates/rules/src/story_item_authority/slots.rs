//! Authored cube ordinals and slot weight selection.
use super::*;

impl Owner {
    pub(super) fn cube_ordinal(&self, cube: usize) -> Option<u32> {
        self.config.cube_ordinals.get(cube).copied().flatten()
    }
    pub(super) fn weights(&self, cube: usize) -> Result<CubeProfile, String> {
        let ordinal = self.cube_ordinal(cube);
        let exam = self.config.exam_id();
        let school = self.config.school_team_course();
        let special = match (school.unwrap_or(exam), ordinal) {
            ("school-15", Some(0..=5)) | ("school-26", Some(2)) => Some("angel"),
            ("school-15", _) => Some("emp"),
            ("school-26", Some(3)) => Some("waterbomb"),
            ("school-26", _) => Some("rocket"),
            ("31", Some(5)) => Some("magnet"),
            ("34", Some(0..=5)) => Some("angel"),
            ("42", Some(3)) => Some("rocket"),
            ("42", Some(2)) => Some("angel"),
            ("42", _) => Some("waterbomb"),
            _ => None,
        };
        if let Some(name) = special {
            Ok(CubeProfile(vec![CubeWeight::authored(
                self.item_id(name)?,
                exam == "42" || school.is_some(),
            )]))
        } else {
            Ok(self
                .config
                .rules
                .weights
                .get(if self.config.team_mode {
                    "team"
                } else {
                    "individual"
                })
                .cloned()
                .unwrap_or_default())
        }
    }
}
