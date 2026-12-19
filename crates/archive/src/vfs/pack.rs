use super::{crc32c, put_u16, put_u32, read_u16, read_u32, sha256, Hash, MAX_BLOB};
use crate::Result;
use ruzstd::{
    decoding::StreamingDecoder,
    encoding::{compress_to_vec, CompressionLevel},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::io::Read;

pub const STORE: u8 = 0;
pub const DEFLATE: u8 = 1;
pub const ZSTD: u8 = 3;
pub const MICRO: u8 = 4;
pub const MAX_PACK: usize = 256 * 1024 * 1024;
pub const MAX_MICRO: usize = 64 * 1024;
const HEADER: usize = 64;
const ENTRY: usize = 48;
const ALIGN: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub offset: u32,
    pub stored_len: u32,
    pub raw_len: u32,
    pub codec: u8,
    pub sha256: Hash,
}

pub struct Pack {
    pub root: Hash,
    pub entries: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Input {
    pub raw_len: u32,
    pub codec: u8,
}

pub fn supported(codec: u8) -> bool {
    matches!(codec, STORE | DEFLATE | ZSTD | MICRO)
}

pub fn merkle_root(hashes: impl IntoIterator<Item = Hash>) -> Hash {
    let mut leaves: Vec<Hash> = hashes
        .into_iter()
        .map(|hash| {
            let mut digest = Sha256::new();
            digest.update([0]);
            digest.update(hash);
            digest.finalize().into()
        })
        .collect();
    if leaves.is_empty() {
        return sha256(&[]);
    }
    while leaves.len() > 1 {
        let count = leaves.len().div_ceil(2);
        for index in 0..count {
            let left = index * 2;
            let right = (left + 1).min(leaves.len() - 1);
            let mut digest = Sha256::new();
            digest.update([1]);
            digest.update(leaves[left]);
            digest.update(leaves[right]);
            leaves[index] = digest.finalize().into();
        }
        leaves.truncate(count);
    }
    leaves[0]
}

pub(super) fn payload_start(count: usize) -> Result<usize> {
    if !(1..=u16::MAX as usize + 1).contains(&count) {
        return Err("WKPK_COUNT".into());
    }
    Ok((HEADER + ENTRY * count).next_multiple_of(ALIGN))
}

fn micro_header(bytes: &[u8]) -> Result<(usize, Vec<usize>, &[u8])> {
    if bytes.len() < 8 || &bytes[..4] != b"WKMB" {
        return Err("WKPK_MICRO_HEADER".into());
    }
    let first = read_u16(bytes, 4) as usize;
    let count = read_u16(bytes, 6) as usize;
    let end = 8 + count * 2;
    if count == 0 || first + count > u16::MAX as usize + 1 || end >= bytes.len() {
        return Err("WKPK_MICRO_COUNT".into());
    }
    let lengths: Vec<_> = bytes[8..end]
        .chunks_exact(2)
        .map(|b| read_u16(b, 0) as usize)
        .collect();
    if lengths.iter().any(|&length| length == 0 || length >= 8192)
        || lengths.iter().sum::<usize>() > MAX_MICRO
    {
        return Err("WKPK_MICRO_LENGTH".into());
    }
    Ok((first, lengths, &bytes[end..]))
}

fn zstd_decode(bytes: &[u8], raw_len: usize) -> Result<Vec<u8>> {
    if bytes.len() < 6 || bytes[..4] != [0x28, 0xb5, 0x2f, 0xfd] {
        return Err("WKPK_ZSTD_HEADER".into());
    }
    // Bound the frame window before the decoder allocates its history buffer.
    let descriptor = bytes[4];
    if descriptor & 0x20 == 0 {
        let window = bytes[5];
        let base = 1u64 << (10 + (window >> 3));
        if base + base / 8 * (window & 7) as u64 > MAX_BLOB as u64 {
            return Err("WKPK_ZSTD_WINDOW".into());
        }
    } else {
        let size_flag = (descriptor >> 6) as usize;
        let start = 5 + [0, 1, 2, 4][descriptor as usize & 3];
        let end = start + [1, 2, 4, 8][size_flag];
        let size_bytes = bytes.get(start..end).ok_or("WKPK_ZSTD_HEADER")?;
        let mut size = [0; 8];
        size[..size_bytes.len()].copy_from_slice(size_bytes);
        if u64::from_le_bytes(size) + if size_flag == 1 { 256 } else { 0 } != raw_len as u64 {
            return Err("WKPK_ZSTD_LENGTH".into());
        }
    }
    let decoder = StreamingDecoder::new(bytes).map_err(|_| "WKPK_ZSTD_HEADER")?;
    let mut limited = decoder.take(raw_len as u64 + 1);
    let mut output = Vec::with_capacity(raw_len);
    limited
        .read_to_end(&mut output)
        .map_err(|_| "WKPK_ZSTD_DATA")?;
    if output.len() != raw_len || !limited.into_inner().into_inner().is_empty() {
        return Err("WKPK_ZSTD_LENGTH".into());
    }
    Ok(output)
}

type MicroKey = (u32, usize, u32);

struct MicroBlock {
    key: MicroKey,
    encoded: Vec<u8>,
    first: usize,
    offsets: Vec<usize>,
    plain: Vec<u8>,
}

#[derive(Default)]
pub(crate) struct MicroCache {
    blocks: VecDeque<MicroBlock>,
    #[cfg(test)]
    pub(super) decodes: usize,
}

impl MicroCache {
    pub(super) fn close_manifest(&mut self, id: u32) {
        self.blocks.retain(|block| block.key.0 != id);
    }

    fn read(&mut self, key: MicroKey, bytes: &[u8], index: u16, length: usize) -> Result<Vec<u8>> {
        // A pack can be evicted and replaced at the same offset. Compare the
        // bounded stored block so stale plaintext can never hide corrupt bytes.
        let block = match self.blocks.iter().position(|block| block.key == key) {
            Some(slot) => self
                .blocks
                .remove(slot)
                .filter(|block| block.encoded == bytes),
            None => None,
        };
        let block = match block {
            Some(block) => block,
            None => {
                #[cfg(test)]
                {
                    self.decodes += 1;
                }
                MicroBlock::decode(key, bytes)?
            }
        };
        let result = block.read(index, length);
        self.blocks.push_front(block);
        self.blocks.truncate(16);
        result
    }
}

impl MicroBlock {
    fn decode(key: MicroKey, bytes: &[u8]) -> Result<Self> {
        let (first, lengths, frame) = micro_header(bytes)?;
        let mut offsets = Vec::with_capacity(lengths.len() + 1);
        offsets.push(0);
        for length in lengths {
            offsets.push(offsets.last().unwrap() + length);
        }
        let plain = zstd_decode(frame, *offsets.last().unwrap())?;
        Ok(Self {
            key,
            encoded: bytes.to_vec(),
            first,
            offsets,
            plain,
        })
    }

    fn read(&self, index: u16, length: usize) -> Result<Vec<u8>> {
        let slot = (index as usize)
            .checked_sub(self.first)
            .filter(|&slot| slot + 1 < self.offsets.len())
            .ok_or("WKPK_MICRO_ENTRY")?;
        let (start, end) = (self.offsets[slot], self.offsets[slot + 1]);
        if end - start != length {
            return Err("WKPK_MICRO_LENGTH".into());
        }
        Ok(self.plain[start..end].to_vec())
    }
}

pub fn decode_slice(
    bytes: &[u8],
    entry: &Entry,
    index: u16,
    crc: Option<u32>,
    check_sha: bool,
) -> Result<Vec<u8>> {
    decode(bytes, entry, index, crc, check_sha, None)
}

pub(super) fn decode(
    bytes: &[u8],
    entry: &Entry,
    index: u16,
    crc: Option<u32>,
    check_sha: bool,
    micro: Option<(&mut MicroCache, MicroKey)>,
) -> Result<Vec<u8>> {
    let raw_len = entry.raw_len as usize;
    if bytes.len() != entry.stored_len as usize || raw_len > MAX_BLOB {
        return Err("WKPK_SLICE_LENGTH".into());
    }
    let output = match entry.codec {
        STORE => bytes.to_vec(),
        DEFLATE => {
            let mut output = Vec::with_capacity(raw_len);
            flate2::read::DeflateDecoder::new(bytes)
                .take(raw_len as u64 + 1)
                .read_to_end(&mut output)
                .map_err(|_| "WKPK_DEFLATE")?;
            output
        }
        ZSTD => zstd_decode(bytes, raw_len)?,
        MICRO => match micro {
            Some((cache, key)) if bytes.len() <= MAX_MICRO * 2 => {
                cache.read(key, bytes, index, raw_len)?
            }
            _ => {
                let (first, lengths, frame) = micro_header(bytes)?;
                let ordinal = (index as usize)
                    .checked_sub(first)
                    .filter(|&slot| slot < lengths.len())
                    .ok_or("WKPK_MICRO_ENTRY")?;
                if lengths[ordinal] != raw_len {
                    return Err("WKPK_MICRO_LENGTH".into());
                }
                let offset: usize = lengths[..ordinal].iter().sum();
                let plain = zstd_decode(frame, lengths.iter().sum())?;
                plain[offset..offset + raw_len].to_vec()
            }
        },
        _ => return Err("WKPK_CODEC".into()),
    };
    if output.len() != raw_len
        || crc.is_some_and(|value| crc32c(&output) != value)
        || check_sha && sha256(&output) != entry.sha256
    {
        return Err("WKPK_PLAINTEXT".into());
    }
    Ok(output)
}

impl Pack {
    pub fn parse(bytes: &[u8], root: Option<Hash>, wire: Option<Hash>) -> Result<Self> {
        let pack = Self::parse_index(bytes, bytes.len(), root, false)?;
        if wire.is_some_and(|value| sha256(bytes) != value) {
            return Err("WKPK_IDENTITY".into());
        }
        Ok(pack)
    }

    // For private files the caller must match every entry against the already
    // validated manifest. That establishes the Merkle root without rehashing it.
    pub(super) fn local_table(bytes: &[u8], file_len: usize, root: Hash) -> Result<Self> {
        Self::parse_index(bytes, file_len, Some(root), true)
    }

    fn parse_index(
        bytes: &[u8],
        file_len: usize,
        root: Option<Hash>,
        table_only: bool,
    ) -> Result<Self> {
        if bytes.len() < HEADER
            || file_len > MAX_PACK
            || &bytes[..4] != b"WKPK"
            || read_u16(bytes, 4) != 1
            || bytes[6..8]
                .iter()
                .chain(&bytes[52..HEADER])
                .any(|&byte| byte != 0)
            || read_u32(bytes, 16) as usize != file_len
        {
            return Err("WKPK_HEADER".into());
        }
        let count = read_u32(bytes, 8) as usize;
        let start = payload_start(count)?;
        if start != read_u32(bytes, 12) as usize
            || start > bytes.len()
            || (table_only && bytes.len() != start)
            || bytes[HEADER + count * ENTRY..start]
                .iter()
                .any(|&byte| byte != 0)
        {
            return Err("WKPK_TABLE".into());
        }
        let claimed: Hash = bytes[20..52].try_into().unwrap();
        if root.is_some_and(|value| value != claimed) {
            return Err("WKPK_IDENTITY".into());
        }
        let mut entries = Vec::with_capacity(count);
        for row in bytes[HEADER..HEADER + ENTRY * count].chunks_exact(ENTRY) {
            let entry = Entry {
                offset: read_u32(row, 0),
                stored_len: read_u32(row, 4),
                raw_len: read_u32(row, 8),
                codec: row[12],
                sha256: row[16..].try_into().unwrap(),
            };
            if row[13..16] != [0; 3] || !supported(entry.codec) || entry.raw_len as usize > MAX_BLOB
            {
                return Err("WKPK_ENTRY".into());
            }
            entries.push(entry);
        }
        let mut offset = start;
        let mut index = 0;
        while index < count {
            let entry = &entries[index];
            let end = offset
                .checked_add(entry.stored_len as usize)
                .filter(|&end| end <= file_len)
                .ok_or("WKPK_RANGE")?;
            if entry.offset as usize != offset
                || (entry.codec == STORE && entry.raw_len != entry.stored_len)
            {
                return Err("WKPK_RANGE".into());
            }
            let slots = if entry.codec == MICRO && table_only {
                let group = entries[index..].iter().take_while(|row| {
                    row.codec == MICRO
                        && row.offset == entry.offset
                        && row.stored_len == entry.stored_len
                });
                let (mut slots, mut length) = (0, 0);
                for row in group {
                    if !(1..8192).contains(&row.raw_len) {
                        return Err("WKPK_MICRO_LENGTH".into());
                    }
                    slots += 1;
                    length += row.raw_len as usize;
                }
                if slots > u16::MAX as usize || length > MAX_MICRO || end - offset <= 8 + slots * 2
                {
                    return Err("WKPK_MICRO_TABLE".into());
                }
                slots
            } else if entry.codec == MICRO {
                let (first, lengths, _) = micro_header(&bytes[offset..end])?;
                if first != index
                    || first + lengths.len() > count
                    || lengths.iter().enumerate().any(|(slot, length)| {
                        let row = &entries[first + slot];
                        row.offset != entry.offset
                            || row.stored_len != entry.stored_len
                            || row.codec != MICRO
                            || row.raw_len as usize != *length
                    })
                {
                    return Err("WKPK_MICRO_TABLE".into());
                }
                lengths.len()
            } else {
                1
            };
            index += slots;
            offset = end;
        }
        if offset != file_len
            || (!table_only && merkle_root(entries.iter().map(|entry| entry.sha256)) != claimed)
        {
            return Err("WKPK_MERKLE".into());
        }
        Ok(Self {
            root: claimed,
            entries,
        })
    }

    pub fn read(&self, bytes: &[u8], index: u16, crc: Option<u32>) -> Result<Vec<u8>> {
        let entry = self.entries.get(index as usize).ok_or("WKPK_ENTRY")?;
        let start = entry.offset as usize;
        let end = start
            .checked_add(entry.stored_len as usize)
            .ok_or("WKPK_RANGE")?;
        decode_slice(
            bytes.get(start..end).ok_or("WKPK_RANGE")?,
            entry,
            index,
            crc,
            true,
        )
    }
}

pub fn build(
    inputs: &[Input],
    data: &[u8],
    compress: impl Fn(&[u8]) -> Result<Vec<u8>>,
) -> Result<(Vec<u8>, Vec<Entry>)> {
    let start = payload_start(inputs.len())?;
    if data.len() > MAX_PACK {
        return Err("WKPK_SIZE".into());
    }
    let mut members = Vec::with_capacity(inputs.len());
    let mut remaining = data;
    for input in inputs {
        let length = input.raw_len as usize;
        if length > remaining.len()
            || length > MAX_BLOB
            || !supported(input.codec)
            || (input.codec == MICRO && !(1..8192).contains(&length))
        {
            return Err("WKPK_INPUT".into());
        }
        let (member, rest) = remaining.split_at(length);
        members.push(member);
        remaining = rest;
    }
    if !remaining.is_empty() {
        return Err("WKPK_INPUT".into());
    }
    let mut output = vec![0; start];
    let mut entries = Vec::with_capacity(inputs.len());
    let mut index = 0;
    while index < members.len() {
        let codec = inputs[index].codec;
        let offset = output.len() as u32;
        let mut end = index + 1;
        match codec {
            STORE => output.extend_from_slice(members[index]),
            DEFLATE => {
                use std::io::Write;
                let mut encoder =
                    flate2::write::DeflateEncoder::new(&mut output, flate2::Compression::default());
                encoder
                    .write_all(members[index])
                    .map_err(|_| "WKPK_DEFLATE")?;
                encoder.finish().map_err(|_| "WKPK_DEFLATE")?;
            }
            ZSTD => output.extend_from_slice(&compress(members[index])?),
            MICRO => {
                let mut plain = members[index].to_vec();
                while end < members.len()
                    && inputs[end].codec == MICRO
                    && end - index < u16::MAX as usize
                    && plain.len() + members[end].len() <= MAX_MICRO
                {
                    plain.extend_from_slice(members[end]);
                    end += 1;
                }
                output.extend_from_slice(b"WKMB");
                output.extend_from_slice(&(index as u16).to_le_bytes());
                output.extend_from_slice(&((end - index) as u16).to_le_bytes());
                for member in &members[index..end] {
                    output.extend_from_slice(&(member.len() as u16).to_le_bytes());
                }
                output.extend_from_slice(&compress(&plain)?);
            }
            _ => unreachable!(),
        }
        if output.len() > MAX_PACK {
            return Err("WKPK_SIZE".into());
        }
        let stored_len = output.len() as u32 - offset;
        for member in &members[index..end] {
            entries.push(Entry {
                offset,
                stored_len,
                raw_len: member.len() as u32,
                codec,
                sha256: sha256(member),
            });
        }
        index = end;
    }
    let root = merkle_root(entries.iter().map(|entry| entry.sha256));
    write_table(&mut output, start, &entries, root);
    Ok((output, entries))
}

pub(super) fn build_local_store(
    plain: &[u8],
    members: &[&super::manifest::Blob],
    root: Hash,
) -> Result<Vec<u8>> {
    let start = payload_start(members.len())?;
    if plain.len() > MAX_PACK - start {
        return Err("WKPK_SIZE".into());
    }
    let mut entries = Vec::with_capacity(members.len());
    let mut offset = start;
    for member in members {
        entries.push(Entry {
            offset: offset as u32,
            stored_len: member.raw_len,
            raw_len: member.raw_len,
            codec: STORE,
            sha256: member.sha256,
        });
        offset += member.raw_len as usize;
    }
    let mut output = Vec::with_capacity(start + plain.len());
    output.resize(start, 0);
    output.extend_from_slice(plain);
    write_table(&mut output, start, &entries, root);
    Ok(output)
}

fn write_table(output: &mut [u8], start: usize, entries: &[Entry], root: Hash) {
    output[..4].copy_from_slice(b"WKPK");
    put_u16(output, 4, 1);
    put_u32(output, 8, entries.len() as u32);
    put_u32(output, 12, start as u32);
    let wire_len = output.len() as u32;
    put_u32(output, 16, wire_len);
    output[20..52].copy_from_slice(&root);
    for (row, entry) in output[HEADER..start].chunks_exact_mut(ENTRY).zip(entries) {
        put_u32(row, 0, entry.offset);
        put_u32(row, 4, entry.stored_len);
        put_u32(row, 8, entry.raw_len);
        row[12] = entry.codec;
        row[16..].copy_from_slice(&entry.sha256);
    }
}

pub fn encode_zstd(plain: &[u8]) -> Result<Vec<u8>> {
    Ok(compress_to_vec(plain, CompressionLevel::Fastest))
}
