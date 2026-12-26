use super::{Course, Id};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io, path::Path};

/// Per-rider sidecar. No changes to older player profiles or race records.
#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Progress {
    exams: BTreeMap<u8, u32>,
    school: BTreeMap<u8, u32>,
    license_grade: Option<u8>,
}

impl Progress {
    pub fn read(directory: &Path) -> io::Result<Self> {
        match fs::File::open(directory.join("lessons-v1.json")) {
            Ok(file) => {
                let mut progress: Self = serde_json::from_reader(file)?;
                progress.validate()?;
                Ok(progress)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    // The sidecar may be opened without either pack mounted. Only the five
    // active CN license exams grant grades. School steps never grant one.
    fn validate(&mut self) -> io::Result<()> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Invalid lesson progress");
        if self
            .school
            .iter()
            .any(|(&step, &ms)| !(1..=42).contains(&step) || ms == 0)
        {
            return Err(invalid());
        }
        let mut grade = None;
        for (&id, &ms) in &self.exams {
            if ms == 0
                || !matches!(id, 0x00..=0x05 | 0x10..=0x17 | 0x20..=0x25 | 0x30..=0x35 | 0x41..=0x45)
            {
                return Err(invalid());
            }
            if id & 0xf == 5 {
                let group = id >> 4;
                let deadline = [180000, 140000, 150000, 170000, 156000][group as usize];
                if ms > deadline {
                    return Err(invalid());
                }
                grade = grade.max(Some(group));
            }
        }
        if self.license_grade.is_some() && self.license_grade != grade {
            return Err(invalid());
        }
        self.license_grade = grade;
        Ok(())
    }

    pub fn completion_ms(&self, course: &Course) -> Option<u32> {
        match course.key {
            Id::School(id) => self.school.get(&id),
            Id::Exam(id) => self.exams.get(&id),
        }
        .copied()
    }

    pub fn license_grade(&self) -> Option<u8> {
        self.license_grade
    }

    pub(super) fn complete(directory: &Path, course: &Course, elapsed: u32) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(directory.join("lessons.lock"))?;
        fs2::FileExt::lock_exclusive(&lock)?;
        let mut progress = Self::read(directory)?;
        if progress.completion_ms(course).is_some() {
            return Ok(progress);
        }
        let (records, id) = match course.key {
            Id::School(id) => (&mut progress.school, id),
            Id::Exam(id) => {
                progress.license_grade = progress.license_grade.max(course.grade);
                (&mut progress.exams, id)
            }
        };
        records.insert(id, elapsed);
        progress.validate()?;
        let mut tmp = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer(&mut tmp, &progress)?;
        tmp.as_file().sync_all()?;
        tmp.persist(directory.join("lessons-v1.json"))?;
        Ok(progress)
    }
}
