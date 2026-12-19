pub mod ingest;
pub mod manifest;
pub mod pack;

#[cfg(test)]
mod tests;

pub(crate) mod command;

use sha2::{Digest, Sha256};

pub type Hash = [u8; 32];
/// Ordered VFS era labels; each index addresses one manifest view.
pub const ERAS: [&str; 6] = ["legacy", "era1", "era2", "era3", "era4", "era5"];
pub const MAX_BLOB: usize = 64 * 1024 * 1024;

pub fn sha256(bytes: &[u8]) -> Hash {
    Sha256::digest(bytes).into()
}

pub fn era_id(era: &str) -> crate::Result<usize> {
    ERAS.iter()
        .position(|candidate| *candidate == era)
        .ok_or_else(|| "VFS_ERA".into())
}

pub fn localized_paths(path: &str) -> Vec<String> {
    let (parent, file) = path.rsplit_once('/').unwrap_or(("", path));
    let Some((stem, extension)) = file.rsplit_once('.') else {
        return vec![path.into()];
    };
    if stem.contains('@') || extension.is_empty() {
        return vec![path.into()];
    }
    let prefix = if parent.is_empty() {
        String::new()
    } else {
        format!("{parent}/")
    };
    vec![
        format!("{prefix}{stem}@cn.{extension}"),
        format!("{prefix}{stem}@zz.{extension}"),
        path.into(),
    ]
}

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn put_u16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut index = 0;
    while index < 256 {
        let mut crc = index as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ (0x82f6_3b78 & 0u32.wrapping_sub(crc & 1));
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
}

pub fn crc32c(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = crc_table();
    !bytes.iter().fold(!0, |crc, byte| {
        (crc >> 8) ^ TABLE[((crc as u8) ^ byte) as usize]
    })
}
