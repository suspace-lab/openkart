// KRData envelope wrapper and KSV/KSIMRP replay commands.
use super::{error, Answer};
use openkart_archive::{checksum, xor};
use serde_json::json;

fn word(data: &[u8], offset: usize) -> Result<u32, String> {
    Ok(u32::from_le_bytes(
        data.get(offset..offset + 4)
            .ok_or_else(|| error("offset out of bounds"))?
            .try_into()
            .unwrap(),
    ))
}

fn decode(bytes: &[u8]) -> Result<Vec<u8>, String> {
    openkart_archive::krdata::decode(bytes)
}

/// Wrap already compressed KSV payload bytes in the canonical KRData envelope.
pub fn encode_envelope(data: &[u8], compressed: &[u8]) -> Vec<u8> {
    let mut output = vec![83, 3];
    output.extend(checksum(data, 0).to_le_bytes());
    output.extend(912888630u32.to_le_bytes());
    output.extend((data.len() as i32).to_le_bytes());
    output.extend(xor(compressed, 912888630));
    output
}

pub fn command(
    op: u32,
    a: &[f64],
    compress: impl FnOnce(&[u8]) -> Result<Vec<u8>, &'static str>,
) -> Answer {
    match op {
        4 => {
            let bytes: Vec<u8> = a.iter().map(|v| *v as u8).collect();
            Ok(json!(decode(&bytes)?))
        }
        5 => {
            let data: Vec<u8> = a.iter().map(|v| *v as u8).collect();
            let size = data.len();
            let compressed = compress(&data).map_err(error)?;
            let mut output = vec![83, 3];
            output.extend(checksum(&data, 0).to_le_bytes());
            output.extend(912888630u32.to_le_bytes());
            output.extend((size as i32).to_le_bytes());
            output.extend(xor(&compressed, 912888630));
            Ok(json!(output))
        }
        6 => {
            let mut result = (a.len() as u32).to_le_bytes().to_vec();
            result.extend(a.iter().map(|v| *v as u8));
            Ok(json!(result))
        }
        7 => {
            let bytes: Vec<u8> = a.iter().map(|v| *v as u8).collect();
            if bytes.len() < 4 {
                return Err(error("KSV file is shorter than 4 bytes."));
            }
            let length = word(&bytes, 0)? as usize;
            if length != bytes.len() - 4 {
                return Err(format!(
                    "KSV header length {} does not match file length {}.",
                    length,
                    bytes.len() - 4
                ));
            }
            Ok(json!(decode(&bytes[4..])?))
        }
        8 => {
            let payload: Vec<u8> = a.iter().map(|v| *v as u8).collect();
            if payload.len() + 16 > 64 * 1024 * 1024 {
                return Err(error("enhanced replay cannot exceed 64 MiB."));
            }
            let mut output = b"KSIMRP01".to_vec();
            output.extend((payload.len() as u32).to_le_bytes());
            output.extend(checksum(&payload, 0).to_le_bytes());
            output.extend(payload);
            Ok(json!(output))
        }
        9 => {
            let bytes: Vec<u8> = a.iter().map(|v| *v as u8).collect();
            let invalid = || error("enhanced replay content is invalid or incomplete.");
            if !(16..=64 * 1024 * 1024).contains(&bytes.len()) {
                return Err(invalid());
            }
            if &bytes[..8] != b"KSIMRP01" {
                return Err(error("unsupported enhanced replay version."));
            }
            let payload = &bytes[16..];
            if word(&bytes, 8)? as usize != payload.len()
                || word(&bytes, 12)? != checksum(payload, 0)
            {
                return Err(invalid());
            }
            Ok(json!(payload))
        }
        10 => Ok(json!(
            a.len() >= 6
                && a[..6]
                    .iter()
                    .map(|v| *v as u8)
                    .eq(b"KSIMRP".iter().copied())
        )),
        _ => Err(error("Invalid KRData operation")),
    }
}
