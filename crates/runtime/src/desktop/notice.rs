//! Display handoff notices use the same NativeUI quad and Port submission
//! path as the race HUD. Text comes from a system font so a broken or missing
//! race pack cannot prevent the error message from being drawn.
use ab_glyph::{Font, FontVec, ScaleFont, point};
use openkart_native_ui::quads;
use openkart_renderer::{
    BevyRenderer, RuntimeError,
    race_display_handoff::{NormalRaceDisplay, RaceDisplayPlan},
    race_frame_presentation::FramePass,
};
use std::path::Path;

fn system_font() -> Result<FontVec, RuntimeError> {
    let windows_fonts = std::env::var_os("WINDIR").map(|path| Path::new(&path).join("Fonts"));
    let font = [
        windows_fonts.as_deref().map(|path| path.join("msyh.ttc")),
        windows_fonts.as_deref().map(|path| path.join("segoeui.ttf")),
        Some(Path::new("/System/Library/Fonts/Supplemental/Arial Unicode.ttf").to_path_buf()),
        Some(Path::new("/System/Library/Fonts/STHeiti Medium.ttc").to_path_buf()),
        Some(Path::new(
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        )
        .to_path_buf()),
        Some(Path::new(
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        )
        .to_path_buf()),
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
            "正在读取客户端资源包扫描赛道车模和角色资源比赛名称与载具数据打开解析贴图生成比赛场景音频已就绪部分不可用编译着色器图形加载失败详细错误信息见终端已等待秒…"
                .chars()
                .all(|ch| scaled.glyph_id(ch).0 != 0)
                .then_some(font)
        })
    });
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
    status: Option<&str>,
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

        if let Some(status) = status {
            let scale = (w / 800.).min(h / 450.);
            let max_width = (w - 40.).max(1.) as u32;
            let mut message = status.to_owned();
            let mut font_px = (13. * scale).clamp(10., 18.) as f32;
            let (mut size, mut pixels) = line(&font, &message, font_px);
            while size[0] > max_width && font_px > 9. {
                font_px = (font_px * 0.9).max(9.);
                (size, pixels) = line(&font, &message, font_px);
            }
            while size[0] > max_width && message.chars().count() > 1 {
                message.pop();
                message.pop();
                message.push('…');
                (size, pixels) = line(&font, &message, font_px);
            }
            let [iw, ih] = [f64::from(size[0]), f64::from(size[1])];
            let left = (w - iw - 24.).max(0.) / 2.;
            let top = (h - ih - 10. * scale).max(0.);
            quad(
                white,
                [left, top, (iw + 24.).min(w), (ih + 8. * scale).min(h - top)],
                [0.01, 0.015, 0.025, 0.42],
            );
            let image = renderer.port_image(size[0], size[1], &sampler, &pixels, false)?;
            images.push(image);
            quad(
                image,
                [left + 12., top + 4. * scale, iw, ih],
                [0.9, 0.94, 1., 0.76],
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
