//! RHO headers and encrypted blocks, including incremental directory traversal.
use super::*;

pub fn checksum(d: &[u8], seed: u32) -> u32 {
    let (mut a, mut b) = (seed & 65535, seed >> 16);
    for &x in d {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    b << 16 | a
}
pub fn xor(d: &[u8], key: u32) -> Vec<u8> {
    let mut k = [0u8; 64];
    let mut w = key ^ 0x8473fbc1;
    for c in k.chunks_exact_mut(4) {
        c.copy_from_slice(&w.to_le_bytes());
        w = w.wrapping_sub(0x7b8c043f);
    }
    d.iter().enumerate().map(|(i, x)| x ^ k[i % 64]).collect()
}
pub(super) fn repeating(d: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    if key.is_empty() {
        return Err(err("RHO_KEY"));
    }
    Ok(d.iter()
        .enumerate()
        .map(|(i, x)| x ^ key[i % key.len()])
        .collect())
}
pub(super) fn words(d: &[u8], key: u32) -> Result<Vec<u8>> {
    if d.len() % 4 != 0 {
        return Err(err("RHO_WORD_ALIGNMENT"));
    }
    let (mut state, mut sum) = (key, 0u32);
    let mut out = Vec::with_capacity(d.len());
    for c in d.chunks_exact(4) {
        let t = &rho_table::WORDS;
        let mask = t[(state & 255) as usize]
            ^ t[256 + ((state >> 8) & 255) as usize]
            ^ t[512 + ((state >> 16) & 255) as usize]
            ^ t[768 + (state >> 24) as usize];
        let w = u32::from_le_bytes(c.try_into().unwrap()) ^ mask ^ sum;
        out.extend(w.to_le_bytes());
        sum = sum.wrapping_add(w);
        state = state.wrapping_add(1);
    }
    Ok(out)
}
// Bounded decompression uses flate2 with a hard output cap. Decoding must reject
// corrupt or truncated streams while preserving allocation behavior.
pub(super) fn name_key(name: &str) -> u32 {
    let d: Vec<u8> = name
        .replace(".rho", "")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    checksum(&d, 0).wrapping_sub(0xa6ee7565)
}
#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct RhoBlock {
    pub(super) index: u32,
    pub(super) offset: u64,
    pub(super) stored_size: u32,
    pub(super) logical_size: u32,
    pub(super) processing_flags: u32,
    pub(super) checksum: u32,
    raw_words: [u32; 2],
}
impl RhoBlock {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self> {
        Ok(Self {
            index: word(bytes, 0)?,
            offset: u64::from(word(bytes, 4)?) * 256,
            stored_size: word(bytes, 8)?,
            logical_size: word(bytes, 12)?,
            processing_flags: word(bytes, 16)?,
            checksum: word(bytes, 20)?,
            raw_words: [word(bytes, 24)?, word(bytes, 28)?],
        })
    }
    pub(super) fn read(value: &Value) -> Result<Self> {
        Self::deserialize(value).map_err(|_| err("RHO_BLOCK_RANGE"))
    }
    pub(super) fn end(&self) -> Result<u64> {
        self.offset
            .checked_add(u64::from(self.stored_size))
            .ok_or_else(|| err("RHO_BLOCK_RANGE"))
    }
    pub(super) fn range(&self) -> Result<[u64; 2]> {
        Ok([self.offset, self.end()?])
    }
    pub(super) fn validate(&self, media_size: u64) -> Result<()> {
        if self.processing_flags & !15 != 0 {
            return Err(err("RHO_BLOCK_PROPERTY"));
        }
        if self.offset % 256 != 0
            || self.offset < 256
            || self.logical_size > 256 * 1024 * 1024
            || self.end()? > media_size
        {
            return Err(err("RHO_BLOCK_RANGE"));
        }
        Ok(())
    }
    pub(super) fn validate_decoded(&self, bytes: &[u8]) -> Result<()> {
        if bytes.len() != self.logical_size as usize {
            return Err(err("RHO_DECODED_SIZE"));
        }
        if self.processing_flags & 1 != 0 && checksum(bytes, 0) != self.checksum {
            return Err(err("RHO_CHECKSUM"));
        }
        Ok(())
    }
}
#[derive(Default)]
pub(super) struct RhoBlockTable {
    records: Vec<RhoBlock>,
    pub(super) ordinals: HashMap<u32, usize>,
}
impl RhoBlockTable {
    pub(super) fn push(&mut self, block: RhoBlock) -> Result<()> {
        if self.ordinals.contains_key(&block.index) {
            return Err(err("RHO_DUPLICATE_BLOCK"));
        }
        self.ordinals.insert(block.index, self.records.len());
        self.records.push(block);
        Ok(())
    }
    pub(super) fn get(&self, index: u32) -> Option<&RhoBlock> {
        self.ordinals
            .get(&index)
            .map(|ordinal| &self.records[*ordinal])
    }
}
#[cfg(test)]
#[test]
fn rho_block_table_preserves_offsets_above_four_gibibytes() {
    let mut words = [0u8; 32];
    words[..4].copy_from_slice(&7u32.to_le_bytes());
    words[4..8].copy_from_slice(&0x0100_0001u32.to_le_bytes());
    words[8..12].copy_from_slice(&16u32.to_le_bytes());
    let block = RhoBlock::parse(&words).unwrap();
    let mut table = RhoBlockTable::default();
    table.push(block).unwrap();
    assert!(table.push(block).is_err());
    let block = table.get(7).unwrap();
    assert_eq!(block.range().unwrap(), [0x1_0000_0100, 0x1_0000_0110]);
    assert!(block.validate(0x1_0000_010f).is_err());
    block.validate(0x1_0000_0110).unwrap();
}
pub(super) fn block_decode(d: &[u8], block: &RhoBlock, key: u32) -> Result<Vec<u8>> {
    let flags = block.processing_flags;
    let mut out = if flags & 2 != 0 {
        inflate(d, block.logical_size as usize, "RHO_ZLIB")?
    } else {
        d.to_vec()
    };
    if flags & 4 != 0 {
        out = xor(&out, key);
    }
    if flags & 8 != 0 {
        return Err(err("RHO_SECONDARY_CIPHER"));
    }
    block.validate_decoded(&out)?;
    Ok(out)
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RhoFile {
    path: String,
    name: String,
    extension: String,
    size: u32,
    file_property: u32,
    data_index: u32,
    data_key: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RhoDirectory<'a> {
    name: &'a str,
    version: &'static str,
    key: u32,
    media_size: u64,
    data_hash: Option<u32>,
    decoded_header: &'a [u8],
    blocks: &'a [RhoBlock],
    files: &'a [RhoFile],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum RhoStep<'a> {
    Read([u64; 2]),
    Done(RhoDirectory<'a>),
}

#[derive(Default)]
pub(super) struct RhoState {
    pub(super) name: String,
    pub(super) size: u64,
    pub(super) key: u32,
    pub(super) max: u64,
    pub(super) version: u32,
    pub(super) header: Vec<u8>,
    pub(super) blocks: RhoBlockTable,
    pub(super) files: Vec<RhoFile>,
    pub(super) queue: VecDeque<(u32, String)>,
    pub(super) visited: HashSet<u32>,
    pub(super) paths: HashSet<String>,
    pub(super) folder: Option<(u32, String)>,
    pub(super) phase: u32,
}
impl RhoState {
    pub(super) fn request(&mut self) -> Result<RhoStep<'_>> {
        if let Some((id, path)) = self.queue.pop_front() {
            if !self.visited.insert(id) {
                return Err(err("RHO_FOLDER_CYCLE"));
            }
            let b = self
                .blocks
                .get(id)
                .ok_or_else(|| err("RHO_MISSING_BLOCK"))?;
            self.folder = Some((id, path));
            self.phase = 2;
            Ok(RhoStep::Read(b.range()?))
        } else {
            self.phase = 3;
            Ok(RhoStep::Done(RhoDirectory {
                name: &self.name,
                version: if self.version == 0 { "1.0" } else { "1.1" },
                key: self.key,
                media_size: self.size,
                data_hash: (self.version == 1)
                    .then(|| word(&self.header, 24))
                    .transpose()?,
                decoded_header: &self.header,
                blocks: &self.blocks.records,
                files: &self.files,
            }))
        }
    }
    pub(super) fn advance(&mut self, d: &[u8]) -> Result<RhoStep<'_>> {
        match self.phase {
            0 => {
                if d.len() != 256 {
                    return Err(err("RHO_TRUNCATED"));
                }
                let sig = utf16(&d[..34], false)?;
                self.version = match sig.trim_end_matches('\0') {
                    "Rh layer spec 1.0" => 0,
                    "Rh layer spec 1.1" => 1,
                    _ => return Err(err("RHO_UNSUPPORTED")),
                };
                self.header = if self.version == 0 {
                    xor(&d[128..256], self.key)
                } else {
                    words(&d[128..256], self.key)?
                };
                let h = &self.header;
                if checksum(&h[4..], 0) != word(h, 0)? {
                    return Err(err("RHO_KEY_OR_MODIFICATION"));
                }
                if word(h, 4)? != 0x10000 + self.version {
                    return Err(err("RHO_VERSION"));
                }
                let count = word(h, 8)? as usize;
                if count == 0 || count > 100000 {
                    return Err(err("RHO_BLOCK_COUNT"));
                }
                let end = 256 + count * 32;
                if end as u64 > self.size {
                    return Err(err("RHO_TRUNCATED"));
                }
                if word(h, if self.version == 0 { 48 } else { 28 })? != 0xfc1f9778 {
                    return Err(err("RHO_HEADER_MAGIC"));
                }
                self.phase = 1;
                Ok(RhoStep::Read([256, end as u64]))
            }
            1 => {
                let mut key = word(&self.header, 12)? ^ self.key;
                for c in d.chunks_exact(32) {
                    let r = if self.version == 0 {
                        repeating(c, &self.header[16..48])?
                    } else {
                        words(c, key)?
                    };
                    key = key.wrapping_add(1);
                    let block = RhoBlock::parse(&r)?;
                    block.validate(self.size)?;
                    self.blocks.push(block)?;
                }
                if self.blocks.records.len() != word(&self.header, 8)? as usize {
                    return Err(err("RHO_TRUNCATED"));
                }
                if self
                    .blocks
                    .records
                    .iter()
                    .map(|block| u64::from(block.logical_size))
                    .sum::<u64>()
                    > self.max
                {
                    return Err(err("RHO_DECODED_LIMIT"));
                }
                let mut ordered: Vec<_> = self.blocks.records.iter().collect();
                ordered.sort_by_key(|block| block.offset);
                for pair in ordered.windows(2) {
                    if pair[0].end()? > pair[1].offset {
                        return Err(err("RHO_BLOCK_OVERLAP"));
                    }
                }
                self.queue.push_back((u32::MAX, String::new()));
                self.request()
            }
            2 => {
                let (id, path) = self.folder.take().ok_or_else(|| err("RHO_STATE"))?;
                let b = self
                    .blocks
                    .get(id)
                    .ok_or_else(|| err("RHO_MISSING_BLOCK"))?;
                let decoded = block_decode(d, b, self.key.wrapping_add(0x2593a9f1))?;
                let mut r = Reader::new(&decoded);
                let folders = r.count()?;
                for _ in 0..folders {
                    let name = r.null()?;
                    if !safe_part(&name) {
                        return Err(err("RHO_UNSAFE_PATH"));
                    }
                    let index = r.u()?;
                    self.queue.push_back((index, join(&path, &name)));
                }
                let count = r.count()?;
                if self.files.len() + count > 200000 {
                    return Err(err("RHO_FILE_COUNT"));
                }
                for _ in 0..count {
                    let base = r.null()?;
                    if !safe_part(&base) {
                        return Err(err("RHO_UNSAFE_PATH"));
                    }
                    let ext = r.u()?;
                    let property = r.u()?;
                    let index = r.u()?;
                    let size = r.u()?;
                    if size > 256 * 1024 * 1024 {
                        return Err(err("RHO_FILE_SIZE"));
                    }
                    let mut extension = String::new();
                    for byte in ext.to_le_bytes() {
                        if byte == 0 {
                            break;
                        }
                        if !(32..=126).contains(&byte) {
                            return Err(err("RHO_EXTENSION"));
                        }
                        extension.push(byte as char);
                    }
                    let name = if extension.is_empty() {
                        base.clone()
                    } else {
                        format!("{}.{}", base, extension)
                    };
                    let p = join(&path, &name);
                    if !self.paths.insert(p.clone()) {
                        return Err(err("RHO_DUPLICATE_PATH"));
                    }
                    let b: Vec<u8> = base.encode_utf16().flat_map(u16::to_le_bytes).collect();
                    let key = checksum(&b, 0)
                        .wrapping_add(ext)
                        .wrapping_add(self.key)
                        .wrapping_sub(0x756de654);
                    self.files.push(RhoFile {
                        path: p,
                        name,
                        extension,
                        size,
                        file_property: property,
                        data_index: index,
                        data_key: key,
                    });
                }
                if r.at != decoded.len() {
                    return Err(err("RHO_DIRECTORY_RANGE"));
                }
                self.request()
            }
            _ => Err(err("RHO_STATE")),
        }
    }
}
pub(super) struct Reader<'a> {
    pub(super) d: &'a [u8],
    pub(super) at: usize,
}
impl<'a> Reader<'a> {
    pub(super) fn new(d: &'a [u8]) -> Self {
        Self { d, at: 0 }
    }
    pub(super) fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let out = self
            .d
            .get(self.at..self.at + n)
            .ok_or_else(|| err("RHO_TRUNCATED"))?;
        self.at += n;
        Ok(out)
    }
    pub(super) fn u(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub(super) fn count(&mut self) -> Result<usize> {
        let c = self.u()? as usize;
        if c > 200000 {
            return Err(err("RHO_DIRECTORY_COUNT"));
        }
        Ok(c)
    }
    pub(super) fn null(&mut self) -> Result<String> {
        let start = self.at;
        loop {
            if self.at + 2 > self.d.len() {
                return Err(err("RHO_STRING"));
            }
            let x = self.take(2)?;
            if x == [0, 0] {
                return utf16(&self.d[start..self.at - 2], false);
            }
        }
    }
}

mod reader;
pub use reader::RhoArchive;
