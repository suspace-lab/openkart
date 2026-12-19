// KRData envelope and bounded imported zlib/gzip streams. Canonical deflate
// output must remain byte-identical across backends.
use crate::{checksum, xor, Result};
use std::io::Read;

const BROKEN: &str = "KSV compressed content is corrupt or incomplete.";
const OVERSIZE: &str = "KSV decompressed content exceeds the declared size.";

fn inflate(data: &[u8], size: usize) -> Result<Vec<u8>> {
    let mut output = Vec::with_capacity(size.min(16384));
    let mut chunk = [0u8; 16384];
    let mut pending = 0;
    let mut offset = 0;
    loop {
        if data.get(offset..offset + 2) == Some(&[31, 139]) {
            // Mature gzip reader validates optional headers, trailer CRC and ISIZE.
            let mut decoder = flate2::bufread::GzDecoder::new(&data[offset..]);
            loop {
                let count = decoder.read(&mut chunk[pending..]).map_err(|_| BROKEN)?;
                pending += count;
                if pending == chunk.len() {
                    if output.len() + pending > size {
                        return Err(OVERSIZE.into());
                    }
                    output.extend_from_slice(&chunk);
                    pending = 0;
                }
                if count == 0 {
                    break;
                }
            }
            offset = data.len() - decoder.get_ref().len();
        } else {
            let mut decoder = flate2::Decompress::new(true);
            loop {
                let before_in = decoder.total_in();
                let before_out = decoder.total_out();
                // miniz Finish requires a whole-stream output buffer. Streaming
                // None preserves 16KiB emissions; explicit StreamEnd/no-progress
                // below still rejects truncated or unfinished input.
                let status = decoder
                    .decompress(
                        &data[offset..],
                        &mut chunk[pending..],
                        flate2::FlushDecompress::None,
                    )
                    .map_err(|_| BROKEN)?;
                let used = (decoder.total_in() - before_in) as usize;
                let count = (decoder.total_out() - before_out) as usize;
                offset += used;
                pending += count;
                if pending == chunk.len() {
                    if output.len() + pending > size {
                        return Err(OVERSIZE.into());
                    }
                    output.extend_from_slice(&chunk);
                    pending = 0;
                }
                if status == flate2::Status::StreamEnd {
                    break;
                }
                if used == 0 && count == 0 {
                    return Err(BROKEN.into());
                }
            }
        }
        // Decoding resets at a nonzero trailing byte, including mixed gzip and
        // zlib members; a zero suffix terminates the successfully ended stream.
        if offset == data.len() || data[offset] == 0 {
            break;
        }
    }
    if output.len() + pending > size {
        return Err(OVERSIZE.into());
    }
    output.extend_from_slice(&chunk[..pending]);
    if output.len() != size {
        return Err(BROKEN.into());
    }
    Ok(output)
}

fn word(data: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        data.get(offset..offset + 4)
            .ok_or("offset out of bounds")?
            .try_into()
            .unwrap(),
    ))
}

pub fn decode(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.len() < 6 {
        return Err("KSV KRData header is truncated.".into());
    }
    if bytes[0] != 83 {
        return Err("KSV content is not in KRData format.".into());
    }
    let flags = bytes[1];
    let sum = word(bytes, 2)?;
    let mut offset = 6;
    let key = if flags & 2 != 0 {
        let value = word(bytes, offset)?;
        offset += 4;
        value
    } else {
        0
    };
    let size = if flags & 1 != 0 {
        let value = word(bytes, offset)? as i32;
        offset += 4;
        if !(0..=4 * 1024 * 1024).contains(&value) {
            return Err("KSV decompressed content exceeds the 4 MiB limit.".into());
        }
        value as usize
    } else {
        0
    };
    let payload = if flags & 2 != 0 {
        xor(&bytes[offset..], key)
    } else {
        bytes[offset..].to_vec()
    };
    let decoded = if flags & 1 != 0 {
        inflate(&payload, size)?
    } else {
        payload
    };
    if checksum(&decoded, 0) != sum {
        return Err("KSV KRData checksum mismatch.".into());
    }
    Ok(decoded)
}
// Bounded 16KiB streaming emission preserves the exact output limit and
// mixed-member/zero-suffix semantics around the Rust codecs. A single-allocation
// decoder may reduce copies; it must preserve the corrupt/truncated/gzip/
// concatenated/error-priority corpus and CPU behavior.
