//! DDS/TGA readers and immutable paint/edge pixel kernels.
//! Texture leases and GPU upload stay with the platform.
use crate::Result;

fn word(bytes: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        bytes
            .get(at..at + 4)
            .ok_or("Texture header truncated")?
            .try_into()
            .unwrap(),
    ))
}

fn size(width: usize, height: usize, channels: usize) -> Result<usize> {
    width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(channels))
        .filter(|n| *n > 0 && *n <= 512 * 1024 * 1024)
        .ok_or("Texture dimensions/budget invalid".into())
}

fn rgba_packet(width: usize, height: usize, pixels: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + pixels.len());
    out.extend_from_slice(&(width as u32).to_le_bytes());
    out.extend_from_slice(&(height as u32).to_le_bytes());
    out.extend(pixels);
    out
}

pub fn tga(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.len() < 18 {
        return Err("TGA header truncated".into());
    }
    let id = bytes[0] as usize;
    let cmap = bytes[1];
    let kind = bytes[2];
    let palette_len = u16::from_le_bytes([bytes[5], bytes[6]]) as usize;
    let palette_bits = bytes[7];
    let width = u16::from_le_bytes([bytes[12], bytes[13]]) as usize;
    let height = u16::from_le_bytes([bytes[14], bytes[15]]) as usize;
    let bits = bytes[16];
    let origin = (bytes[17] & 48) >> 4;
    let output_len = size(width, height, 4)?;
    let indexed = kind == 1 || kind == 9;
    let grey = kind == 3 || kind == 11;
    let rle = kind == 9 || kind == 10 || kind == 11;
    if ![1, 2, 3, 9, 10, 11].contains(&kind) || ![8, 16, 24, 32].contains(&bits) {
        return Err("Unsupported TGA type/pixel size".into());
    }
    if indexed {
        if cmap != 1 || palette_len > 256 || palette_bits != 24 || bits != 8 {
            return Err("Unsupported indexed TGA palette".into());
        }
    } else if cmap != 0 {
        return Err("Unexpected TGA palette".into());
    }
    if grey && bits != 8 && bits != 16 {
        return Err("Unsupported grey TGA pixel size".into());
    }
    let mut at = 18usize.checked_add(id).ok_or("TGA identifier overflow")?;
    if at > bytes.len() {
        return Err("TGA identifier truncated".into());
    }
    let palette = if indexed {
        let n = palette_len * 3;
        let p = bytes.get(at..at + n).ok_or("TGA palette truncated")?;
        at += n;
        p
    } else {
        &[]
    };
    let channels = (bits / 8) as usize;
    let count = size(width, height, channels)?;
    let mut raw = Vec::with_capacity(count);
    if rle {
        while raw.len() < count {
            let run = *bytes.get(at).ok_or("TGA RLE header truncated")?;
            at += 1;
            let n = ((run & 127) as usize + 1) * channels;
            if raw.len() + n > count {
                return Err("TGA RLE exceeds image".into());
            }
            if run & 128 != 0 {
                let pixel = bytes
                    .get(at..at + channels)
                    .ok_or("TGA RLE pixel truncated")?;
                at += channels;
                for _ in 0..n / channels {
                    raw.extend_from_slice(pixel)
                }
            } else {
                raw.extend_from_slice(bytes.get(at..at + n).ok_or("TGA raw run truncated")?);
                at += n;
            }
        }
    } else {
        raw.extend_from_slice(bytes.get(at..at + count).ok_or("TGA pixels truncated")?)
    }
    let mut out = vec![0u8; output_len];
    for (i, p) in raw.chunks_exact(channels).enumerate() {
        let x = if origin & 1 != 0 {
            width - 1 - i % width
        } else {
            i % width
        };
        let y = if origin < 2 {
            height - 1 - i / width
        } else {
            i / width
        };
        let target = (y * width + x) * 4;
        let color = if indexed {
            let at = p[0] as usize * 3;
            [
                palette.get(at + 2).copied().unwrap_or(0),
                palette.get(at + 1).copied().unwrap_or(0),
                palette.get(at).copied().unwrap_or(0),
                255,
            ]
        } else if grey {
            [p[0], p[0], p[0], if bits == 16 { p[1] } else { 255 }]
        } else {
            match bits {
                16 => {
                    let word = u16::from_le_bytes([p[0], p[1]]);
                    [
                        ((word & 31744) >> 7) as u8,
                        ((word & 992) >> 2) as u8,
                        ((word & 31) << 3) as u8,
                        if word & 32768 != 0 { 0 } else { 255 },
                    ]
                }
                24 => [p[2], p[1], p[0], 255],
                32 => [p[2], p[1], p[0], p[3]],
                _ => return Err("Unsupported TGA color pixel size".into()),
            }
        };
        out[target..target + 4].copy_from_slice(&color)
    }
    Ok(rgba_packet(width, height, out))
}

pub fn dds(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.len() < 128 || word(bytes, 0)? != 0x20534444 {
        return Err("Invalid DDS header/magic".into());
    }
    let width = word(bytes, 16)? as usize;
    let height = word(bytes, 12)? as usize;
    size(width, height, 4)?;
    let mut at = word(bytes, 4)? as usize + 4;
    let code = word(bytes, 84)?;
    let (kind, block, channels) = match code {
        0x31545844 => (1, 8, 0),
        0x33545844 => (2, 16, 0),
        0x35545844 => (3, 16, 0),
        0x31435445 => (4, 8, 0),
        0x30315844 => {
            let dxgi = word(bytes, 128)?;
            at = at.checked_add(20).ok_or("DDS offset overflow")?;
            match dxgi {
                96 => (5, 16, 0),
                95 => (6, 16, 0),
                _ => return Err("Unsupported DDS DXGI format".into()),
            }
        }
        _ => {
            let bits = word(bytes, 88)?;
            let r = word(bytes, 92)?;
            let g = word(bytes, 96)?;
            let b = word(bytes, 100)?;
            let a = word(bytes, 104)?;
            if r & 0xff0000 != 0
                && g & 0xff00 != 0
                && b & 0xff != 0
                && ((bits == 32 && a & 0xff000000 != 0) || bits == 24)
            {
                (0, 0, (bits / 8) as usize)
            } else {
                return Err("Unsupported DDS FourCC/channel masks".into());
            }
        }
    };
    let count = if word(bytes, 8)? & 0x20000 != 0 {
        word(bytes, 28)?.max(1) as usize
    } else {
        1
    };
    if count > 32 {
        return Err("DDS mip count budget".into());
    }
    let caps = word(bytes, 112)?;
    let cube = caps & 512 != 0;
    if cube
        && caps & (1024 | 2048 | 4096 | 8192 | 16384 | 32768)
            != (1024 | 2048 | 4096 | 8192 | 16384 | 32768)
    {
        return Err("Incomplete DDS cubemap faces".into());
    }
    let faces = if cube { 6 } else { 1 };
    let mut levels = Vec::new();
    for _ in 0..faces {
        let mut w = width;
        let mut h = height;
        for _ in 0..count {
            let n = if kind == 0 {
                size(w, h, channels)?
            } else {
                w.div_ceil(4)
                    .checked_mul(h.div_ceil(4))
                    .and_then(|n| n.checked_mul(block))
                    .ok_or("DDS mip overflow")?
            };
            let bytes = bytes.get(at..at + n).ok_or("DDS mip truncated")?;
            at += n;
            let data = if kind == 0 {
                bytes
                    .chunks_exact(channels)
                    .flat_map(|p| [p[2], p[1], p[0], if channels == 4 { p[3] } else { 255 }])
                    .collect::<Vec<_>>()
            } else {
                bytes.to_vec()
            };
            levels.push((w as u32, h as u32, data));
            w = (w >> 1).max(1);
            h = (h >> 1).max(1);
        }
    }
    let total = levels.iter().map(|v| v.2.len()).sum::<usize>();
    let mut out = Vec::with_capacity(24 + levels.len() * 12 + total);
    for value in [
        kind,
        width as u32,
        height as u32,
        count as u32,
        faces as u32,
        levels.len() as u32,
    ] {
        out.extend_from_slice(&value.to_le_bytes())
    }
    for (w, h, data) in &levels {
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes())
    }
    for (_, _, data) in levels {
        out.extend(data)
    }
    Ok(out)
}

fn rgb(word: u32) -> [u16; 3] {
    [
        ((word >> 16) & 255) as u16,
        ((word >> 8) & 255) as u16,
        (word & 255) as u16,
    ]
}

fn blend(base: u16, overlay: u16, alpha: u8) -> u8 {
    let a = alpha as u16;
    ((base * (255 - a) / 255) + (overlay * a / 255)).min(255) as u8
}

fn base_color(pixel: &[u8], primary: [u16; 3], high: [u16; 3]) -> [u8; 3] {
    let bright = pixel[..3].iter().any(|v| *v > 127);
    std::array::from_fn(|i| {
        blend(
            primary[i],
            if bright { high[i] } else { pixel[i] as u16 },
            pixel[3],
        )
    })
}

pub fn compose_character(
    body: &[u8],
    high: &[u8],
    primary: u32,
    highlight: u32,
) -> Result<Vec<u8>> {
    if body.len() != high.len() || body.len() % 4 != 0 {
        return Err("Character RGBA size mismatch".into());
    }
    let primary = rgb(primary);
    let highlight = rgb(highlight);
    let mut out = vec![0; body.len()];
    for ((base, overlay), pixel) in body
        .chunks_exact(4)
        .zip(high.chunks_exact(4))
        .zip(out.chunks_exact_mut(4))
    {
        if overlay[..3] == [255, 0, 255] {
            continue;
        }
        let color = base_color(base, primary, highlight);
        for i in 0..3 {
            pixel[i] = blend(color[i] as u16, overlay[i] as u16, overlay[3])
        }
        pixel[3] = 255
    }
    Ok(out)
}

pub fn compose_kart(
    base: &[u8],
    first: &[u8],
    second: &[u8],
    primary: u32,
    high: u32,
    secondary: u32,
    secondary_high: u32,
) -> Result<Vec<u8>> {
    if base.len() != first.len() || base.len() != second.len() || base.len() % 4 != 0 {
        return Err("Kart RGBA size mismatch".into());
    }
    let mut out = vec![0; base.len()];
    for (((base, first), second), pixel) in base
        .chunks_exact(4)
        .zip(first.chunks_exact(4))
        .zip(second.chunks_exact(4))
        .zip(out.chunks_exact_mut(4))
    {
        if first == [255, 0, 255, 255] {
            continue;
        }
        let alternate = first == [0, 255, 255, 255];
        let color = base_color(
            base,
            rgb(if alternate { secondary } else { primary }),
            rgb(if alternate { secondary_high } else { high }),
        );
        let overlay = if alternate { second } else { first };
        for i in 0..3 {
            pixel[i] = blend(color[i] as u16, overlay[i] as u16, overlay[3])
        }
        pixel[3] = 255
    }
    Ok(out)
}

pub fn prepare_effect(bytes: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
    let mut pixels = bytes.to_vec();
    if pixels.len() % 4 != 0 {
        return Err("Effect texture requires RGBA8 pixels".into());
    }
    let alpha = pixels.chunks_exact(4).any(|p| p[3] != 255);
    let black = !alpha && pixels.chunks_exact(4).any(|p| p[..3] == [0, 0, 0]);
    if black {
        for p in pixels.chunks_exact_mut(4) {
            let value = p[..3].iter().copied().max().unwrap();
            p[3] = value;
            if value != 0 {
                for c in &mut p[..3] {
                    *c = ((2 * (*c as u32) * 255 + value as u32) / (2 * value as u32)) as u8
                }
            }
        }
    }
    let count = (width as usize)
        .checked_mul(height as usize)
        .ok_or("Effect texture size overflow")?;
    if count == 0 || count.checked_mul(4) != Some(pixels.len()) {
        return Ok(pixels);
    }
    let mut visited = vec![false; count];
    let mut queue = Vec::with_capacity(count);
    for i in 0..count {
        if pixels[i * 4 + 3] != 0 {
            visited[i] = true;
            queue.push(i)
        }
    }
    let mut head = 0;
    while head < queue.len() {
        let i = queue[head];
        head += 1;
        let x = i % width as usize;
        let y = i / width as usize;
        let neighbors = [
            if x > 0 { Some(i - 1) } else { None },
            if x + 1 < width as usize {
                Some(i + 1)
            } else {
                None
            },
            if y > 0 {
                Some(i - width as usize)
            } else {
                None
            },
            if y + 1 < height as usize {
                Some(i + width as usize)
            } else {
                None
            },
        ];
        for next in neighbors.into_iter().flatten() {
            if visited[next] {
                continue;
            }
            visited[next] = true;
            if pixels[next * 4 + 3] == 0 {
                for c in 0..3 {
                    pixels[next * 4 + c] = pixels[i * 4 + c]
                }
            }
            queue.push(next)
        }
    }
    Ok(pixels)
}
// Paint bleed uses two separate integer divisions and visits neighbors in
// left/right/up/down FIFO order; transparent RGB values depend on that order.

/// Original Decoration DataTexture alpha test; bytes remain a byte ABI.
pub fn rgba_opaque(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.len() % 4 == 0 && bytes.iter().skip(3).step_by(4).all(|v| *v == 255)
}
