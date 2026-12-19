use super::*;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

/// A read-only RHO archive backed by a file. Only the directory and requested
/// entries are brought into memory.
pub struct RhoArchive {
    file: File,
    files: Vec<RhoFile>,
    blocks: RhoBlockTable,
    legacy_payload: bool,
}

impl RhoArchive {
    pub fn open(
        path: &Path,
        key: u32,
        expected_size: Option<f64>,
        hash: Option<u32>,
    ) -> Result<Self> {
        let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let size = file.metadata().map_err(|e| e.to_string())?.len();
        if !(256..=512 * 1024 * 1024).contains(&size)
            || expected_size.is_some_and(|expected| expected != size as f64)
        {
            return Err("invalid archive size".into());
        }
        let mut state = RhoState {
            size,
            key,
            max: 2 * 1024 * 1024 * 1024,
            ..Default::default()
        };
        let mut range = [0, 256];
        loop {
            let data = read_range(&mut file, range)?;
            match state.advance(&data)? {
                RhoStep::Read(next) => range = next,
                RhoStep::Done(directory) => {
                    if hash.is_some_and(|expected| directory.data_hash != Some(expected)) {
                        return Err("archive header hash mismatch".into());
                    }
                    break;
                }
            }
        }
        // Traversal queues and the duplicate-path set are only needed during validation.
        Ok(Self {
            file,
            files: state.files,
            blocks: state.blocks,
            legacy_payload: state.version == 0,
        })
    }

    /// Use the legacy member codec for a caller-verified pack whose header
    /// version does not identify the member encoding. Block validation is
    /// unchanged.
    pub fn with_legacy_payload(mut self) -> Self {
        self.legacy_payload = true;
        self
    }

    pub fn entries(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(|entry| entry.path.as_str())
    }

    pub fn read(&mut self, path: &str) -> Result<Vec<u8>> {
        self.try_read(path)?
            .ok_or_else(|| format!("archive entry missing: {path}"))
    }

    /// Missing entries allow fallback to another mount. Corrupt entries do not.
    pub fn try_read(&mut self, path: &str) -> Result<Option<Vec<u8>>> {
        let Some(entry) = self
            .files
            .iter()
            .find(|entry| entry.path.eq_ignore_ascii_case(path))
        else {
            return Ok(None);
        };
        let lookup = |id| self.blocks.get(id).ok_or_else(|| err("RHO_MISSING_BLOCK"));
        let block = lookup(entry.data_index)?;
        let data = read_range(&mut self.file, block.range()?)?;
        let legacy = self.legacy_payload;
        let mut out = if block.processing_flags == 4 {
            xor(&data, entry.data_key)
        } else {
            let key = if legacy && entry.file_property == 1 {
                0
            } else {
                entry.data_key
            };
            block_decode(&data, block, key)?
        };
        let split = block.processing_flags == 4
            || legacy && entry.file_property == 5 && block.processing_flags == 5;
        if split && out.len() < entry.size as usize {
            let next = lookup(entry.data_index.wrapping_add(1))?;
            let allowed = if legacy && block.processing_flags == 5 {
                3
            } else {
                0
            };
            if next.processing_flags > allowed {
                return Err("invalid archive continuation".into());
            }
            let continuation = read_range(&mut self.file, next.range()?)?;
            out.extend(block_decode(&continuation, next, entry.data_key)?);
        }
        if out.len() != entry.size as usize {
            return Err(format!("archive entry {path} has an unexpected length"));
        }
        Ok(Some(out))
    }
}

fn read_range(file: &mut File, [start, end]: [u64; 2]) -> Result<Vec<u8>> {
    let mut data = vec![0; (end - start) as usize];
    file.seek(SeekFrom::Start(start))
        .and_then(|_| file.read_exact(&mut data))
        .map_err(|e| e.to_string())?;
    Ok(data)
}
