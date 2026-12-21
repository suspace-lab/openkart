//! Exact legacy BC fallback and mip generation; compressed bytes remain resident.
pub fn decode(bytes: &[u8], w: u32, h: u32, kind: u32) -> Result<Vec<u8>, &'static str> {
    let block = if kind == 1 { 8 } else { 16 };
    if kind < 1
        || kind > 3
        || bytes.len() != w.div_ceil(4) as usize * h.div_ceil(4) as usize * block
    {
        return Err("BC mip length");
    }
    let mut out = vec![0; w as usize * h as usize * 4];
    let mut at = 0;
    for y in (0..h).step_by(4) {
        for x in (0..w).step_by(4) {
            let c = at + if kind == 1 { 0 } else { 8 };
            let a = u16::from_le_bytes([bytes[c], bytes[c + 1]]);
            let b = u16::from_le_bytes([bytes[c + 2], bytes[c + 3]]);
            let mut colors = [[0u8; 4]; 4];
            for (i, v) in [a, b].into_iter().enumerate() {
                let r = (v >> 11) as u8;
                let g = ((v >> 5) & 63) as u8;
                let b = (v & 31) as u8;
                colors[i] = [
                    (r << 3) | (r >> 2),
                    (g << 2) | (g >> 4),
                    (b << 3) | (b >> 2),
                    255,
                ];
            }
            let transparent = kind == 1 && a <= b;
            let d = if transparent { 2 } else { 3 };
            for k in 0..3 {
                colors[2][k] = (((d - 1) * colors[0][k] as u32 + colors[1][k] as u32) / d) as u8;
                colors[3][k] = if transparent {
                    0
                } else {
                    ((colors[0][k] as u32 + 2 * colors[1][k] as u32) / 3) as u8
                };
            }
            colors[2][3] = 255;
            colors[3][3] = if transparent { 0 } else { 255 };
            let indices = u32::from_le_bytes(bytes[c + 4..c + 8].try_into().unwrap());
            let mut alpha = [255u8; 16];
            if kind == 2 {
                for i in 0..16 {
                    alpha[i] = ((bytes[at + i / 2] >> ((i % 2) * 4)) & 15) * 17;
                }
            }
            if kind == 3 {
                let a = bytes[at] as u32;
                let b = bytes[at + 1] as u32;
                let steps = if a > b { 7 } else { 5 };
                let mut palette = [0u8; 8];
                palette[0] = a as u8;
                palette[1] = b as u8;
                palette[7] = 255;
                for i in 1..steps {
                    palette[i as usize + 1] = (((steps - i) * a + i * b) / steps) as u8;
                }
                let mut bits = 0u64;
                for i in 0..6 {
                    bits |= (bytes[at + 2 + i] as u64) << (i * 8);
                }
                for i in 0..16 {
                    alpha[i] = palette[((bits >> (i * 3)) & 7) as usize];
                }
            }
            for row in 0..4.min(h - y) {
                for col in 0..4.min(w - x) {
                    let p = (row * 4 + col) as usize;
                    let index = ((indices >> (p * 2)) & 3) as usize;
                    let offset = ((y + row) * w + x + col) as usize * 4;
                    out[offset..offset + 4].copy_from_slice(&colors[index]);
                    if kind != 1 {
                        out[offset + 3] = alpha[p];
                    }
                }
            }
            at += block;
        }
    }
    Ok(out)
}
pub fn mip(bytes: &[u8], w: u32, h: u32) -> Vec<u8> {
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let mut out = vec![0; nw as usize * nh as usize * 4];
    for y in 0..nh {
        for x in 0..nw {
            for k in 0..4 {
                let mut sum = 0u32;
                for dy in 0..2 {
                    for dx in 0..2 {
                        sum += bytes[((y * 2 + dy).min(h - 1) * w + (x * 2 + dx).min(w - 1))
                            as usize
                            * 4
                            + k] as u32;
                    }
                }
                out[(y * nw + x) as usize * 4 + k] = ((sum + 2) / 4) as u8;
            }
        }
    }
    out
}
