//! Pure race-display layout math ported from the authored widescreen HUD
//! presentation. No windowing, GPU, or UI tree types live here.

/// Authored logical HUD canvas used by the original 4:3 race presentation.
pub const BASE_WIDTH: f64 = 800.0;
pub const BASE_HEIGHT: f64 = 600.0;
/// Aspect ratio shared by the authored world/HUD projection.
pub const HUD_ASPECT: f64 = 1600.0 / 900.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn from_edges(left: f64, top: f64, right: f64, bottom: f64) -> Self {
        Self {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        }
    }
}

/// Result of `raceDisplayViewport` for the expanded widescreen presentation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RaceViewport {
    pub width: f64,
    pub height: f64,
    pub hud_x: f64,
    pub hud_y: f64,
    pub pixel_ratio: f64,
    pub css_width: f64,
    pub css_height: f64,
    pub base_aspect: f64,
}

/// Port of the authored backbuffer scale computation.
pub fn backbuffer_scale(
    width: f64,
    height: f64,
    ratio: f64,
    base_width: f64,
    base_height: f64,
) -> f64 {
    let w = if width.is_finite() && width > 0.0 {
        width
    } else {
        base_width
    };
    let h = if height.is_finite() && height > 0.0 {
        height
    } else {
        base_height
    };
    let dpr = if ratio.is_finite() && ratio > 0.0 {
        ratio
    } else {
        1.0
    };
    let physical_width = (w * dpr).round();
    let physical_height = (h * dpr).round();
    let mut scale = (physical_width / base_width).max(physical_height / base_height);
    if (base_width * scale).floor() < physical_width
        || (base_height * scale).floor() < physical_height
    {
        scale += f64::EPSILON * 1.0_f64.max(scale);
    }
    scale
}

// PARITY-LOCK(viewport): Math.round ties towards positive infinity.
fn js_round(x: f64) -> f64 {
    if x - x.floor() >= 0.5 {
        x.ceil()
    } else {
        x.floor()
    }
}

/// Port of `calculateRaceViewport` for a root presentation rect.
#[allow(clippy::too_many_arguments)]
pub fn race_display_viewport(
    root_width: f64,
    root_height: f64,
    root_left: f64,
    root_top: f64,
    window_width: f64,
    window_height: f64,
    dpr: f64,
    base_width: f64,
    base_height: f64,
) -> Result<RaceViewport, String> {
    if ![
        root_width,
        root_height,
        root_left,
        root_top,
        window_width,
        window_height,
        dpr,
    ]
    .iter()
    .all(|v| v.is_finite())
        || ![root_width, root_height, window_width, window_height, dpr]
            .iter()
            .all(|v| *v > 0.0)
    {
        return Err("Invalid race viewport dimensions".into());
    }
    let scale = backbuffer_scale(root_width, root_height, dpr, base_width, base_height);
    let pixel_width = (window_width * dpr).round().max(1.0);
    let pixel_height = (window_height * dpr).round().max(1.0);
    let fit = |pixels: f64| {
        let units = pixels / scale;
        if (units * scale).floor() < pixels {
            units + f64::EPSILON * 1.0_f64.max(units)
        } else {
            units
        }
    };
    Ok(RaceViewport {
        width: fit(pixel_width),
        height: fit(pixel_height),
        pixel_ratio: scale,
        hud_x: js_round(root_left * dpr) / scale,
        hud_y: (pixel_height - js_round((root_top + root_height) * dpr)) / scale,
        css_width: pixel_width / dpr,
        css_height: pixel_height / dpr,
        base_aspect: base_width / base_height,
    })
}

/// Exact port of `raceDisplayViewport` (includes the p3553 high-definition
/// pixel-ratio guard used by the original presentation owner).
#[allow(clippy::too_many_arguments)]
pub fn authored_race_display_viewport(
    root_width: f64,
    root_height: f64,
    root_left: f64,
    root_top: f64,
    window_width: f64,
    window_height: f64,
    wide_screen: bool,
    high_definition: bool,
    max_dimension: f64,
    base_width: f64,
    base_height: f64,
) -> Result<(RaceViewport, f64), String> {
    if ![
        root_width,
        root_height,
        root_left,
        root_top,
        window_width,
        window_height,
        max_dimension,
        base_width,
        base_height,
    ]
    .iter()
    .all(|v| v.is_finite())
        || ![
            root_width,
            root_height,
            window_width,
            window_height,
            max_dimension,
            base_width,
            base_height,
        ]
        .iter()
        .all(|v| *v > 0.0)
    {
        return Err("Invalid race display dimensions".into());
    }
    let viewport = if wide_screen {
        race_display_viewport(
            root_width,
            root_height,
            root_left,
            root_top,
            window_width,
            window_height,
            1.0,
            base_width,
            base_height,
        )?
    } else {
        RaceViewport {
            width: base_width,
            height: base_height,
            hud_x: 0.0,
            hud_y: 0.0,
            pixel_ratio: 1.0,
            css_width: root_width,
            css_height: root_height,
            base_aspect: base_width / base_height,
        }
    };
    let requested: f64 = if high_definition { 2.0 } else { 1.0 };
    let max_pixels = BASE_WIDTH * BASE_HEIGHT * 8.0;
    let mut pixel_ratio = requested
        .min((max_pixels / (viewport.width * viewport.height)).sqrt())
        .min(max_dimension / viewport.width)
        .min(max_dimension / viewport.height);
    while viewport.width * pixel_ratio > max_dimension
        || viewport.height * pixel_ratio > max_dimension
        || viewport.width * viewport.height * pixel_ratio * pixel_ratio > max_pixels
    {
        pixel_ratio *= 1.0 - 1.0e-12;
    }
    Ok((
        RaceViewport {
            pixel_ratio,
            ..viewport
        },
        base_width / base_height,
    ))
}

/// Port of `adaptiveHudOffset`. `width` is the presented logical HUD width
/// (which can exceed `base_width` on widescreen windows), and `origin` is the
/// authored HUD left margin in logical units.
pub fn adaptive_hud_offset(
    rect: Rect,
    width: f64,
    origin: f64,
    anchor: Option<&str>,
    base_width: f64,
) -> Result<f64, String> {
    if ![rect.x, rect.width, width, origin, base_width]
        .iter()
        .all(|v| v.is_finite())
        || base_width <= 0.0
        || rect.width < 0.0
        || width < base_width
    {
        return Err("Invalid adaptive HUD layout dimensions".into());
    }
    let center = base_width * 0.5;
    if anchor == Some("left") {
        return Ok(0.0 - origin);
    }
    if anchor == Some("center") {
        return Ok((width - rect.width) * 0.5 - origin - rect.x);
    }
    if rect.x + rect.width <= center {
        return Ok((rect.x / base_width) * width - origin - rect.x);
    }
    if rect.x >= center {
        return Ok(width
            - ((base_width - rect.x - rect.width) / base_width) * width
            - rect.width
            - origin
            - rect.x);
    }
    Ok((width - base_width) * 0.5 - origin)
}

/// Concrete frame transform passed to the NativeUI evaluator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplayLayout {
    pub ui_logical: [f64; 2],
    pub physical: [f64; 2],
    pub scale_factor: f64,
    pub ratio: f64,
    pub origin_x: f64,
    pub origin_y: f64,
    /// Presented logical canvas width (larger than `ui_logical[0]` when the
    /// adaptive widescreen anchoring is active).
    pub canvas_width: f64,
    pub canvas_height: f64,
    pub adaptive: bool,
}

impl DisplayLayout {
    /// Builds the HUD projection for a physical backbuffer and the UI source's
    /// logical coordinate space. Wide windows use the adaptive horizontal
    /// presentation; 4:3 and taller windows keep uniform letterboxing.
    pub fn from_metrics(
        physical: [u32; 2],
        scale_factor: f64,
        ui_logical: [f64; 2],
        allow_adaptive: bool,
    ) -> Self {
        let [sw, sh] = [f64::from(physical[0]), f64::from(physical[1])];
        let [lw, lh] = ui_logical;
        let dpr = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };
        let wide =
            allow_adaptive && sw > 0.0 && sh > 0.0 && lw > 0.0 && lh > 0.0 && sw / sh > lw / lh;
        if wide {
            let ratio = sh / lh;
            Self {
                ui_logical,
                physical: [sw, sh],
                scale_factor: dpr,
                ratio,
                origin_x: 0.0,
                origin_y: 0.0,
                canvas_width: sw / ratio,
                canvas_height: lh,
                adaptive: true,
            }
        } else {
            let ratio = if sw > 0.0 && sh > 0.0 && lw > 0.0 && lh > 0.0 {
                (sw / lw).min(sh / lh)
            } else {
                1.0
            };
            Self {
                ui_logical,
                physical: [sw, sh],
                scale_factor: dpr,
                ratio,
                origin_x: (sw - lw * ratio) * 0.5 / ratio,
                origin_y: (sh - lh * ratio) * 0.5 / ratio,
                canvas_width: lw,
                canvas_height: lh,
                adaptive: false,
            }
        }
    }

    /// NativeUI frame row `[w, h, physicalW, physicalH, ratio, originX, originY, 1, 0]`.
    pub fn frame(&self) -> [f64; 9] {
        [
            self.ui_logical[0],
            self.ui_logical[1],
            self.physical[0],
            self.physical[1],
            self.ratio,
            self.origin_x,
            self.origin_y,
            1.0,
            0.0,
        ]
    }

    /// Projects a logical UI rect (including an adaptive horizontal offset)
    /// to physical top-down `[left, top, width, height]`.
    pub fn project_rect(&self, rect: Rect, horizontal_offset: f64) -> [f64; 4] {
        let left = (self.origin_x + rect.x + horizontal_offset) * self.ratio;
        let top = (self.origin_y + rect.y) * self.ratio;
        [left, top, rect.width * self.ratio, rect.height * self.ratio]
    }
}

/// The accepted NativeUI backing fit. Its density may be constrained by the
/// device after the presentation plan selects a logical canvas.
#[derive(Clone, Copy, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HudSurface {
    pub size: [f64; 2],
    pub origin: [f64; 2],
    pub ratio: f64,
}

impl HudSurface {
    pub(crate) fn layout(
        self,
        physical: [u32; 2],
        logical: [f64; 2],
        adaptive: bool,
    ) -> Result<DisplayLayout, String> {
        if !self
            .size
            .iter()
            .chain([&self.ratio])
            .all(|&n| n.is_finite() && n > 0.)
            || !self.origin.iter().all(|n| n.is_finite())
            || adaptive && self.size[0] < logical[0]
        {
            return Err("Invalid ordinary race HUD surface".into());
        }
        Ok(DisplayLayout {
            ui_logical: logical,
            physical: physical.map(f64::from),
            scale_factor: self.ratio,
            ratio: self.ratio,
            origin_x: self.origin[0],
            origin_y: self.origin[1],
            canvas_width: self.size[0],
            canvas_height: self.size[1],
            adaptive,
        })
    }
}

/// Select the ordinary race NativeUI surface before the host allocates it.
/// Viewport offsets are the accepted race-display coordinates.
pub fn hud_surface_parameter(input: &str) -> Result<String, String> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Input {
        logical_size: [f64; 2],
        viewport: Option<[f64; 4]>,
        enabled: bool,
        wide_screen: bool,
        adaptive_hud: bool,
        backdrop_visible: bool,
        source_ratio: f64,
    }
    let input: Input = serde_json::from_str(input).map_err(|err| err.to_string())?;
    let [base_width, base_height] = input.logical_size;
    if ![base_width, base_height, input.source_ratio]
        .iter()
        .all(|&n| n.is_finite() && n > 0.)
        || input.viewport.is_some_and(|[width, height, x, y]| {
            width <= 0. || height <= 0. || ![width, height, x, y].iter().all(|n| n.is_finite())
        })
    {
        return Err("Invalid ordinary HUD presentation metrics".into());
    }
    let wide = input
        .viewport
        .filter(|_| input.enabled && input.wide_screen);
    let adaptive = input.adaptive_hud && wide.is_some_and(|view| view[0] >= base_width);
    let presentation =
        if let Some([width, height, x, y]) = wide.filter(|_| adaptive || input.backdrop_visible) {
            Some([width, x, input.source_ratio, height, y])
        } else if input.enabled && input.source_ratio > 1. {
            Some([base_width, 0., input.source_ratio, base_height, 0.])
        } else {
            None
        };
    Ok(serde_json::json!({"adaptive": adaptive, "presentation": presentation}).to_string())
}

/// Computes the adaptive horizontal offsets for top-level HUD groups.
pub fn adaptive_offsets(
    groups: &[(Rect, Option<&str>)],
    layout: &DisplayLayout,
) -> Result<Vec<f64>, String> {
    if !layout.adaptive {
        return Ok(vec![0.0; groups.len()]);
    }
    groups
        .iter()
        .map(|(rect, anchor)| {
            adaptive_hud_offset(
                *rect,
                layout.canvas_width,
                layout.origin_x,
                *anchor,
                layout.ui_logical[0],
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_hud_surface_selects_adaptive_backdrop_density_and_release() {
        use serde_json::{json, Value};
        let mut input = json!({
            "logicalSize": [1024, 768], "viewport": [1360,768,164,0],
            "enabled":true, "wideScreen":true, "adaptiveHud":true, "backdropVisible":false,
            "sourceRatio":2
        });
        let plan = |input: &Value| {
            serde_json::from_str::<Value>(&hud_surface_parameter(&input.to_string()).unwrap())
                .unwrap()
        };
        assert_eq!(
            plan(&input),
            json!({"adaptive":true,"presentation":[1360.,164.,2.,768.,0.]})
        );
        input["adaptiveHud"] = false.into();
        assert_eq!(
            plan(&input),
            json!({"adaptive":false,"presentation":[1024.,0.,2.,768.,0.]})
        );
        input["backdropVisible"] = true.into();
        assert_eq!(
            plan(&input),
            json!({"adaptive":false,"presentation":[1360.,164.,2.,768.,0.]})
        );
        input["enabled"] = false.into();
        assert_eq!(plan(&input), json!({"adaptive":false,"presentation":null}));
        input["enabled"] = true.into();
        input["adaptiveHud"] = true.into();
        input["viewport"] = json!([1023, 768, 0, 0]);
        assert_eq!(plan(&input)["adaptive"], false);
        input["viewport"] = json!([1024, 768, 0, 0]);
        assert_eq!(plan(&input)["adaptive"], true);
    }

    #[test]
    fn display_layout_letterboxes_4_3_and_expands_16_9_adaptively() {
        let four_three = DisplayLayout::from_metrics([1920, 1440], 1.0, [800.0, 600.0], true);
        assert!(!four_three.adaptive);
        assert_eq!(four_three.ratio, 2.4);
        assert_eq!(four_three.origin_x, 0.0);
        let sixteen_nine = DisplayLayout::from_metrics([2560, 1440], 2.0, [800.0, 600.0], true);
        assert!(sixteen_nine.adaptive);
        assert_eq!(sixteen_nine.ratio, 2.4);
        assert!((sixteen_nine.canvas_width - 2560.0 / 2.4).abs() < 1e-9);
        let frame = sixteen_nine.frame();
        assert_eq!(frame[0..2], [800.0, 600.0]);
        assert_eq!(frame[4], 2.4);
        assert_eq!(frame[5..7], [0.0, 0.0]);
    }

    #[test]
    fn adaptive_offset_anchors_left_center_and_right_groups() {
        let left = adaptive_hud_offset(Rect::new(0.0, 10.0, 100.0, 20.0), 1200.0, 0.0, None, 800.0)
            .unwrap();
        assert_eq!(left, 0.0);
        let right = adaptive_hud_offset(
            Rect::new(700.0, 10.0, 100.0, 20.0),
            1200.0,
            0.0,
            None,
            800.0,
        )
        .unwrap();
        assert!((right - 400.0).abs() < 1e-9);
        let center = adaptive_hud_offset(
            Rect::new(350.0, 10.0, 100.0, 20.0),
            1200.0,
            0.0,
            Some("center"),
            800.0,
        )
        .unwrap();
        assert!((center - 200.0).abs() < 1e-9);
        assert!(
            adaptive_hud_offset(Rect::new(0.0, 0.0, 10.0, 10.0), 700.0, 0.0, None, 800.0).is_err()
        );
    }

    #[test]
    fn authored_viewport_matches_widescreen_ratio_and_pixel_guard() {
        let (viewport, aspect) = authored_race_display_viewport(
            1280.0, 720.0, 0.0, 0.0, 1280.0, 720.0, true, true, 4096.0, 800.0, 600.0,
        )
        .unwrap();
        assert_eq!(viewport.width, 800.0);
        assert_eq!(viewport.height, 450.0);
        assert_eq!(viewport.css_width, 1280.0);
        assert_eq!(viewport.css_height, 720.0);
        assert!((aspect - 800.0 / 600.0).abs() < 1e-12);
        let (nominal, _) = authored_race_display_viewport(
            1280.0, 720.0, 0.0, 0.0, 1280.0, 720.0, false, false, 4096.0, 800.0, 600.0,
        )
        .unwrap();
        assert_eq!((nominal.width, nominal.height), (800.0, 600.0));
        assert_eq!(nominal.pixel_ratio, 1.0);
    }

    #[test]
    fn project_rect_accounts_for_letterbox_and_adaptive_offsets() {
        let layout = DisplayLayout::from_metrics([2560, 1440], 2.0, [800.0, 600.0], true);
        let rect = Rect::new(576.0, 209.0, 192.0, 192.0);
        let physical = layout.project_rect(rect, 0.0);
        assert_eq!(physical[0], 576.0 * 2.4);
        assert_eq!(physical[1], 209.0 * 2.4);
        let shifted = layout.project_rect(rect, 100.0);
        assert_eq!(shifted[0], (576.0 + 100.0) * 2.4);
    }
}

/// A DOM root is already centered by its host, even when rounded margins differ.
pub fn rooted_hud_offset(
    rect: Rect,
    width: f64,
    origin: f64,
    centered: bool,
    base: f64,
) -> Result<f64, String> {
    let edge = adaptive_hud_offset(rect, width, origin, None, base)?;
    let middle = base * 0.5;
    Ok(if centered {
        middle - rect.x - rect.width * 0.5
    } else if rect.x < middle && rect.x + rect.width > middle {
        0.0
    } else {
        edge
    })
}
