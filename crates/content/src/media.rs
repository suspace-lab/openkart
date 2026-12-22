use super::*;
use std::io::Cursor;
fn bad() -> Error {
    err("invalid_media", "Malformed PNG or PCM WAV")
}
fn require(ok: bool) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(bad())
    }
}
pub fn png(bytes: &[u8], max: u32, square: bool, budget: u64) -> Result<u64> {
    check(bytes.len() as u64 <= 32 * MIB, LIMIT, "PNG exceeds 32 MiB")?;
    let mut rest = bytes.get(8..).ok_or_else(bad)?;
    loop {
        let n = u32::from_be_bytes(rest.get(..4).ok_or_else(bad)?.try_into().unwrap()) as usize;
        require(n <= rest.len().saturating_sub(12) && rest.len() >= 12)?;
        let kind = &rest[4..8];
        require(
            crc32fast::hash(&rest[4..8 + n]).to_be_bytes() == rest[8 + n..12 + n]
                && !matches!(kind, b"acTL" | b"fcTL" | b"fdAT"),
        )?;
        rest = &rest[12 + n..];
        if kind == b"IEND" {
            require(rest.is_empty() && n == 0)?;
            break;
        }
    }
    let mut d = png::Decoder::new(Cursor::new(bytes));
    d.set_ignore_text_chunk(true);
    d.set_ignore_iccp_chunk(true);
    let info = d.read_header_info().map_err(|_| bad())?;
    let (w, h) = info.size();
    check(
        w <= max && h <= max,
        LIMIT,
        "Image dimensions exceed role limit",
    )?;
    let size = u64::from(w) * u64::from(h) * 4;
    check(size <= budget, LIMIT, "Image pixel budget exceeded")?;
    require(
        size > 0
            && (!square || w == h)
            && !info.interlaced
            && info.bit_depth == png::BitDepth::Eight
            && matches!(info.color_type, png::ColorType::Rgb | png::ColorType::Rgba),
    )?;
    let mut reader = d.read_info().map_err(|_| bad())?;
    while reader.next_row().map_err(|_| bad())?.is_some() {}
    reader.finish().map_err(|_| bad())?;
    Ok(size)
}
fn word(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn short(b: &[u8]) -> u32 {
    u16::from_le_bytes(b[..2].try_into().unwrap()).into()
}
pub fn wav(b: &[u8], engine: bool) -> Result<()> {
    require(
        b.len() >= 12
            && &b[..4] == b"RIFF"
            && word(&b[4..]) as usize == b.len() - 8
            && &b[8..12] == b"WAVE",
    )?;
    let mut rest = &b[12..];
    let (mut format, mut data) = (None, None);
    while !rest.is_empty() {
        require(rest.len() >= 8)?;
        let n = word(&rest[4..]) as usize;
        require(n <= rest.len() - 8)?;
        let chunk = &rest[8..8 + n];
        match &rest[..4] {
            b"fmt " => {
                require(
                    format.is_none() && n >= 16 && short(chunk) == 1 && short(&chunk[14..]) == 16,
                )?;
                let channels = short(&chunk[2..]);
                let rate = word(&chunk[4..]);
                let align = short(&chunk[12..]);
                require(
                    matches!(channels, 1 | 2)
                        && matches!(rate, 44100 | 48000)
                        && align == 2 * channels
                        && word(&chunk[8..]) == rate * align,
                )?;
                format = Some((rate, align));
            }
            b"data" => {
                require(data.is_none() && n > 0)?;
                data = Some(n as u32)
            }
            _ => {}
        }
        rest = rest.get(8 + n + n % 2..).ok_or_else(bad)?;
    }
    let (rate, align) = format.ok_or_else(bad)?;
    let n = data.ok_or_else(bad)?;
    require(n % align == 0)?;
    check(
        !engine || n / align <= rate * 10,
        LIMIT,
        "Engine sound exceeds ten seconds",
    )
}
