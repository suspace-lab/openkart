//! RHO5 keys, encrypted file tables, and payload offsets.
use super::*;

fn double(b: u8, p: u8) -> u8 {
    (b << 1) ^ if b & 128 != 0 { p } else { 0 }
}
fn mul(a: u8, b: u8) -> u8 {
    let (mut a, mut b, mut out) = (a, b, 0);
    for _ in 0..8 {
        if b & 1 != 0 {
            out ^= a;
        }
        a = double(a, 0x1b);
        b >>= 1;
    }
    out
}
fn substitute(b: u8) -> u8 {
    let (mut inverse, mut factor, mut e) = (1u8, b, 254u32);
    while e > 0 {
        if e & 1 != 0 {
            inverse = mul(inverse, factor);
        }
        factor = mul(factor, factor);
        e >>= 1;
    }
    if b == 0 {
        inverse = 0;
    }
    inverse
        ^ inverse.rotate_left(1)
        ^ inverse.rotate_left(2)
        ^ inverse.rotate_left(3)
        ^ inverse.rotate_left(4)
        ^ 0x63
}
fn alpha(mut b: u8, e: usize) -> u8 {
    for _ in 0..e {
        b = double(b, 0xa9);
    }
    b
}
pub(super) fn tables() -> [[u32; 256]; 6] {
    let mut t = [[0u32; 256]; 6];
    for x in 0..256 {
        let b = substitute(x as u8);
        let d = double(b, 0x1b);
        let w = (d as u32) << 24 | ((d ^ b) as u32) << 16 | (b as u32) << 8 | b as u32;
        for i in 0..4 {
            t[i][x] = w.rotate_right(i as u32 * 8);
        }
        t[4][x] = (alpha(x as u8, 16) as u32) << 24
            | (alpha(x as u8, 39) as u32) << 16
            | (alpha(x as u8, 6) as u32) << 8
            | alpha(x as u8, 64) as u32;
        t[5][x] = (alpha(x as u8, 23) as u32) << 24
            | (alpha(x as u8, 245) as u32) << 16
            | (alpha(x as u8, 48) as u32) << 8
            | alpha(x as u8, 239) as u32;
    }
    t
}
thread_local! {static TABLES:[[u32;256];6]=tables();}
pub(super) fn rho5(d: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    if key.len() < 16 {
        return Err(err("RHO5_KEY"));
    }
    TABLES.with(|t| {
        let (mut state, mut r1, mut r2) = ([0u32; 16], 0u32, 0u32);
        for i in 0..4 {
            let mut w = 0u32;
            for &b in &key[i * 4..i * 4 + 4] {
                w = (w << 8) | (b as i8 as i32 as u32);
            }
            state[15 - i] = w;
            state[11 - i] = !w;
            state[7 - i] = w;
            state[3 - i] = !w;
        }
        let mut clock = |init: bool| {
            let feedback = if init {
                r1.wrapping_add(state[15]) ^ r2
            } else {
                0
            };
            let next = (state[0] << 8)
                ^ t[5][(state[0] >> 24) as usize]
                ^ state[2]
                ^ (state[11] >> 8)
                ^ t[4][(state[11] & 255) as usize]
                ^ feedback;
            let a = r2.wrapping_add(state[5]);
            let b = t[0][(r1 >> 24) as usize]
                ^ t[1][((r1 >> 16) & 255) as usize]
                ^ t[2][((r1 >> 8) & 255) as usize]
                ^ t[3][(r1 & 255) as usize];
            state.copy_within(1..16, 0);
            state[15] = next;
            r1 = a;
            r2 = b;
            a.wrapping_add(next) ^ b ^ state[0]
        };
        for _ in 0..32 {
            clock(true);
        }
        let mut out = Vec::with_capacity(d.len());
        for c in d.chunks(4) {
            let mut raw = [0u8; 4];
            raw[..c.len()].copy_from_slice(c);
            let w = u32::from_le_bytes(raw)
                .wrapping_sub(clock(false))
                .to_le_bytes();
            out.extend_from_slice(&w[..c.len()]);
        }
        Ok(out)
    })
}
pub(super) fn seed(region: &str) -> Result<&'static str> {
    match region {
        "CN" => Ok("d$Bjgfc8@dH4TQ?k"),
        "KR" => Ok("y&errfV6GRS!e8JL"),
        "TW" => Ok("t5rHKg-g9BA7%=qD"),
        _ => Err(err("RHO5_REGION")),
    }
}
pub(super) fn rho5_key(name: &str, seed: &str, reverse: bool) -> Vec<u8> {
    let chars: Vec<u16> = format!("{}{}", name.to_lowercase(), seed)
        .encode_utf16()
        .collect();
    (0..128)
        .map(|i| {
            if reverse {
                (chars[chars.len() - 1 - i % chars.len()] as usize * (2 + i % 3) + i) as u8
            } else {
                (chars[i % chars.len()] as usize + i) as u8
            }
        })
        .collect()
}
pub(super) fn payload_key(md5: &[u8], seed: &str, path: &str) -> Result<Vec<u8>> {
    if md5.len() != 16 || path.is_empty() {
        return Err(err("RHO5_KEY"));
    }
    let mut hash = 0x811c9dc5u32;
    for c in seed.encode_utf16() {
        hash = (hash ^ c as u32).wrapping_mul(0x1000193);
    }
    let digits: Vec<usize> = hash
        .to_string()
        .bytes()
        .map(|x| (x - 48) as usize)
        .collect();
    let chars: Vec<u16> = path.encode_utf16().collect();
    Ok((0..128)
        .map(|i| {
            let parity = digits[i % digits.len()] & 1;
            let next = digits[(i + 1) % digits.len()];
            let index = (digits[(i + 2) % digits.len()] + i) & 15;
            let factor = ((next + i) % 5 + md5[index] as usize + parity) & 255;
            (factor * (chars[i % chars.len()] as usize & 255) + i) as u8
        })
        .collect())
}
pub(super) fn offsets(name: &str) -> (usize, usize) {
    let sum: usize = name.to_lowercase().encode_utf16().map(|c| c as usize).sum();
    let h = sum % 312 + 30;
    (h, h + (sum * 3) % 212 + 42)
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Rho5File {
    path: String,
    record_checksum: u32,
    pipeline_flags: u32,
    offset_blocks: u32,
    decompressed_size: u32,
    compressed_size: u32,
    md5: [u8; 16],
    payload_start: u64,
}

pub(super) fn rho5_table(
    d: &[u8],
    count: usize,
    table_offset: usize,
    media_size: usize,
) -> Result<Vec<Rho5File>> {
    if count > 100000 {
        return Err(err("RHO5_HEADER"));
    }
    let mut r = Reader::new(d);
    let mut entries = Vec::new();
    for _ in 0..count {
        let len = r.u()? as usize;
        if len == 0 || len > 4096 {
            return Err(err("RHO5_PATH_LENGTH"));
        }
        let path = utf16(r.take(len * 2)?, true)?;
        if !safe_path(&path) {
            return Err(err("RHO5_UNSAFE_PATH"));
        }
        let check = r.u()?;
        let flags = r.u()?;
        let offset = r.u()?;
        let size = r.u()?;
        let compressed = r.u()?;
        let mut md5 = [0; 16];
        md5.copy_from_slice(r.take(16)?);
        if flags & !7 != 0 {
            return Err(err("RHO5_PIPELINE_FLAGS"));
        }
        if compressed > 256 * 1024 * 1024 || size > 512 * 1024 * 1024 {
            return Err(err("RHO5_FILE_SIZE"));
        }
        let sum = md5.iter().fold(
            flags
                .wrapping_add(offset)
                .wrapping_add(size)
                .wrapping_add(compressed),
            |a, b| a.wrapping_add(*b as u32),
        );
        if sum != check {
            return Err(err("RHO5_FILE_CHECKSUM"));
        }
        entries.push(Rho5File {
            path,
            record_checksum: check,
            pipeline_flags: flags,
            offset_blocks: offset,
            decompressed_size: size,
            compressed_size: compressed,
            md5,
            payload_start: 0,
        });
    }
    let begin = (table_offset + r.at + 1023) / 1024 * 1024;
    if begin > media_size {
        return Err(err("RHO5_DATA_BEGIN"));
    }
    for e in &mut entries {
        let start = begin as u64 + u64::from(e.offset_blocks) * 1024;
        if start + u64::from(e.compressed_size) > media_size as u64 {
            return Err(err("RHO5_PAYLOAD_RANGE"));
        }
        e.payload_start = start;
    }
    let mut sorted: Vec<_> = entries.iter().collect();
    sorted.sort_by_key(|e| e.payload_start);
    for p in sorted.windows(2) {
        if p[0].payload_start + u64::from(p[0].compressed_size) > p[1].payload_start {
            return Err(err("RHO5_PAYLOAD_OVERLAP"));
        }
    }
    Ok(entries)
}

struct Rho5Part {
    name: String,
    file: std::fs::File,
    seed: &'static str,
    entries: Vec<Rho5File>,
}

impl Rho5Part {
    fn open(path: &std::path::Path, region: Option<&str>) -> Result<Self> {
        use std::io::{Read, Seek, SeekFrom};
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| err("RHO5_FILENAME"))?;
        let mut file =
            std::fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let size = file
            .metadata()
            .map_err(|error| format!("{}: {error}", path.display()))?
            .len() as usize;
        let (header_at, table_at) = offsets(name);
        if header_at + 9 > size || table_at >= size {
            return Err(err("RHO5_HEADER_RANGE"));
        }
        file.seek(SeekFrom::Start(header_at as u64))
            .map_err(|error| error.to_string())?;
        let mut header = [0u8; 9];
        file.read_exact(&mut header)
            .map_err(|error| error.to_string())?;
        let preferred = region.and_then(region_seed);
        let mut seeds = Vec::with_capacity(3);
        if let Some(seed) = preferred {
            seeds.push(seed);
        }
        for name in ["CN", "KR", "TW"] {
            let seed = seed(name)?;
            if !seeds.contains(&seed) {
                seeds.push(seed);
            }
        }
        let mut last_error = err("RHO5_HEADER");
        for seed_text in seeds {
            let decoded = match rho5(&header, &rho5_key(name, seed_text, false)) {
                Ok(decoded) if decoded.len() >= 9 => decoded,
                Ok(_) => {
                    last_error = err("RHO5_HEADER_RANGE");
                    continue;
                }
                Err(error) => {
                    last_error = error;
                    continue;
                }
            };
            let check = word(&decoded, 0)?;
            let version = decoded[4];
            let count = word(&decoded, 5)? as usize;
            if version != 2
                || count > 100000
                || check != (version as u32).wrapping_add(count as u32)
            {
                last_error = err("RHO5_HEADER");
                continue;
            }
            let available = size - table_at;
            let mut length = count
                .saturating_mul(192)
                .saturating_add(1024)
                .max(64 * 1024)
                .min(available);
            loop {
                file.seek(SeekFrom::Start(table_at as u64))
                    .map_err(|error| error.to_string())?;
                let mut raw = vec![0u8; length];
                file.read_exact(&mut raw)
                    .map_err(|error| error.to_string())?;
                let decoded_table = match rho5(&raw, &rho5_key(name, seed_text, true)) {
                    Ok(decoded) => decoded,
                    Err(error) => {
                        last_error = error;
                        break;
                    }
                };
                match rho5_table(&decoded_table, count, table_at, size) {
                    Ok(entries) => {
                        return Ok(Self {
                            name: name.to_owned(),
                            file,
                            seed: seed_text,
                            entries,
                        });
                    }
                    Err(error)
                        if (error == "RHO_TRUNCATED" || error == "RHO5_TABLE_TRUNCATED")
                            && length < available =>
                    {
                        length = length.saturating_mul(2).min(available);
                    }
                    Err(error) => {
                        last_error = error;
                        break;
                    }
                }
            }
        }
        Err(last_error)
    }
}

fn region_seed(region: &str) -> Option<&'static str> {
    match region.to_ascii_uppercase().as_str() {
        "CN" => seed("CN").ok(),
        "KR" => seed("KR").ok(),
        "TW" => seed("TW").ok(),
        _ => None,
    }
}

/// A logical RHO5 archive assembled from one or more part files.
pub struct Rho5Archive {
    parts: Vec<Rho5Part>,
    index: HashMap<String, (usize, usize)>,
}

impl Rho5Archive {
    /// Open and index every part belonging to one logical RHO5 archive.
    pub fn open(files: &[std::path::PathBuf], region: Option<&str>) -> Result<Self> {
        let mut parts = Vec::with_capacity(files.len());
        let mut index = HashMap::new();
        for (part_index, path) in files.iter().enumerate() {
            let part = Rho5Part::open(path, region)?;
            for (entry_index, entry) in part.entries.iter().enumerate() {
                if index
                    .insert(entry.path.to_lowercase(), (part_index, entry_index))
                    .is_some()
                {
                    return Err(err("RHO5_DUPLICATE_PATH"));
                }
            }
            parts.push(part);
        }
        Ok(Self { parts, index })
    }

    pub fn entries(&self) -> impl Iterator<Item = &str> {
        self.parts
            .iter()
            .flat_map(|part| part.entries.iter().map(|entry| entry.path.as_str()))
    }

    pub fn contains(&self, path: &str) -> bool {
        self.index.contains_key(&path.to_lowercase())
    }

    /// Part filename for an exact canonical archive entry.
    pub fn source_name(&self, path: &str) -> Option<&str> {
        let &(part, _) = self.index.get(&path.to_lowercase())?;
        Some(&self.parts[part].name)
    }

    pub fn read(&mut self, path: &str) -> Result<Vec<u8>> {
        use std::io::{Read, Seek, SeekFrom};
        let &(part_index, entry_index) = self
            .index
            .get(&path.to_lowercase())
            .ok_or_else(|| format!("archive entry missing: {path}"))?;
        let (payload_start, compressed_size, flags, decompressed_size, md5, entry_path, seed) = {
            let part = &self.parts[part_index];
            let entry = &part.entries[entry_index];
            (
                entry.payload_start,
                entry.compressed_size as usize,
                entry.pipeline_flags,
                entry.decompressed_size as usize,
                entry.md5,
                entry.path.clone(),
                part.seed,
            )
        };
        let file = &mut self.parts[part_index].file;
        let mut data = vec![0u8; compressed_size];
        file.seek(SeekFrom::Start(payload_start))
            .and_then(|_| file.read_exact(&mut data))
            .map_err(|error| error.to_string())?;
        let key = payload_key(&md5, seed, &entry_path)?;
        if flags & 4 != 0 {
            let length = data.len().min(1024);
            let decoded = rho5(&data[..length], &key)?;
            data[..length].copy_from_slice(&decoded);
        }
        if flags & 2 != 0 {
            data = rho5(&data, &key)?;
        }
        if flags & 1 != 0 {
            data = inflate(&data, decompressed_size, "RHO5_ZLIB")?;
        }
        if data.len() != decompressed_size {
            return Err(err("RHO5_DECODED_SIZE"));
        }
        let digest = md5::compute(&data);
        if digest.0.as_slice() != md5.as_slice() {
            return Err(err("RHO5_MD5"));
        }
        Ok(data)
    }
}

#[cfg(test)]
#[test]
fn rho5_table_keeps_wire_entries_in_source_order_and_rejects_overlaps() {
    fn record(table: &mut Vec<u8>, path: u16, offset: u32) {
        table.extend(1_u32.to_le_bytes());
        table.extend(path.to_le_bytes());
        for word in [24 + offset, 0, offset, 4, 4] {
            table.extend(word.to_le_bytes());
        }
        table.extend([1; 16]);
    }

    let mut table = Vec::new();
    record(&mut table, 'b' as u16, 1);
    record(&mut table, 'a' as u16, 0);
    let entries = rho5_table(&table, 2, 256, 2052).unwrap();
    let digest = [1; 16];
    assert_eq!(
        json!(entries),
        json!([
            {"path":"b","recordChecksum":25,"pipelineFlags":0,"offsetBlocks":1,
                "decompressedSize":4,"compressedSize":4,"md5":digest,"payloadStart":2048},
            {"path":"a","recordChecksum":24,"pipelineFlags":0,"offsetBlocks":0,
                "decompressedSize":4,"compressedSize":4,"md5":digest,"payloadStart":1024}
        ])
    );
    assert_eq!(
        rho5_table(&table, 2, 256, 2051).err().as_deref(),
        Some("RHO5_PAYLOAD_RANGE")
    );
    table.truncate(table.len() / 2);
    record(&mut table, 'a' as u16, 1);
    assert_eq!(
        rho5_table(&table, 2, 256, 2052).err().as_deref(),
        Some("RHO5_PAYLOAD_OVERLAP")
    );
}
