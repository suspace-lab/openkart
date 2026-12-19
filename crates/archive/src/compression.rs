//! Bounded one-shot and incremental archive compression.
use super::*;

pub fn inflate(d: &[u8], limit: usize, code: &str) -> Result<Vec<u8>> {
    InflateState::new(limit).push(d, true).map_err(|failure| {
        if failure == "RHO_DECODED_LIMIT" {
            err(match code {
                "RHO5_ZLIB" => "RHO5_DECODED_SIZE",
                "AAA_ZLIB" => "AAA_DECODED_SIZE",
                _ => "RHO_DECODED_LIMIT",
            })
        } else {
            err(code)
        }
    })
}
pub fn deflate(d: &[u8], level: u32) -> Result<Vec<u8>> {
    let mut encoder =
        flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(level.min(9)));
    encoder
        .write_all(d)
        .map_err(|_| err("RESOURCE_ZLIB_ENCODE"))?;
    encoder.finish().map_err(|_| err("RESOURCE_ZLIB_ENCODE"))
}
pub(super) struct InflateState {
    pub(super) decoder: flate2::Decompress,
    pub(super) total: usize,
    pub(super) limit: usize,
}
impl InflateState {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            decoder: flate2::Decompress::new(true),
            total: 0,
            limit,
        }
    }
    pub(super) fn push(&mut self, input: &[u8], final_chunk: bool) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut consumed = 0;
        loop {
            let mut chunk = [0u8; 16384];
            let before_in = self.decoder.total_in();
            let before_out = self.decoder.total_out();
            let status = self
                .decoder
                .decompress(
                    &input[consumed..],
                    &mut chunk,
                    flate2::FlushDecompress::None,
                )
                .map_err(|_| err("RESOURCE_ZLIB_DECODE"))?;
            let used = (self.decoder.total_in() - before_in) as usize;
            let count = (self.decoder.total_out() - before_out) as usize;
            consumed += used;
            self.total += count;
            if self.total > self.limit {
                return Err(err("RHO_DECODED_LIMIT"));
            }
            out.extend_from_slice(&chunk[..count]);
            if status == flate2::Status::StreamEnd {
                return Ok(out);
            }
            if used == 0 && count == 0 {
                if final_chunk {
                    return Err(err("RESOURCE_ZLIB_TRUNCATED"));
                }
                return Ok(out);
            }
            if consumed == input.len() && count < chunk.len() {
                if final_chunk {
                    return Err(err("RESOURCE_ZLIB_TRUNCATED"));
                }
                return Ok(out);
            }
        }
    }
}
