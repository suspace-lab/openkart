use crate::Result;

pub fn decode_dxt(bytes: &[u8], width: usize, height: usize, format: &str) -> Result<Vec<u8>> {
    if width == 0 || height == 0 {
        return Err("DXT dimensions must be positive".into());
    }
    let block = if format == "DXT1" { 8 } else { 16 };
    let expected = width
        .div_ceil(4)
        .checked_mul(height.div_ceil(4))
        .and_then(|n| n.checked_mul(block))
        .ok_or("DXT dimensions overflow")?;
    if bytes.len() != expected {
        return Err("DXT mip length mismatch".into());
    }
    let size = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(4))
        .filter(|n| *n <= 512 * 1024 * 1024)
        .ok_or("DXT decoded size limit")?;
    let mut out = vec![0; size];
    let mut offset = 0;
    for y in (0..height).step_by(4) {
        for x in (0..width).step_by(4) {
            let c = offset + block - 8;
            let a = u16::from_le_bytes([bytes[c], bytes[c + 1]]);
            let b = u16::from_le_bytes([bytes[c + 2], bytes[c + 3]]);
            let mut colors = [[0u8; 4]; 4];
            for (i, value) in [a, b].into_iter().enumerate() {
                let r = (value >> 11) as u8;
                let g = ((value >> 5) & 63) as u8;
                let blue = (value & 31) as u8;
                colors[i] = [
                    (r << 3) | (r >> 2),
                    (g << 2) | (g >> 4),
                    (blue << 3) | (blue >> 2),
                    255,
                ]
            }
            let transparent = format == "DXT1" && a <= b;
            let divisor = if transparent { 2 } else { 3 };
            for i in 0..3 {
                colors[2][i] =
                    (((divisor - 1) * colors[0][i] as u16 + colors[1][i] as u16) / divisor) as u8;
                colors[3][i] = if transparent {
                    0
                } else {
                    ((colors[0][i] as u16 + 2 * colors[1][i] as u16) / 3) as u8
                }
            }
            colors[2][3] = 255;
            colors[3][3] = if transparent { 0 } else { 255 };
            let mut alpha = [255u8; 16];
            if format != "DXT1" {
                if format == "DXT3" {
                    for i in 0..16 {
                        alpha[i] = ((bytes[offset + i / 2] >> ((i & 1) * 4)) & 15) * 17
                    }
                } else {
                    let a = bytes[offset] as u16;
                    let b = bytes[offset + 1] as u16;
                    let steps = if a > b { 7 } else { 5 };
                    let mut palette = [0u8; 8];
                    palette[0] = a as u8;
                    palette[1] = b as u8;
                    palette[7] = 255;
                    for i in 1..steps {
                        palette[i + 1] =
                            (((steps - i) as u16 * a + i as u16 * b) / steps as u16) as u8
                    }
                    for half in 0..2 {
                        let start = offset + 2 + half * 3;
                        let mut bits = bytes[start] as u32
                            | ((bytes[start + 1] as u32) << 8)
                            | ((bytes[start + 2] as u32) << 16);
                        for i in 0..8 {
                            alpha[half * 8 + i] = palette[(bits & 7) as usize];
                            bits >>= 3
                        }
                    }
                }
            }
            let indices = u32::from_le_bytes(bytes[c + 4..c + 8].try_into().unwrap());
            for row in 0..4.min(height - y) {
                for col in 0..4.min(width - x) {
                    let pixel = row * 4 + col;
                    let color = colors[((indices >> (pixel * 2)) & 3) as usize];
                    let target = ((y + row) * width + x + col) * 4;
                    out[target..target + 3].copy_from_slice(&color[..3]);
                    out[target + 3] = color[3] & alpha[pixel]
                }
            }
            offset += block;
        }
    }
    Ok(out)
}

fn png_crc(bytes: &[u8]) -> u32 {
    let mut crc = 0xffffffffu32;
    for b in bytes {
        crc ^= *b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 != 0 { 0xedb88320 } else { 0 }
        }
    }
    crc ^ 0xffffffff
}

fn png_pass(
    data: &[u8],
    offset: &mut usize,
    width: usize,
    height: usize,
    channels: usize,
) -> Result<Vec<u8>> {
    let stride = width.checked_mul(channels).ok_or("PNG stride overflow")?;
    let length = (stride + 1)
        .checked_mul(height)
        .ok_or("PNG pass overflow")?;
    let stop = offset.checked_add(length).ok_or("PNG offset overflow")?;
    if stop > data.len() {
        return Err("PNG inflated pass truncated".into());
    }
    let mut pixels = vec![0u8; stride * height];
    for y in 0..height {
        let row = *offset + y * (stride + 1);
        let filter = data[row];
        if filter > 4 {
            return Err("unsupported PNG filter".into());
        }
        for x in 0..stride {
            let i = y * stride + x;
            let left = if x >= channels {
                pixels[i - channels] as i32
            } else {
                0
            };
            let up = if y > 0 { pixels[i - stride] as i32 } else { 0 };
            let corner = if y > 0 && x >= channels {
                pixels[i - stride - channels] as i32
            } else {
                0
            };
            let predictor = match filter {
                0 => 0,
                1 => left,
                2 => up,
                3 => (left + up) / 2,
                _ => {
                    let p = left + up - corner;
                    let a = (p - left).abs();
                    let b = (p - up).abs();
                    let c = (p - corner).abs();
                    if a <= b && a <= c {
                        left
                    } else if b <= c {
                        up
                    } else {
                        corner
                    }
                }
            };
            pixels[i] = (data[row + 1 + x] as i32 + predictor) as u8
        }
    }
    *offset = stop;
    Ok(pixels)
}

pub fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    use std::io::Read;
    if bytes.len() < 33 || !bytes.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]) {
        return Err("resource is not PNG".into());
    }
    let mut offset = 8usize;
    let mut width = 0;
    let mut height = 0;
    let mut color = 0;
    let mut interlace = 0;
    let mut header = false;
    let mut end = false;
    let mut chunks = Vec::new();
    while offset + 12 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        let stop = offset
            .checked_add(8)
            .and_then(|n| n.checked_add(len))
            .ok_or("PNG chunk overflow")?;
        if stop + 4 > bytes.len() {
            return Err("PNG chunk truncated".into());
        }
        let kind = &bytes[offset + 4..offset + 8];
        let data = &bytes[offset + 8..stop];
        let crc = u32::from_be_bytes(bytes[stop..stop + 4].try_into().unwrap());
        if png_crc(&bytes[offset + 4..stop]) != crc {
            return Err("PNG CRC mismatch".into());
        }
        match kind {
            b"IHDR" => {
                if header || len != 13 {
                    return Err("invalid PNG IHDR".into());
                }
                width = u32::from_be_bytes(data[0..4].try_into().unwrap()) as usize;
                height = u32::from_be_bytes(data[4..8].try_into().unwrap()) as usize;
                color = data[9];
                interlace = data[12];
                if width == 0
                    || height == 0
                    || data[8] != 8
                    || (color != 2 && color != 6)
                    || data[10] != 0
                    || data[11] != 0
                    || interlace > 1
                {
                    return Err("PNG must be RGB8/RGBA8 none/Adam7".into());
                }
                header = true
            }
            b"IDAT" => {
                if !header {
                    return Err("PNG IDAT before IHDR".into());
                }
                chunks.extend_from_slice(data)
            }
            b"IEND" => {
                end = true;
                break;
            }
            _ => (),
        };
        offset = stop + 4
    }
    if !header || !end || chunks.is_empty() {
        return Err("PNG missing IHDR/IDAT/IEND".into());
    }
    let channels = if color == 6 { 4 } else { 3 };
    let size = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(channels))
        .filter(|n| *n <= 512 * 1024 * 1024)
        .ok_or("PNG decoded size limit")?;
    let max_inflated = size
        .checked_add(height * 7)
        .and_then(|n| n.checked_add(1))
        .ok_or("PNG inflated limit")?;
    let mut inflated = Vec::new();
    flate2::read::ZlibDecoder::new(chunks.as_slice())
        .take(max_inflated as u64)
        .read_to_end(&mut inflated)
        .map_err(|e| format!("PNG inflate: {e}"))?;
    let mut cursor = 0;
    let mut pixels = vec![0; size];
    if interlace == 0 {
        pixels = png_pass(&inflated, &mut cursor, width, height, channels)?
    } else {
        for (x0, y0, dx, dy) in [
            (0, 0, 8, 8),
            (4, 0, 8, 8),
            (0, 4, 4, 8),
            (2, 0, 4, 4),
            (0, 2, 2, 4),
            (1, 0, 2, 2),
            (0, 1, 1, 2),
        ] {
            let w = if x0 >= width {
                0
            } else {
                (width - x0).div_ceil(dx)
            };
            let h = if y0 >= height {
                0
            } else {
                (height - y0).div_ceil(dy)
            };
            if w == 0 || h == 0 {
                continue;
            }
            let pass = png_pass(&inflated, &mut cursor, w, h, channels)?;
            for y in 0..h {
                for x in 0..w {
                    let source = (y * w + x) * channels;
                    let target = ((y0 + y * dy) * width + x0 + x * dx) * channels;
                    pixels[target..target + channels]
                        .copy_from_slice(&pass[source..source + channels])
                }
            }
        }
    }
    if cursor != inflated.len() {
        return Err("PNG inflated size mismatch".into());
    }
    if channels == 3 {
        pixels = pixels
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect()
    }
    Ok((width as u32, height as u32, pixels))
}
