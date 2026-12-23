//! Authored bitmap font loading and NativeUI text rasterization.
//!
//! Renders `"text"` raster requests from registered host faces or authored bitmap fonts
//! (`.bmh` / `.bmx` and `BoldFilterFont` / `OutlineFilterFont` derivations).
//! Missing or unsupported fonts return an explicit error rather than
//! fabricating synthetic glyphs.

use crate::{
    color::parse_css_color_rgba8,
    quads::{self, STRIDE},
};
use serde_json::Value;
use std::collections::BTreeMap;

const MAX_RASTER_PIXELS: usize = 16 * 1024 * 1024;

#[derive(Clone)]
struct GlyphMask {
    width: usize,
    height: usize,
    data: Vec<u8>,
}

/// Authored bitmap font parsed from pack `.bmh` header and `.bmx` pixel data,
/// or derived via `BoldFilterFont` / `OutlineFilterFont`.
#[derive(Clone)]
pub struct BitmapFont {
    kind: BitmapFontKind,
}

#[derive(Clone)]
enum BitmapFontKind {
    Raw {
        height: usize,
        default_width: usize,
        depth: usize,
        data: Vec<u8>,
        entries: BTreeMap<u32, (usize, usize)>,
    },
    Filter {
        base: Box<BitmapFont>,
        bold: bool,
        vertical: bool,
        thickness: usize,
        value: u8,
    },
}

fn checked_pixels(width: usize, height: usize) -> Result<usize, String> {
    let count = width
        .checked_mul(height)
        .ok_or_else(|| "UI font raster overflow".to_string())?;
    if count > MAX_RASTER_PIXELS {
        return Err("UI font raster exceeds pixel budget".into());
    }
    Ok(count)
}

impl BitmapFont {
    /// Decodes an authored pack BitmapFont from its `.bmh` header and `.bmx` payload.
    pub fn from_bmh_bmx(header: &[u8], data: &[u8]) -> Result<Self, String> {
        let mut at = 0usize;
        let read = |at: &mut usize, n: usize| -> Result<usize, String> {
            if *at + n > header.len() {
                return Err("BitmapFont header truncated".into());
            }
            let mut value = 0usize;
            for i in 0..n {
                value |= usize::from(header[*at + i]) << (i * 8);
            }
            *at += n;
            Ok(value)
        };
        let ranges = read(&mut at, 2)?;
        let height = read(&mut at, 4)?;
        let default_width = read(&mut at, 4)?.min(16);
        let depth = read(&mut at, 4)?;
        if !matches!(depth, 1 | 2 | 4) {
            return Err(format!("unsupported BitmapFont depth: {depth}"));
        }
        checked_pixels(default_width, height)?;
        let mut entries = BTreeMap::new();
        for _ in 0..ranges {
            let lo = read(&mut at, 2)?.min(65534);
            let hi = read(&mut at, 2)?.min(65534);
            for code in lo..=hi {
                let width = read(&mut at, 1)?;
                let offset = read(&mut at, 4)?;
                entries.insert(code as u32, (width, offset));
            }
        }
        let payload_len = read(&mut at, 4)?;
        if payload_len > data.len() {
            return Err("BitmapFont BMX payload truncated".into());
        }
        Ok(Self {
            kind: BitmapFontKind::Raw {
                height,
                default_width,
                depth,
                data: data[..payload_len].to_vec(),
                entries,
            },
        })
    }

    /// Derives a bold-filtered bitmap font from an authored base font.
    pub fn filter_bold(base: Self, vertical: bool) -> Self {
        Self {
            kind: BitmapFontKind::Filter {
                base: Box::new(base),
                bold: true,
                vertical,
                thickness: 1,
                value: 2,
            },
        }
    }

    /// Derives an outline-filtered bitmap font from an authored base font.
    pub fn filter_outline(base: Self, thickness: usize, value: u8) -> Self {
        Self {
            kind: BitmapFontKind::Filter {
                base: Box::new(base),
                bold: false,
                vertical: false,
                thickness: thickness & 7,
                value: value & 15,
            },
        }
    }

    pub fn height(&self) -> usize {
        match &self.kind {
            BitmapFontKind::Raw { height, .. } => *height,
            BitmapFontKind::Filter {
                base,
                bold,
                vertical,
                thickness,
                ..
            } => {
                base.height()
                    + if *bold {
                        usize::from(*vertical)
                    } else {
                        thickness * 2
                    }
            }
        }
    }

    pub fn advance(&self, code: u32) -> usize {
        if code == 0 {
            return 0;
        }
        match &self.kind {
            BitmapFontKind::Raw {
                default_width,
                entries,
                ..
            } => entries
                .get(&code)
                .map(|&(w, _)| w)
                .filter(|&w| w > 0)
                .unwrap_or(*default_width),
            BitmapFontKind::Filter {
                base,
                bold,
                thickness,
                ..
            } => {
                let n = base.advance(code);
                if n == 0 {
                    0
                } else {
                    n + if *bold { 1 } else { thickness * 2 } * if code > 65535 { 2 } else { 1 }
                }
            }
        }
    }

    fn raster_glyph(&self, code: u32) -> Result<GlyphMask, String> {
        match &self.kind {
            BitmapFontKind::Raw {
                height,
                default_width,
                depth,
                data,
                entries,
            } => {
                let entry = entries.get(&code);
                let width = entry
                    .map(|&(w, _)| w)
                    .filter(|&w| w > 0)
                    .unwrap_or(*default_width);
                let pixels = checked_pixels(width, *height)?;
                let mut out = vec![0u8; pixels];
                if let Some(&(_, offset)) = entry.filter(|e| e.0 > 0) {
                    let needed = (pixels * depth).div_ceil(8);
                    if offset + needed > data.len() {
                        return Err("BitmapFont glyph out of BMX bounds".into());
                    }
                    let mask = (1u8 << depth) - 1;
                    for (k, slot) in out.iter_mut().enumerate() {
                        *slot = (data[offset + k * depth / 8] >> (k * depth % 8)) & mask;
                    }
                } else {
                    for y in 2..height.saturating_sub(2) {
                        for x in 1..width.saturating_sub(1) {
                            if y == 2 || y + 3 == *height || x == 1 || x + 2 == width {
                                out[y * width + x] = 1;
                            }
                        }
                    }
                }
                Ok(GlyphMask {
                    width,
                    height: *height,
                    data: out,
                })
            }
            BitmapFontKind::Filter {
                base,
                bold,
                vertical,
                thickness,
                value,
            } => {
                if code > 65535 {
                    return Err("BitmapFont filter requires single UTF-16 unit".into());
                }
                let input = base.raster_glyph(code)?;
                let border = if *bold { 1 } else { thickness * 2 };
                let width = input.width + border;
                let height = input.height
                    + if *bold {
                        usize::from(*vertical)
                    } else {
                        border
                    };
                let mut data = vec![0u8; checked_pixels(width, height)?];
                let inset = if *bold { 0 } else { *thickness };
                for y in 0..input.height {
                    let dst_start = (y + inset) * width + inset;
                    data[dst_start..dst_start + input.width]
                        .copy_from_slice(&input.data[y * input.width..(y + 1) * input.width]);
                }
                if *bold {
                    for y in 0..input.height {
                        for x in (0..input.width).rev() {
                            if data[y * width + x + 1] == 0 {
                                data[y * width + x + 1] = data[y * width + x];
                            }
                        }
                    }
                    if *vertical {
                        for y in (0..height.saturating_sub(1)).rev() {
                            for x in 0..width {
                                if data[(y + 1) * width + x] == 0 {
                                    data[(y + 1) * width + x] = data[y * width + x];
                                }
                            }
                        }
                    }
                } else {
                    for y in inset..height.saturating_sub(inset) {
                        for x in inset..width.saturating_sub(inset) {
                            if data[y * width + x] == 1 {
                                for yy in y - inset..=y + inset {
                                    for xx in x - inset..=x + inset {
                                        if data[yy * width + xx] == 0 {
                                            data[yy * width + xx] = *value;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                Ok(GlyphMask {
                    width,
                    height,
                    data,
                })
            }
        }
    }

    /// Rasterizes a single-line string into RGBA pixels using authored glyph bitmaps.
    pub fn rasterize_rgba(
        &self,
        text: &str,
        fill: [u8; 4],
        outline: [u8; 4],
    ) -> Result<Option<([u32; 2], Vec<u8>)>, String> {
        let visible = text.split('\0').next().unwrap_or_default();
        if visible.is_empty() {
            return Ok(None);
        }
        let height = self.height();
        if height == 0 {
            return Ok(None);
        }
        let mut glyphs = Vec::new();
        let mut total_width = 0usize;
        for ch in visible.chars() {
            let glyph = self.raster_glyph(ch as u32)?;
            total_width = total_width
                .checked_add(glyph.width)
                .ok_or_else(|| "UI text raster width overflow".to_string())?;
            glyphs.push(glyph);
        }
        if total_width == 0 {
            return Ok(None);
        }
        let total_pixels = checked_pixels(total_width, height)?;
        let mut rgba = vec![0u8; total_pixels * 4];
        let mut cursor_x = 0usize;
        for glyph in glyphs {
            for y in 0..glyph.height.min(height) {
                for x in 0..glyph.width {
                    let palette_idx = glyph.data[y * glyph.width + x];
                    let color = match palette_idx {
                        0 => [0, 0, 0, 0],
                        1 => fill,
                        2 => outline,
                        _ => [0, 0, 0, 0],
                    };
                    let dst = (y * total_width + cursor_x + x) * 4;
                    rgba[dst..dst + 4].copy_from_slice(&color);
                }
            }
            cursor_x += glyph.width;
        }
        Ok(Some(([total_width as u32, height as u32], rgba)))
    }
}

/// A host can supply a face for a declared vector font. Layout and paint
/// must use the same scale and glyph coverage.
pub trait VectorFace: Send + Sync {
    fn metrics(&self, text: &str) -> Option<Value>;
    fn rasterize(&self, text: &str, fill: [u8; 4]) -> Result<([u32; 2], Vec<u8>), String>;
    fn rasterize_with_outline(
        &self,
        text: &str,
        fill: [u8; 4],
        _outline: [u8; 4],
    ) -> Result<([u32; 2], Vec<u8>), String> {
        self.rasterize(text, fill)
    }
}

/// Registry of authored pack fonts loaded from `font.bml` / `font@*.bml`.
#[derive(Clone, Default)]
pub struct FontBank {
    bitmap_fonts: BTreeMap<String, BitmapFont>,
    vectors: BTreeMap<String, std::sync::Arc<dyn VectorFace>>,
    unsupported_fonts: BTreeMap<String, String>,
}

impl FontBank {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert_vector(&mut self, name: String, face: impl VectorFace + 'static) {
        self.bitmap_fonts.remove(&name);
        self.unsupported_fonts.remove(&name);
        self.vectors.insert(name, std::sync::Arc::new(face));
    }

    pub fn insert_bitmap(&mut self, name: impl Into<String>, font: BitmapFont) {
        let name = name.into();
        self.unsupported_fonts.remove(&name);
        self.vectors.remove(&name);
        self.bitmap_fonts.insert(name, font);
    }

    /// Loads authored bitmap font entries from a parsed `font.bml` XML root.
    ///
    /// `read_file` resolves relative font filenames such as `"foo.bmh"` / `"foo.bmx"`.
    /// Non-bitmap font entries (`FtFont`, `TtfFont`, `GdiFont`, `StyleFilterFont`)
    /// are recorded so text rasterization requests referencing them fail loudly
    /// with an explicit diagnostic reason instead of inventing synthetic glyphs.
    pub fn load_from_xml<F>(root: &Value, mut read_file: F) -> Result<Self, String>
    where
        F: FnMut(&str) -> Result<Option<Vec<u8>>, String>,
    {
        let mut bank = Self::new();
        for child in root["children"].as_array().into_iter().flatten() {
            let kind = child["name"].as_str().unwrap_or_default();
            let name = xml_attr(child, "name").unwrap_or_default().to_owned();
            if name.is_empty() {
                continue;
            }
            match kind {
                "BitmapFont" => {
                    let Some(header_stem) = xml_attr(child, "headerFile") else {
                        return Err(format!("BitmapFont {name:?} missing headerFile"));
                    };
                    let Some(data_stem) = xml_attr(child, "dataFile") else {
                        return Err(format!("BitmapFont {name:?} missing dataFile"));
                    };
                    let header_name = if header_stem.ends_with(".bmh") {
                        header_stem.to_owned()
                    } else {
                        format!("{header_stem}.bmh")
                    };
                    let data_name = if data_stem.ends_with(".bmx") {
                        data_stem.to_owned()
                    } else {
                        format!("{data_stem}.bmx")
                    };
                    let header = read_file(&header_name)?.ok_or_else(|| {
                        format!("BitmapFont {name:?} missing header file {header_name:?}")
                    })?;
                    let data = read_file(&data_name)?.ok_or_else(|| {
                        format!("BitmapFont {name:?} missing data file {data_name:?}")
                    })?;
                    let font = BitmapFont::from_bmh_bmx(&header, &data)?;
                    bank.insert_bitmap(name, font);
                }
                "BoldFilterFont" | "OutlineFilterFont" => {
                    let base_name = xml_attr(child, "baseFontName").unwrap_or_default();
                    let Some(base) = bank.bitmap_fonts.get(base_name).cloned() else {
                        bank.unsupported_fonts.insert(
                            name,
                            format!("{kind} references non-bitmap or missing base font {base_name:?}"),
                        );
                        continue;
                    };
                    let derived = if kind == "BoldFilterFont" {
                        let vertical = xml_attr(child, "isVerticalSpanOn") == Some("true");
                        BitmapFont::filter_bold(base, vertical)
                    } else {
                        let thickness = xml_attr(child, "outlineThickness")
                            .and_then(|s| s.parse::<usize>().ok())
                            .unwrap_or(1);
                        let value = xml_attr(child, "outlineValue")
                            .and_then(|s| s.parse::<u8>().ok())
                            .unwrap_or(2);
                        BitmapFont::filter_outline(base, thickness, value)
                    };
                    bank.insert_bitmap(name, derived);
                }
                other => {
                    bank.unsupported_fonts.insert(
                        name,
                        format!("font kind {other:?} requires an outline/vector font backend"),
                    );
                }
            }
        }
        Ok(bank)
    }

    pub fn is_empty(&self) -> bool {
        self.bitmap_fonts.is_empty() && self.vectors.is_empty()
    }

    /// Retained-tree metrics for the same authored font used by the raster host.
    pub fn text_metrics(&self, font_name: &str, text: &str) -> Option<Value> {
        if let Some(font) = self.vectors.get(font_name) {
            return font.metrics(text);
        }
        let font = self.bitmap_fonts.get(font_name)?;
        let advances: BTreeMap<_, _> = text.chars()
            .map(|glyph| (glyph, font.advance(u32::from(glyph))))
            .collect();
        Some(serde_json::json!({"height": font.height(), "advances": advances}))
    }

    pub fn rasterize_text(
        &self,
        font_name: &str,
        text: &str,
        fill: [u8; 4],
        outline: [u8; 4],
    ) -> Result<Option<([u32; 2], Vec<u8>)>, String> {
        let visible = text.split('\0').next().unwrap_or_default();
        if visible.is_empty() {
            return Ok(None);
        }
        if let Some(font) = self.vectors.get(font_name) {
            return font
                .rasterize_with_outline(visible, fill, outline)
                .map(Some);
        }
        let Some(font) = self.bitmap_fonts.get(font_name) else {
            if let Some(reason) = self.unsupported_fonts.get(font_name) {
                return Err(format!(
                    "authored UI font {font_name:?} cannot be rasterized: {reason}"
                ));
            }
            return Err(format!(
                "missing authored UI bitmap font {font_name:?} for text raster request"
            ));
        };
        font.rasterize_rgba(visible, fill, outline)
    }
}

/// Encodes a NativeUI `"text"` raster request using authored fonts from `fonts`.
///
/// `upload` receives `(cache_key, [width, height], rgba_bytes)` and returns a
/// GPU image handle. Fails explicitly if the CSS colors are invalid or the
/// requested authored font is missing or unsupported.
pub fn encode_text_request<F>(
    row: &Value,
    fonts: &FontBank,
    mut upload: F,
) -> Result<Option<(u32, [u8; STRIDE])>, String>
where
    F: FnMut(&str, [u32; 2], &[u8]) -> Result<u32, String>,
{
    let extra = &row["extra"];
    let raw_text = extra["text"].as_str().unwrap_or_default();
    let visible = raw_text.split('\0').next().unwrap_or_default();
    if visible.is_empty() {
        return Ok(None);
    }
    let Some([x, y, width]) = quads::json_f64_array::<3>(&row["args"]) else {
        return Err("invalid UI text request args".into());
    };
    let Some(matrix) = quads::json_f64_array::<6>(&row["matrix"]) else {
        return Err("invalid UI text request matrix".into());
    };
    let Some(clip) = quads::json_f64_array::<4>(&row["clip"]) else {
        return Err("invalid UI text request clip".into());
    };
    let alpha = row["alpha"].as_f64().unwrap_or(1.0);
    let font_name = extra["font"].as_str().unwrap_or("default");
    let fill_str = extra["fill"].as_str().unwrap_or("white");
    let outline_str = extra["outline"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("transparent");
    let fill = parse_css_color_rgba8(fill_str)?;
    let outline = parse_css_color_rgba8(outline_str)?;
    let Some(([iw, ih], rgba)) = fonts.rasterize_text(font_name, visible, fill, outline)? else {
        return Ok(None);
    };
    let cache_key = format!("text:{font_name}:{fill_str}:{outline_str}:{visible}");
    let img = upload(&cache_key, [iw, ih], &rgba)?;
    let draw_w = if width > 0.0 {
        width.min(f64::from(iw))
    } else {
        f64::from(iw)
    };
    let draw_h = f64::from(ih);
    let Some(quad) = quads::encode(
        [x, y, draw_w, draw_h],
        matrix,
        [0.0, 0.0, 1.0, 1.0],
        [1.0, 1.0, 1.0, alpha],
        clip,
    ) else {
        return Ok(None);
    };
    Ok(Some((img, quad)))
}

fn xml_attr<'a>(node: &'a Value, key: &str) -> Option<&'a str> {
    node["attributes"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["name"] == key)
        .and_then(|a| a["value"].as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Builds a minimal valid 1-bit BMH + BMX font containing glyphs for `'A'` and `'1'`.
    fn synthetic_bmh_bmx() -> (Vec<u8>, Vec<u8>) {
        // 3x3 glyph bitmaps (9 pixels = 2 bytes per glyph, LSB-first):
        // '1' (0x31): center column (pixels 1, 4, 7) => bitmask 0b0_1001_0010 = [0x92, 0x00]
        // 'A' (0x41): top + sides + mid (pixels 1, 3, 4, 5, 6, 8) => [0x7A, 0x01]
        let bmx = vec![0x92u8, 0x00, 0x7A, 0x01];
        let mut bmh = Vec::new();
        bmh.extend_from_slice(&2u16.to_le_bytes()); // 2 ranges
        bmh.extend_from_slice(&3u32.to_le_bytes()); // height = 3
        bmh.extend_from_slice(&3u32.to_le_bytes()); // default width = 3
        bmh.extend_from_slice(&1u32.to_le_bytes()); // depth = 1
        // Range 1: '1'..'1'
        bmh.extend_from_slice(&(b'1' as u16).to_le_bytes());
        bmh.extend_from_slice(&(b'1' as u16).to_le_bytes());
        bmh.push(3u8);
        bmh.extend_from_slice(&0u32.to_le_bytes());
        // Range 2: 'A'..'A'
        bmh.extend_from_slice(&(b'A' as u16).to_le_bytes());
        bmh.extend_from_slice(&(b'A' as u16).to_le_bytes());
        bmh.push(3u8);
        bmh.extend_from_slice(&2u32.to_le_bytes());
        bmh.extend_from_slice(&(bmx.len() as u32).to_le_bytes());
        (bmh, bmx)
    }

    #[test]
    fn authored_bitmap_font_and_outline_filter_rasterize_accurately() {
        let (bmh, bmx) = synthetic_bmh_bmx();
        let xml = json!({
            "name": "Fonts",
            "attributes": [],
            "children": [
                {
                    "name": "BitmapFont",
                    "attributes": [
                        {"name": "name", "value": "hudBase"},
                        {"name": "headerFile", "value": "hud"},
                        {"name": "dataFile", "value": "hud"},
                    ],
                    "children": []
                },
                {
                    "name": "OutlineFilterFont",
                    "attributes": [
                        {"name": "name", "value": "hudOutline"},
                        {"name": "baseFontName", "value": "hudBase"},
                        {"name": "outlineThickness", "value": "1"},
                        {"name": "outlineValue", "value": "2"},
                    ],
                    "children": []
                }
            ]
        });
        let bank = FontBank::load_from_xml(&xml, |file| match file {
            "hud.bmh" => Ok(Some(bmh.clone())),
            "hud.bmx" => Ok(Some(bmx.clone())),
            _ => Ok(None),
        })
        .unwrap();

        let row = json!({
            "kind": "text",
            "source": "",
            "args": [10.0, 20.0, 20.0],
            "matrix": [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            "clip": [0.0, 0.0, 800.0, 600.0],
            "alpha": 1.0,
            "extra": {
                "font": "hudOutline",
                "text": "A1",
                "fill": "rgba(255, 0, 0, 1)",
                "outline": "black"
            }
        });
        let mut uploaded_rgba = Vec::new();
        let (img, quad) = encode_text_request(&row, &bank, |_key, _size, rgba| {
            uploaded_rgba = rgba.to_vec();
            Ok(42)
        })
        .unwrap()
        .unwrap();
        assert_eq!(img, 42);
        assert_eq!(quads::expand(&quad).unwrap().len(), 48);

        let fill_count = uploaded_rgba
            .chunks_exact(4)
            .filter(|px| *px == [255, 0, 0, 255])
            .count();
        let outline_count = uploaded_rgba
            .chunks_exact(4)
            .filter(|px| *px == [0, 0, 0, 255])
            .count();
        assert_eq!(fill_count, 9); // 6 pixels in 'A' + 3 pixels in '1'
        assert!(outline_count > 0, "outline filter must emit outline pixels");
    }

    #[test]
    fn missing_or_unsupported_font_fails_loudly_without_synthetic_fallback() {
        let xml = json!({
            "name": "Fonts",
            "attributes": [],
            "children": [
                {
                    "name": "FtFont",
                    "attributes": [{"name": "name", "value": "vectorFont"}],
                    "children": []
                }
            ]
        });
        let bank = FontBank::load_from_xml(&xml, |_| Ok(None)).unwrap();

        let missing_row = json!({
            "kind": "text",
            "args": [0.0, 0.0, 50.0],
            "matrix": [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            "clip": [0.0, 0.0, 800.0, 600.0],
            "alpha": 1.0,
            "extra": {"font": "default", "text": "HELLO", "fill": "white", "outline": "black"}
        });
        let err = encode_text_request(&missing_row, &bank, |_, _, _| Ok(1)).unwrap_err();
        assert!(err.contains("missing authored UI bitmap font"), "{err}");

        let unsupported_row = json!({
            "kind": "text",
            "args": [0.0, 0.0, 50.0],
            "matrix": [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            "clip": [0.0, 0.0, 800.0, 600.0],
            "alpha": 1.0,
            "extra": {"font": "vectorFont", "text": "HELLO", "fill": "white", "outline": "black"}
        });
        let err = encode_text_request(&unsupported_row, &bank, |_, _, _| Ok(1)).unwrap_err();
        assert!(err.contains("cannot be rasterized"), "{err}");
    }
}
