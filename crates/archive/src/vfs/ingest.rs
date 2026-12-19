use super::manifest::Manifest;
use super::{crc32c, pack, read_u16, read_u32, sha256, Hash, ERAS};
use crate::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const HEADER: usize = 44;
const RECORD: usize = 24;
pub const RHO: u8 = 0;
pub const RHO5: u8 = 1;
pub const LOOSE: u8 = 2;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    pub blob_id: u32,
    pub kind: u8,
    pub legacy: bool,
    pub key: u32,
    pub size: u32,
    pub data_hash: Option<u32>,
    pub container: String,
    pub member: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recipe {
    pub era: u8,
    pub aaa_sha256: Hash,
    pub origins: Vec<Origin>,
}

fn field(bytes: &mut &[u8], length: usize) -> Result<String> {
    let value = bytes.get(..length).ok_or("WKLM_TRUNCATED")?;
    *bytes = &bytes[length..];
    std::str::from_utf8(value)
        .map(str::to_owned)
        .map_err(|_| "WKLM_UTF8".into())
}

impl Recipe {
    pub fn parse(mut bytes: &[u8]) -> Result<Self> {
        if bytes.len() < HEADER
            || &bytes[..4] != b"WKLM"
            || read_u16(bytes, 4) != 1
            || bytes[6] as usize >= ERAS.len()
            || bytes[7] != 0
        {
            return Err("WKLM_HEADER".into());
        }
        let era = bytes[6];
        let count = read_u32(bytes, 8) as usize;
        let aaa_sha256 = bytes[12..44].try_into().unwrap();
        bytes = &bytes[HEADER..];
        if count > bytes.len() / RECORD {
            return Err("WKLM_COUNT".into());
        }
        let mut origins = Vec::with_capacity(count);
        for _ in 0..count {
            let row = bytes.get(..RECORD).ok_or("WKLM_TRUNCATED")?;
            if row[5] > 1 || row[6] > 1 || row[7] != 0 {
                return Err("WKLM_ORIGIN".into());
            }
            bytes = &bytes[RECORD..];
            let container = field(&mut bytes, read_u16(row, 20) as usize)?;
            let member = field(&mut bytes, read_u16(row, 22) as usize)?;
            origins.push(Origin {
                blob_id: read_u32(row, 0),
                kind: row[4],
                legacy: row[5] == 1,
                key: read_u32(row, 8),
                size: read_u32(row, 12),
                data_hash: (row[6] == 1).then(|| read_u32(row, 16)),
                container,
                member,
            });
        }
        if !bytes.is_empty() {
            return Err("WKLM_TRAILING_DATA".into());
        }
        Ok(Self {
            era,
            aaa_sha256,
            origins,
        })
    }

    pub fn validate(&self, manifest: &Manifest) -> Result<()> {
        if self.era as usize >= ERAS.len()
            || self
                .origins
                .windows(2)
                .any(|pair| pair[0].blob_id >= pair[1].blob_id)
        {
            return Err("WKLM_ORDER".into());
        }
        let mut expected: HashSet<u32> = manifest
            .entries(self.era as usize)
            .map(|(_, blob)| blob)
            .collect();
        for row in &self.origins {
            if !expected.remove(&row.blob_id)
                || !matches!(row.kind, RHO | RHO5 | LOOSE)
                || !crate::safe_part(&row.container)
                || row.container.contains(':')
                || !crate::safe_path(&row.member)
                || row.member.contains(':')
                || row.container.len() > u16::MAX as usize
                || row.member.len() > u16::MAX as usize
                || (row.kind != RHO && (row.key != 0 || row.legacy || row.data_hash.is_some()))
            {
                return Err("WKLM_ORIGIN".into());
            }
        }
        if !expected.is_empty() {
            return Err("WKLM_ERA_CLOSURE".into());
        }
        Ok(())
    }

    pub fn encode(&self, manifest: &Manifest) -> Result<Vec<u8>> {
        self.validate(manifest)?;
        let mut output = b"WKLM\x01\x00".to_vec();
        output.extend_from_slice(&[self.era, 0]);
        output.extend_from_slice(&(self.origins.len() as u32).to_le_bytes());
        output.extend_from_slice(&self.aaa_sha256);
        for row in &self.origins {
            output.extend_from_slice(&row.blob_id.to_le_bytes());
            output.extend_from_slice(&[
                row.kind,
                u8::from(row.legacy),
                u8::from(row.data_hash.is_some()),
                0,
            ]);
            output.extend_from_slice(&row.key.to_le_bytes());
            output.extend_from_slice(&row.size.to_le_bytes());
            output.extend_from_slice(&row.data_hash.unwrap_or_default().to_le_bytes());
            output.extend_from_slice(&(row.container.len() as u16).to_le_bytes());
            output.extend_from_slice(&(row.member.len() as u16).to_le_bytes());
            output.extend_from_slice(row.container.as_bytes());
            output.extend_from_slice(row.member.as_bytes());
        }
        Ok(output)
    }

    pub fn origins_for(&self, manifest: &Manifest, packlet: usize) -> Result<Vec<&Origin>> {
        manifest
            .pack_members(packlet)?
            .iter()
            .map(|&id| {
                self.origins
                    .binary_search_by_key(&(id as u32), |row| row.blob_id)
                    .map(|index| &self.origins[index])
                    .map_err(|_| "NotFound".into())
            })
            .collect()
    }
}

pub fn transcode(manifest: &Manifest, packlet: usize, mut data: &[u8]) -> Result<Vec<u8>> {
    let plain = data;
    let mut members = Vec::new();
    for &id in manifest.pack_members(packlet)? {
        let member = &manifest.blobs[id];
        let size = member.raw_len as usize;
        let bytes = data.get(..size).ok_or("WKLM_PLAINTEXT")?;
        data = &data[size..];
        if sha256(bytes) != member.sha256 || crc32c(bytes) != member.crc32c {
            return Err("WKLM_PLAINTEXT".into());
        }
        members.push(member);
    }
    if !data.is_empty() {
        return Err("WKLM_PLAINTEXT".into());
    }
    pack::build_local_store(
        plain,
        &members,
        manifest.packlets[packlet].content_merkle_root,
    )
}
