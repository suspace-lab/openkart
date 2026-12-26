//! Exclusive append-only journal. One writer per room, off other rooms' clocks.
use super::*;
use openkart_race_host::authority::{MemoryResults, Receipt};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
    sync::Arc,
};
use transport::Outcome;

#[derive(Serialize, Deserialize, PartialEq)]
struct Pending {
    race: u64,
    manifest: Agreement,
    result: Finish,
    // Finish exposes interpolated time only. Preserve every GatePass field
    // as well, so distinct authority payloads cannot alias on replay.
    passes: Vec<([u64; 3], bool)>,
}
impl From<&Results> for Pending {
    fn from(r: &Results) -> Self {
        Self {
            race: r.manifest.roster.race().0,
            manifest: Agreement::from(&r.manifest),
            result: Finish::from(r),
            passes: r
                .finishers
                .iter()
                .map(|e| {
                    (
                        [e.pass.fraction, e.pass.t0, e.pass.t1].map(f64::to_bits),
                        e.pass.finish,
                    )
                })
                .collect(),
        }
    }
}

pub struct Wal {
    file: File,
    records: BTreeMap<u64, Pending>,
    poisoned: bool,
}
impl Wal {
    pub fn open(path: &Path) -> Outcome<Self> {
        let file = File::options()
            .read(true)
            .append(true)
            .create(true)
            .open(path)?;
        file.try_lock()?;
        #[cfg(unix)]
        File::open(
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )?
        .sync_all()?;
        Self::replay(file)
    }
    fn replay(mut file: File) -> Outcome<Self> {
        let mut bytes = vec![];
        file.read_to_end(&mut bytes)?;
        let mut records = BTreeMap::new();
        let mut pending = None;
        for line in bytes.split_inclusive(|b| *b == b'\n') {
            let body = line.strip_suffix(b"\n").ok_or("incomplete WAL tail")?;
            if let Some((p, hash)) = pending.take() {
                if body != format!("commit {hash}").as_bytes() {
                    return Err("bad WAL commit".into());
                }
                let p: Pending = p;
                records.insert(p.race, p);
            } else {
                let line = std::str::from_utf8(body)?;
                let (hash, json) = line.split_once(' ').ok_or("bad WAL record")?;
                if hash != transport::fingerprint(json.as_bytes()) {
                    return Err("bad WAL checksum".into());
                }
                let p: Pending = serde_json::from_str(json)
                    .map_err(|e| format!("Incompatible WAL record: {e}"))?;
                p.manifest.check_rules()?;
                let roster = p.manifest.roster(RaceId(p.race))?;
                p.result.validate_details(roster.entries().len())?;
                let teams = TeamScore::from_ranked_slots(
                    &roster,
                    p.manifest.rules.items.is_some(),
                    p.result.ranked.iter().map(|e| (e.slot, e.rank)),
                )?;
                if p.result.teams != teams || p.result.winning_team != TeamScore::winner(&teams) {
                    return Err("Invalid team settlement in WAL".into());
                }
                if records.contains_key(&p.race) {
                    return Err("duplicate WAL record".into());
                }
                pending = Some((p, hash));
            }
        }
        file.sync_all()?;
        if let Some((p, hash)) = pending {
            writeln!(file, "commit {hash}")?;
            file.sync_all()?;
            records.insert(p.race, p);
        }
        Ok(Self {
            file,
            records,
            poisoned: false,
        })
    }
    pub fn receipts(&self) -> impl Iterator<Item = (RaceId, &Finish)> {
        self.records.iter().map(|(&id, p)| (RaceId(id), &p.result))
    }
    fn stage(&mut self, p: &Pending) -> Outcome<String> {
        self.poisoned = true;
        let json = serde_json::to_string(p)?;
        let hash = transport::fingerprint(json.as_bytes());
        writeln!(self.file, "{hash} {json}")?;
        self.file.sync_all()?;
        Ok(hash)
    }
    pub fn commit(&mut self, r: Arc<Results>) -> Outcome<Receipt> {
        let result = Finish::from(r.as_ref());
        self.commit_room(r, &result)
    }

    pub(crate) fn commit_room(&mut self, r: Arc<Results>, result: &Finish) -> Outcome<Receipt> {
        if self.poisoned {
            return Err("reopen WAL after failed write".into());
        }
        // Check team standings before writing either part of the record.
        let receipt = MemoryResults::default().commit(r.clone())?;
        let mut p = Pending::from(r.as_ref());
        result.validate_details(r.manifest.roster.entries().len())?;
        p.result.details_by_seat.clone_from(&result.details_by_seat);
        p.result.perfect = result.perfect;
        if &p.result != result {
            return Err("Room result disagrees with authority".into());
        }
        p.manifest.check_rules()?;
        if let Some(old) = self.records.get(&p.race) {
            if old != &p {
                return Err("conflicting result".into());
            }
        } else {
            let hash = self.stage(&p)?;
            writeln!(self.file, "commit {hash}")?;
            self.file.sync_all()?;
            self.records.insert(p.race, p);
            self.poisoned = false;
        }
        // Only race-host can issue its opaque in-process acknowledgement.
        Ok(receipt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn team_journal_rechecks_winner_before_completing_a_pending_write() -> Outcome<()> {
        let mut manifest = crate::agreement_tests::manifest();
        let ids = vec![1, 2, 2, 1];
        manifest.rules.teams.as_mut().unwrap().ids.clone_from(&ids);
        let race = manifest.roster.race();
        manifest.roster = Roster::new(
            race,
            (0..4)
                .map(|slot| Entry {
                    slot,
                    participant: ParticipantId(u64::from(slot) + 1),
                    vehicle: VehicleId(u64::from(slot) + 21),
                })
                .collect(),
        )?
        .with_teams(ids)?;
        let mut pending = Pending {
            race: race.0,
            manifest: Agreement::from(&manifest),
            result: Finish {
                steps: 4,
                ranked: (0..3)
                    .map(|slot| Event {
                        id: slot.into(),
                        step: slot.into(),
                        slot,
                        gate: 1,
                        lap: 1,
                        time_ms: f64::from(slot),
                        rank: slot + 1,
                    })
                    .collect(),
                dnf: vec![4],
                teams: vec![
                    TeamScore {
                        team_id: 1,
                        points: 10,
                        best_rank: Some(1),
                    },
                    TeamScore {
                        team_id: 2,
                        points: 14,
                        best_rank: Some(2),
                    },
                ],
                perfect: None,
                details_by_seat: vec![],
                winning_team: Some(1),
            },
            passes: vec![([0; 3], true); 3],
        };
        let recover = |p: &Pending, valid: bool| -> Outcome<()> {
            let path = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
            Wal::open(&path)?.stage(p)?;
            let len = std::fs::metadata(&path)?.len();
            if valid {
                let wal = Wal::open(&path)?;
                assert_eq!(wal.receipts().next(), Some((race, &p.result)));
            } else {
                assert!(Wal::open(&path)
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("team settlement"));
                assert_eq!(std::fs::metadata(&path)?.len(), len);
            }
            std::fs::remove_file(path)?;
            Ok(())
        };
        recover(&pending, true)?;
        pending.result.winning_team = Some(2);
        recover(&pending, false)?;
        pending.result.teams.reverse();
        recover(&pending, false)?;
        manifest.rules.items = None;
        pending.manifest = Agreement::from(&manifest);
        recover(&pending, true)
    }

    #[test]
    #[ignore = "P3563"]
    fn m5_wal_restart() -> Outcome<()> {
        restart(false)?;
        restart(true)
    }

    fn restart(with_items: bool) -> Outcome<()> {
        let mut a = crate::m3::authority(&mut crate::m3::load()?, 2)?;
        if with_items {
            a.enable_items(0, vec![[1e5; 3]])?;
        }
        let m = a.manifest().clone();
        let race = m.roster.race();
        a.begin_loading(0)?;
        for e in m.roster.entries() {
            a.loaded(0, race, e.participant, &m)?;
        }
        for t in 1..=500 {
            a.advance(race, t, &[])?;
            if a.pending().is_some() {
                break;
            }
        }
        let r = a.pending().unwrap();
        let path = std::env::temp_dir().join(format!(
            "m5-{}.wal",
            transport::fingerprint(&transport::random()?)
        ));
        let pending = Pending::from(r.as_ref());
        let mut obsolete = (*r).clone();
        obsolete.manifest.rules.physics = 1;
        let error = Wal::open(&path)?.commit(Arc::new(obsolete)).err().unwrap();
        assert!(error.to_string().contains("rules.physics"));
        assert_eq!(std::fs::metadata(&path)?.len(), 0);
        Wal::open(&path)?.stage(&pending)?;
        let mut wal = Wal::open(&path)?;
        assert_eq!(
            wal.receipts().next(),
            Some((race, &Finish::from(r.as_ref())))
        );
        if with_items {
            let mut changed = (*r).clone();
            changed.manifest.rules.items.as_mut().unwrap().seed += 1;
            assert!(wal.commit(Arc::new(changed)).is_err());
        }
        let first = wal.commit(r.clone())?;
        drop(wal);
        let mut wal = Wal::open(&path)?;
        assert_eq!(first, wal.commit(r.clone())?);
        let mut bad = (*r).clone();
        bad.steps += 1;
        assert!(wal.commit(Arc::new(bad)).is_err());
        assert_eq!(wal.receipts().count(), 1);
        wal.file.write_all(b"partial")?;
        drop(wal);
        assert!(Wal::open(&path).is_err());

        // An intact outer checksum must not make an obsolete or inconsistent
        // pending record eligible for a commit marker.
        let mut old = serde_json::to_value(&pending)?;
        old["manifest"]["limits"]
            .as_object_mut()
            .unwrap()
            .remove("first_finish_steps");
        let mut stale = serde_json::to_value(&pending)?;
        stale["manifest"]["rules"]["laps"] = serde_json::json!(99);
        let mut previous = Pending::from(r.as_ref());
        previous.manifest.rules.physics = 1;
        previous.manifest.rules_digest = previous.manifest.rules.digest();
        for (bad, reason) in [
            (old, "first_finish_steps"),
            (stale, "rules digest"),
            (serde_json::to_value(previous)?, "rules.physics"),
        ] {
            let body = serde_json::to_string(&bad)?;
            let line = format!("{} {body}\n", transport::fingerprint(body.as_bytes()));
            std::fs::write(&path, &line)?;
            let error = Wal::open(&path).err().unwrap().to_string();
            assert!(error.contains(reason), "{error}");
            assert_eq!(std::fs::read_to_string(&path)?, line);
        }
        std::fs::remove_file(path)?;
        Ok(())
    }
}
