//! Display handoff notices use the same NativeUI quad and Port submission
//! path as the race HUD. Text comes from a system font so a broken or missing
//! race pack cannot prevent the error message from being drawn.
use ab_glyph::{point, Font, FontVec, ScaleFont};
use openkart_native_ui::quads;
use openkart_race_engine::{
    race_display_handoff::{NormalRaceDisplay, RaceDisplayNotice, RaceDisplayPlan},
    race_frame_presentation::FramePass,
    BevyRenderer, RuntimeError,
};
use std::path::Path;

pub(crate) fn system_font() -> Result<FontVec, RuntimeError> {
    let windows_fonts = std::env::var_os("WINDIR").map(|path| Path::new(&path).join("Fonts"));
    let font = [
        windows_fonts.as_deref().map(|path| path.join("msyh.ttc")),
        windows_fonts
            .as_deref()
            .map(|path| path.join("segoeui.ttf")),
        Some(Path::new("/System/Library/Fonts/Supplemental/Arial Unicode.ttf").to_path_buf()),
        Some(Path::new("/System/Library/Fonts/STHeiti Medium.ttc").to_path_buf()),
        Some(Path::new("/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc").to_path_buf()),
        Some(Path::new("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc").to_path_buf()),
        Some(Path::new("/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc").to_path_buf()),
        Some(Path::new("/System/Library/Fonts/Helvetica.ttc").to_path_buf()),
        Some(Path::new("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf").to_path_buf()),
        Some(
            Path::new("/usr/share/fonts/truetype/liberation2/LiberationSans-Regular.ttf")
                .to_path_buf(),
        ),
    ]
    .into_iter()
    .flatten()
    .find_map(|path| {
        let bytes = std::fs::read(path).ok()?;
        (0..8).find_map(|index| {
            let font = FontVec::try_from_vec_and_index(bytes.clone(), index).ok()?;
            let scaled = font.as_scaled(16.);
            crate::loading_text::strings()
                .values()
                .flat_map(|text| text.chars())
                .all(|ch| scaled.glyph_id(ch).0 != 0)
                .then_some(font)
        })
    });
    font.ok_or_else(|| RuntimeError::from("No system font for the in-window race notice"))
}

pub(crate) fn line(font: &FontVec, text: &str, px: f32) -> ([u32; 2], Vec<u8>) {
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

pub(super) fn fitted_title(
    font: &FontVec,
    text: &str,
    preferred_px: f32,
    max_width: u32,
) -> ([u32; 2], Vec<u8>) {
    let mut title = text.to_owned();
    let min_font_px = (preferred_px * 0.72).max(1.);
    let mut font_px = preferred_px;
    let (mut size, mut pixels) = line(font, &title, font_px);
    while size[0] > max_width && font_px > min_font_px {
        font_px = (font_px * 0.9).max(min_font_px);
        (size, pixels) = line(font, &title, font_px);
    }
    while size[0] > max_width && title.chars().count() > 1 {
        let mut shortened = title.trim_end_matches('…').to_owned();
        shortened.pop();
        shortened.push('…');
        title = shortened;
        (size, pixels) = line(font, &title, font_px);
    }
    (size, pixels)
}

pub(super) fn draw(
    renderer: &mut BevyRenderer,
    [width, height]: [u32; 2],
    plan: RaceDisplayPlan,
    backdrop: Option<u32>,
    status: Option<&str>,
) -> Result<bool, RuntimeError> {
    if renderer.gpu_lost() {
        return Ok(false);
    }
    let Some(card) = plan.notice_card([width, height]) else {
        return Ok(false);
    };
    let font = system_font()?;
    paint(
        renderer,
        [width, height],
        backdrop,
        |renderer, images, white, quad| {
            let [w, h] = [width, height].map(f64::from);
            for rectangle in card.rectangles {
                quad(white, rectangle.rect, rectangle.color);
            }
            let loading_title = matches!(
                plan.notice,
                Some(
                    RaceDisplayNotice::Loading
                        | RaceDisplayNotice::RetryResources
                        | RaceDisplayNotice::ResourceError
                        | RaceDisplayNotice::GraphicsError
                )
            );
            let title = if loading_title {
                status.unwrap_or(card.title.text)
            } else {
                card.title.text
            };
            let scale = (w / 800.).min(h / 450.);
            let title_max_width = (card.rectangles[0].rect[2] - 48. * scale).max(1.) as u32;
            let (title_size, title_pixels) =
                fitted_title(&font, title, card.title.font_px, title_max_width);
            let title_image = renderer.port_image(
                title_size[0],
                title_size[1],
                &SAMPLER,
                &title_pixels,
                false,
            )?;
            images.push(title_image);
            let [title_w, title_h] = [f64::from(title_size[0]), f64::from(title_size[1])];
            quad(
                title_image,
                [
                    card.title.center[0] - title_w / 2.,
                    card.title.center[1] - title_h / 2.,
                    title_w,
                    title_h,
                ],
                card.title.color,
            );
            if let Some(text) = card.hint {
                let ([iw, ih], pixels) = line(&font, text.text, text.font_px);
                let image = renderer.port_image(iw, ih, &SAMPLER, &pixels, false)?;
                images.push(image);
                let [iw, ih] = [f64::from(iw), f64::from(ih)];
                quad(
                    image,
                    [text.center[0] - iw / 2., text.center[1] - ih / 2., iw, ih],
                    text.color,
                );
            }

            Ok(())
        },
    )
}

pub(super) const SAMPLER: [u32; 4] = [1001, 1001, 1006, 1006];

/// Submit a transient native UI frame and release all uploads, including on failure.
pub(super) fn paint(
    renderer: &mut BevyRenderer,
    [width, height]: [u32; 2],
    backdrop: Option<u32>,
    draw: impl FnOnce(
        &mut BevyRenderer,
        &mut Vec<u32>,
        u32,
        &mut dyn FnMut(u32, [f64; 4], [f64; 4]),
    ) -> Result<(), RuntimeError>,
) -> Result<bool, RuntimeError> {
    renderer.resize(width, height)?;
    let mut images = Vec::new();
    let target = if let Some(backdrop) = backdrop {
        backdrop
    } else {
        let target = renderer.port_image(width, height, &SAMPLER, &[], true)?;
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

        let white = renderer.port_image(1, 1, &SAMPLER, &[255; 4], false)?;
        images.push(white);
        draw(renderer, &mut images, white, &mut quad)?;
        renderer.port_frame(
            0.,
            &commands,
            &NormalRaceDisplay::CLEAR_RGBA,
            &bytes,
            target,
            &[],
            0,
        )?;
        Ok(true)
    })();
    for &image in &images {
        let _ = renderer.port_remove(2, image);
    }
    match result {
        Err(error) if error.is_surface_retry() => Ok(false),
        _ => result,
    }
}
