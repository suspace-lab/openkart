use super::*;
use sha2::{Digest, Sha256};

type Hash = [u8; 32];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RaceIdentity {
    pub collision: Hash,
    pub checkpoints: Hash,
    pub vehicle: Hash,
    pub rules: Hash,
    pub resources: Hash,
    pub room_rules: Hash,
}

fn string(h: &mut Sha256, s: &str) {
    h.update((s.len() as u32).to_le_bytes());
    h.update(s);
}
fn tables(label: &str, rows: &[&[f64]]) -> Result<Hash> {
    let mut h = Sha256::new();
    string(&mut h, &format!("openkart.{label}/1"));
    h.update((rows.len() as u32).to_le_bytes());
    for row in rows {
        h.update((row.len() as u64).to_le_bytes());
        for &value in *row {
            check(value.is_finite(), DOC, "Nonfinite simulation word")?;
            h.update((value + 0.).to_le_bytes());
        }
    }
    Ok(h.finalize().into())
}

impl DrivingProfile {
    /// Shared by the content-v1 rules table and the host's match agreement.
    pub fn revision(self) -> u16 {
        match self {
            Self::Standard1 => 1,
            Self::Standard2 => 2,
        }
    }
}

impl RaceInputs {
    /// Fixed by the content-v1 rules table. Hosts must use the same grid tick.
    pub const TICK_MS: u32 = 16;

    /// The host supplies the shared ordinary-road encoder output and grid clock.
    pub fn identity(&self, road: &[f64; 12], countdown_ms: u32) -> Result<RaceIdentity> {
        let c = &self.course;
        let v = &self.vehicle;
        let collision = tables(
            "collision",
            &[
                c.triangles.as_flattened(),
                c.descriptors.as_flattened(),
                road,
            ],
        )?;
        let checkpoints = tables(
            "checkpoints",
            &[
                c.sections.as_flattened(),
                c.frames.as_flattened(),
                c.gates.as_flattened(),
                c.edges.as_flattened(),
                &c.route,
                c.slots.as_flattened(),
                &c.basis,
            ],
        )?;
        let vehicle = tables("vehicle", &[&v.values[18..], &v.flags, &v.packet])?;
        // Input policy is part of the rules even when vehicle words coincide.
        let version = f64::from(v.profile.revision());
        let rules = tables(
            "rules",
            &[&[
                version,
                Self::TICK_MS.into(),
                2.,
                countdown_ms.into(),
                self.laps.into(),
                4.,
            ]],
        )?;
        let mut h = Sha256::new();
        h.update(b"openkart.resources/1\0");
        string(&mut h, &self.ids[0]);
        string(&mut h, &self.ids[1]);
        h.update(collision);
        h.update(checkpoints);
        h.update(vehicle);
        let resources = h.finalize().into();
        let mut h = Sha256::new();
        h.update(b"openkart.room/1\0");
        h.update(rules);
        string(&mut h, &self.ids[1]);
        Ok(RaceIdentity {
            collision,
            checkpoints,
            vehicle,
            rules,
            resources,
            room_rules: h.finalize().into(),
        })
    }
}
