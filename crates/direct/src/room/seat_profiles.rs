//! Host-only nickname selection. Profile paths never enter a room or recording.
use super::Rules;
use serde::Deserialize;
use std::{fs::File, io::BufReader};

// Ignore loadouts and all other fields, including future private additions.
#[derive(Deserialize)]
struct ProfileName {
    format: String,
    nickname: Option<String>,
}

impl Rules {
    pub(super) fn load_seat_profiles(&mut self, args: &mut &[String]) -> Result<(), String> {
        while args.first().is_some_and(|s| s == "--seat-profile") {
            let [_, number, path, rest @ ..] = *args else {
                return Err("Expected --seat-profile SEAT FILE".into());
            };
            let seat = number
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=8).contains(n))
                .ok_or("Expected a seat number from 1 to 8")?;
            if self.profile_names.len() < seat {
                self.profile_names.resize(seat, None);
            }
            let target = &mut self.profile_names[seat - 1];
            if target.is_some() {
                return Err(format!("Duplicate profile for seat {seat}"));
            }
            let file =
                File::open(path).map_err(|e| format!("Cannot open seat {seat} profile: {e}"))?;
            let label: ProfileName = serde_json::from_reader(BufReader::new(file))
                .map_err(|_| format!("Invalid profile for seat {seat}"))?;
            if label.format != "openkart.profile/1" {
                return Err(format!("Expected openkart.profile/1 for seat {seat}"));
            }
            *target = Some(label.nickname.unwrap_or_default());
            *args = rest;
        }
        Ok(())
    }
}
