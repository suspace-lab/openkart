//! Display handoff notices use the same NativeUI quad and Port submission
//! path as the race HUD. Text comes from a system font so a broken or missing
//! race pack cannot prevent the error message from being drawn.
use ab_glyph::{point, Font, FontVec, ScaleFont};
use openkart_native_ui::quads;
use openkart_renderer::{
    race_display_handoff::{NormalRaceDisplay, RaceDisplayPlan},
    race_frame_presentation::FramePass,
    BevyRenderer, RuntimeError,
};
use std::path::Path;

fn system_font() -> Result<FontVec, RuntimeError> {
    let windows_fonts =
        std::env::var_os("WINDIR").map(|path| Path::new(&path).join("Fonts/segoeui.ttf"));
    let font = [
        windows_fonts.as_deref(),
        Some(Path::new("/System/Library/Fonts/Helvetica.ttc")),
        Some(Path::new("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf")),
        Some(Path::new(
            "/usr/share/fonts/truetype/liberation2/LiberationSans-Regular.ttf",
        )),
    ]
    .into_iter()
    .flatten()
    .find_map(|path| FontVec::try_from_vec(std::fs::read(path).ok()?).ok());
    font.ok_or_else(|| RuntimeError::from("No system font for the in-window race notice"))
}

fn line(font: &FontVec, text: &str, px: f32) -> ([u32; 2], Vec<u8>) {
    let scaled = font.as_scaled(px);
    let mut x = 1.0;
    let mut previous = None;
    let mut glyphs = Vec::new();
    let baseline = scaled.ascent().ceil() + 1.;
    for ch in text.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(previous) = previous {
            x += scaled.kern(previous, id);
        }
        let glyph = id.with_scale_and_position(px, point(x, baseline));
        if let Some(outline) = scaled.outline_glyph(glyph) {
            glyphs.push(outline);
        }
        x += scaled.h_advance(id);
        previous = Some(id);
    }
    let width = x.ceil() as u32 + 1;
    let height = (baseline - scaled.descent()).ceil() as u32 + 1;
    let mut rgba = vec![255; (width * height * 4) as usize];
    for pixel in rgba.chunks_exact_mut(4) {
        pixel[3] = 0;
    }
    for glyph in glyphs {
        let bounds = glyph.px_bounds();
        glyph.draw(|dx, dy, coverage| {
            let x = bounds.min.x as i32 + dx as i32;
            let y = bounds.min.y as i32 + dy as i32;
            if x >= 0 && y >= 0 && x < width as i32 && y < height as i32 {
                let alpha = &mut rgba[((y as u32 * width + x as u32) * 4 + 3) as usize];
                *alpha = (*alpha).max((coverage * 255.) as u8);
            }
        });
    }
    ([width, height], rgba)
}

pub(super) fn draw(
    renderer: &mut BevyRenderer,
    [width, height]: [u32; 2],
    plan: RaceDisplayPlan,
    backdrop: Option<u32>,
    capture: Option<&Path>,
) -> Result<bool, RuntimeError> {
    if renderer.gpu_lost() {
        return Ok(false);
    }
    let Some(card) = plan.notice_card([width, height]) else {
        return Ok(false);
    };
    let font = system_font()?;
    renderer.resize(width, height)?;
    let sampler = [1001, 1001, 1006, 1006];
    let mut images = Vec::new();
    let target = if let Some(backdrop) = backdrop {
        backdrop
    } else {
        let target = renderer.port_image(width, height, &sampler, &[], true)?;
        images.push(target);
        target
    };
    let result: Result<bool, RuntimeError> = (|| {
        let mut commands = Vec::new();
        if backdrop.is_none() {
            commands.extend(
                FramePass::Clear
                    .port_row(target, 0, [width, height])
                    .unwrap(),
            );
        }
        let mut bytes = Vec::new();
        let [w, h] = [f64::from(width), f64::from(height)];
        let mut quad = |image, rect, color| {
            let Some(encoded) = quads::encode(
                rect,
                [1., 0., 0., 1., 0., 0.],
                [0., 0., 1., 1.],
                color,
                [0., 0., w, h],
            ) else {
                return;
            };
            let mut row = [0; 40];
            row[..5].copy_from_slice(&[12, target, image, 1, bytes.len() as u32]);
            commands.extend(row);
            bytes.extend(encoded);
        };

        let white = renderer.port_image(1, 1, &sampler, &[255; 4], false)?;
        images.push(white);
        for rectangle in card.rectangles {
            quad(white, rectangle.rect, rectangle.color);
        }
        for text in std::iter::once(card.title).chain(card.hint) {
            let ([iw, ih], pixels) = line(&font, text.text, text.font_px);
            let image = renderer.port_image(iw, ih, &sampler, &pixels, false)?;
            images.push(image);
            let [iw, ih] = [f64::from(iw), f64::from(ih)];
            quad(
                image,
                [text.center[0] - iw / 2., text.center[1] - ih / 2., iw, ih],
                text.color,
            );
        }

        renderer.port_frame(
            0.,
            &commands,
            &NormalRaceDisplay::CLEAR_RGBA,
            &bytes,
            target,
            &[],
            0,
        )?;
        if let Some(path) = capture {
            renderer.save_presented_png(target, path)?;
        }
        Ok(true)
    })();
    let mut verified = true;
    for &image in &images {
        verified &= renderer.port_remove(2, image).is_ok();
    }
    if capture.is_some() {
        verified &= renderer.port_images_released(&images).unwrap_or(false);
        eprintln!(
            "capture race notice images={} released={verified}",
            images.len()
        );
    }
    match result {
        Err(error) if error.is_surface_retry() => Ok(false),
        _ => result,
    }
}
