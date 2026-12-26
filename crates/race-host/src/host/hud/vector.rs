//! Bind the face explicitly requested by a desktop font document. The host
//! resolves local files, while NativeUI owns both text layout and painting.
use super::*;
use crate::{desktop::notice, discovery::attr};
use ab_glyph::{Font, FontVec, ScaleFont};
use openkart_native_ui::raster::VectorFace;
use std::{io::Read, path::Path, sync::Arc};

struct Face {
    font: Arc<FontVec>,
    px: f32,
    outlined: bool,
}

impl VectorFace for Face {
    fn metrics(&self, text: &str) -> Option<Value> {
        let scaled = self.font.as_scaled(self.px);
        let mut advances = BTreeMap::new();
        let mut width = 0.;
        for ch in text.chars() {
            let id = scaled.glyph_id(ch);
            let advance = scaled.h_advance(id);
            width += advance;
            if id.0 == 0 || !width.is_finite() || width > 16384. {
                return None;
            }
            advances.insert(ch, advance);
        }
        Some(
            json!({"height": scaled.ascent().ceil() - scaled.descent().floor() + 2., "advances": advances}),
        )
    }

    fn rasterize(&self, text: &str, fill: [u8; 4]) -> Result<([u32; 2], Vec<u8>), String> {
        self.metrics(text)
            .ok_or("Missing vector glyph or oversized UI text")?;
        let (size, mut rgba) = notice::line(&self.font, text, self.px);
        for pixel in rgba.chunks_exact_mut(4) {
            pixel[..3].copy_from_slice(&fill[..3]);
            pixel[3] = ((u16::from(pixel[3]) * u16::from(fill[3]) + 127) / 255) as u8;
        }
        Ok((size, rgba))
    }

    fn rasterize_with_outline(
        &self,
        text: &str,
        fill: [u8; 4],
        outline: [u8; 4],
    ) -> Result<([u32; 2], Vec<u8>), String> {
        let ([w, h], mut pixels) = self.rasterize(text, fill)?;
        if self.outlined && outline[3] > 0 {
            // line() reserves one pixel around the glyphs. Composite the
            // border underneath the anti-aliased foreground in that margin.
            let mask: Vec<_> = pixels.chunks_exact(4).map(|p| u32::from(p[3])).collect();
            let width = w as usize;
            for (i, pixel) in pixels.chunks_exact_mut(4).enumerate() {
                let x = i % width;
                let y = i / width;
                let mut edge = 0;
                for row in y.saturating_sub(1)..=(y + 1).min(h as usize - 1) {
                    for col in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                        edge = edge.max(mask[row * width + col]);
                    }
                }
                let fg = mask[i];
                let bg = (255 - fg) * edge * u32::from(outline[3]) / (255 * 255);
                if bg > 0 {
                    for k in 0..3 {
                        pixel[k] = ((fg * u32::from(fill[k]) + bg * u32::from(outline[k]))
                            / (fg + bg)) as u8;
                    }
                    pixel[3] = (fg + bg) as u8;
                }
            }
        }
        Ok(([w, h], pixels))
    }
}

fn external(data: &Path, name: &str) -> Result<FontVec, String> {
    // Only a sibling font explicitly named by the document. Never resolve
    // arbitrary paths or follow a link out of the installation directory.
    if !name.to_ascii_lowercase().ends_with(".ttf")
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return Err("expected a local .ttf filename".into());
    }
    let path = data.parent().ok_or("no installation directory")?.join(name);
    let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
    const MAX_BYTES: u64 = 32 * 1024 * 1024;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err("expected a regular font file up to 32 MiB".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("oversized font".into());
    }
    FontVec::try_from_vec(bytes).map_err(|_| "invalid TrueType font".into())
}

pub(super) fn bind(bank: &mut FontBank, xml: &Value, data: &Path, document: &str) {
    let mut faces = BTreeMap::new();
    let system = std::sync::OnceLock::new();
    for node in xml["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|n| n["name"] == "TtfFont")
    {
        let name = attr(node, "name").unwrap_or_default();
        // Keep a working bitmap binding when a pack declares both.
        if bank.text_metrics(name, "").is_some() {
            continue;
        }
        let file = attr(node, "faceName").unwrap_or_default();
        let Some(pt) = attr(node, "pt")
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|v| (1.0..=96.0).contains(v) && !name.is_empty())
        else {
            eprintln!("{document}: invalid TtfFont {name:?} size or name");
            continue;
        };
        let font = faces
            .entry(file)
            .or_insert_with(|| match external(data, file) {
                Ok(font) => Some(Arc::new(font)),
                Err(error) => {
                    let fallback = system
                        .get_or_init(|| notice::system_font().ok().map(Arc::new))
                        .clone();
                    let status = if fallback.is_some() {
                        "using system font"
                    } else {
                        "no system font available"
                    };
                    eprintln!(
                        "{document}: TtfFont {file:?} beside {}: {error}, {status}",
                        data.display()
                    );
                    fallback
                }
            });
        if let Some(font) = font {
            // The HUD scales logical pixels to the viewport after layout.
            if let Some(px) = font
                .pt_to_px_scale(pt)
                .filter(|px| (1.0..=256.).contains(&px.y))
            {
                bank.insert_vector(
                    name.into(),
                    Face {
                        font: font.clone(),
                        px: px.y,
                        outlined: false,
                    },
                );
            } else {
                eprintln!("{document}: invalid TtfFont {file:?} scale for {name:?}");
            }
        }
    }
}

// Only load the large embedded face for a race roster. Early packs
// declare a one-pixel filter on their existing desktop face instead.
pub(super) fn bind_rank(
    bank: &mut FontBank,
    xml: &Value,
    client: &mut Client<'_>,
    document: &str,
) -> Result<(), String> {
    let nodes = xml["children"].as_array().ok_or("invalid font document")?;
    let definition = |name: &str| nodes.iter().find(|n| attr(n, "name") == Some(name));
    for name in ["outline", "outline16", "outline20"] {
        if bank.text_metrics(name, "").is_some() {
            continue;
        }
        let Some(entry) = definition(name) else {
            continue;
        };
        let (font, px) = match entry["name"].as_str() {
            Some("FtFont") if attr(entry, "stroke") == Some("1") => {
                let file = attr(entry, "fileName").ok_or("missing font resource")?;
                if file.contains(['/', '\\', ':']) || !file.to_ascii_lowercase().ends_with(".otf") {
                    continue;
                }
                let (dir, _) = document.rsplit_once('/').ok_or("missing font directory")?;
                let resource = client
                    .find_exact(&format!("{dir}/{file}"))?
                    .ok_or("missing embedded font")?;
                if resource.bytes.len() > 32 * 1024 * 1024 {
                    return Err("oversized font".into());
                }
                let font =
                    FontVec::try_from_vec(resource.bytes).map_err(|_| "invalid embedded font")?;
                let size = attr(entry, "size")
                    .and_then(|v| v.parse::<f32>().ok())
                    .ok_or("missing pixel size")?;
                let px = size * font.height_unscaled()
                    / font.units_per_em().ok_or("invalid font units")?;
                (font, px)
            }
            Some("StyleFilterFont") if attr(entry, "outline") == Some("1") => {
                let Some(base) = attr(entry, "baseFontName")
                    .and_then(definition)
                    .filter(|n| n["name"] == "TtfFont")
                else {
                    continue;
                };
                let font = external(
                    client.directory(),
                    attr(base, "faceName").ok_or("missing font face")?,
                )?;
                let pt = attr(base, "pt")
                    .and_then(|v| v.parse::<f32>().ok())
                    .ok_or("missing point size")?;
                let px = font.pt_to_px_scale(pt).ok_or("invalid point size")?.y;
                (font, px)
            }
            _ => continue,
        };
        if (1.0..=256.0).contains(&px) {
            bank.insert_vector(
                name.into(),
                Face {
                    font: Arc::new(font),
                    px,
                    outlined: true,
                },
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a local TTF-backed HUD"]
    fn authored_vector_face_provides_visible_localized_pause_text() -> Result<(), String> {
        let root = std::path::PathBuf::from(
            std::env::var_os("OPENKART_TEST_P1243_DATA").ok_or("missing fixture")?,
        );
        let mut client = Client::open_with_region(&root, crate::Region::Cn)?;
        let bank = super::load_pack_fonts(&mut client, false)?;
        for name in ["default", "bold"] {
            let text = "重新挑战";
            let metrics = bank.text_metrics(name, text).ok_or("missing metrics")?;
            assert!(metrics["advances"]["重"].as_f64().unwrap() > 0.);
            let (size, pixels) = bank
                .rasterize_text(name, text, [20, 50, 100, 200], [0; 4])?
                .unwrap();
            assert_eq!(size[1] as f64, metrics["height"].as_f64().unwrap());
            assert!(pixels
                .chunks_exact(4)
                .any(|p| p[..3] == [20, 50, 100] && p[3] > 0 && p[3] <= 200));
        }
        Ok(())
    }

    #[test]
    fn vector_face_cannot_select_an_arbitrary_file() {
        for name in [
            "../face.ttf",
            "x/y.ttf",
            "x\\y.ttf",
            "C:face.ttf",
            "a.bin",
            "/face.ttf",
        ] {
            assert_eq!(
                external(Path::new("root/Data"), name).unwrap_err(),
                "expected a local .ttf filename"
            );
        }
    }
}
