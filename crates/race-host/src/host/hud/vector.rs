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
                    },
                );
            } else {
                eprintln!("{document}: invalid TtfFont {file:?} scale for {name:?}");
            }
        }
    }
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
