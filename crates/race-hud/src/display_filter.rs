//! Ordinary race presentation policy for measured surfaces. Hosts provide the
//! filter setting and measured geometry, then execute the compositor passes.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DisplayFilter {
    Off,
    Pixel,
    Crt,
    CrtHeavy,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresentationRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct PresentationSurface {
    pub rect: PresentationRect,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresentationLayout {
    pub separated: bool,
    pub direct_geometry: bool,
}

const ALIGNMENT_EPSILON: f64 = 1e-3;

fn aligned(value: f64) -> bool {
    (value - value.round()).abs() < ALIGNMENT_EPSILON
}

fn integer_scale(value: f64) -> bool {
    value >= 0.999 && aligned(value)
}

/// Decide whether the visible UI layers can share a target with the world.
/// The observed canvas order and the eligibility of real render handles stay
/// with the compositor.
pub fn plan_race_presentation_layout(
    filter_mode: DisplayFilter,
    dpr: f64,
    surface: PresentationSurface,
    main_rect: PresentationRect,
    visible_layers: &[PresentationSurface],
) -> PresentationLayout {
    let dpr = if dpr > 0.0 { dpr } else { 1.0 };
    let base = surface.rect;
    let backing_width = f64::from(surface.width);
    let backing_height = f64::from(surface.height);
    let compatible = integer_scale((base.width * dpr) / backing_width)
        && integer_scale((base.height * dpr) / backing_height)
        && visible_layers.iter().all(|layer| {
            let rect = layer.rect;
            integer_scale((rect.width * backing_width) / base.width / f64::from(layer.width))
                && integer_scale(
                    (rect.height * backing_height) / base.height / f64::from(layer.height),
                )
                && aligned(((rect.left - base.left) * backing_width) / base.width)
                && aligned(((rect.top - base.top) * backing_height) / base.height)
        });
    let unfiltered = filter_mode == DisplayFilter::Off;
    let separated =
        !visible_layers.is_empty() && (!unfiltered || visible_layers.len() > 1 || !compatible);
    let direct_geometry = !separated
        && unfiltered
        && dpr == 1.0
        && base.width == backing_width
        && base.height == backing_height
        && main_rect == base
        && visible_layers.iter().all(|layer| layer.rect == base);
    PresentationLayout {
        separated,
        direct_geometry,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PresentationRequest {
    filter_mode: DisplayFilter,
    dpr: f64,
    surface: PresentationSurface,
    main_rect: PresentationRect,
    visible_layers: Vec<PresentationSurface>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FinalCompositeRequest {
    filter_mode: DisplayFilter,
    final_composite: FinalCompositeGeometry,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FinalCompositeGeometry {
    root_rect: PresentationRect,
    window_size: [f64; 2],
    wide_world: bool,
    dpr: f64,
    pixel: Option<PixelSurfaces>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PixelSurfaces {
    logical_size: [f64; 2],
    sources: Vec<PixelSource>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PixelSource {
    css_size: [f64; 2],
    world: bool,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct CrtOverlay {
    mode: DisplayFilter,
    rect: PresentationRect,
    scanline_css_px: f64,
    phosphor_css_px: f64,
}

#[derive(Debug, PartialEq, Serialize)]
struct PixelLayer {
    index: usize,
    size: [u32; 2],
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(
    tag = "pass",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum FinalPass {
    ReleasePixelUi,
    Present { pixel_grid: Option<[u32; 2]> },
    PaintPixelUi { layers: Vec<PixelLayer> },
    CrtOverlay { overlay: Option<CrtOverlay> },
}

#[derive(Serialize)]
struct FinalComposite {
    passes: [FinalPass; 3],
}

fn plan_final_composite(request: FinalCompositeRequest) -> Result<FinalComposite, String> {
    let FinalCompositeRequest {
        filter_mode,
        final_composite: geometry,
    } = request;
    let [first, second] = if filter_mode == DisplayFilter::Pixel {
        let mut world_grid = None;
        let mut layers = Vec::new();
        if let Some(pixel) = geometry.pixel {
            let sizes = pixel
                .sources
                .iter()
                .map(|source| source.css_size)
                .collect::<Vec<_>>();
            let grid = plan_race_pixel_grid(pixel.logical_size, geometry.root_rect.width, &sizes)?;
            for (index, (source, size)) in pixel.sources.iter().zip(grid).enumerate() {
                if source.world {
                    world_grid.get_or_insert(size);
                } else {
                    layers.push(PixelLayer { index, size });
                }
            }
        }
        [
            FinalPass::Present {
                pixel_grid: world_grid,
            },
            FinalPass::PaintPixelUi { layers },
        ]
    } else {
        [
            FinalPass::ReleasePixelUi,
            FinalPass::Present { pixel_grid: None },
        ]
    };

    let overlay = if matches!(filter_mode, DisplayFilter::Crt | DisplayFilter::CrtHeavy) {
        let rect = if geometry.wide_world {
            PresentationRect {
                left: 0.0,
                top: 0.0,
                width: geometry.window_size[0],
                height: geometry.window_size[1],
            }
        } else {
            geometry.root_rect
        };
        let dpr = if geometry.dpr.is_finite() && geometry.dpr > 0.0 {
            geometry.dpr
        } else {
            1.0
        };
        (rect.width > 0.0 && rect.height > 0.0).then_some(CrtOverlay {
            mode: filter_mode,
            rect,
            scanline_css_px: 4.0 / dpr,
            phosphor_css_px: 3.0 / dpr,
        })
    } else {
        None
    };
    Ok(FinalComposite {
        passes: [first, second, FinalPass::CrtOverlay { overlay }],
    })
}

/// Use the existing layout export at both measurement boundaries. The final
/// composite runs after race layers are encoded and before the outer submit.
pub fn normal_race_presentation_layout_json(request: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Request {
        Final(FinalCompositeRequest),
        Layout(PresentationRequest),
    }
    let request: Request = serde_json::from_str(request).map_err(|err| err.to_string())?;
    match request {
        Request::Final(request) => serde_json::to_string(&plan_final_composite(request)?),
        Request::Layout(request) => serde_json::to_string(&plan_race_presentation_layout(
            request.filter_mode,
            request.dpr,
            request.surface,
            request.main_rect,
            &request.visible_layers,
        )),
    }
    .map_err(|err| err.to_string())
}

const PIXEL_BUDGET_MULTIPLIER: f64 = 8.0;
const MAX_PIXEL_EDGE: u32 = 4096;

fn grid_extent(value: f64) -> u32 {
    let rounded = if aligned(value) {
        value.round()
    } else {
        value.floor()
    };
    rounded.clamp(1.0, f64::from(MAX_PIXEL_EDGE)) as u32
}

/// Pixel mode uses one logical lattice across the world and the UI. The
/// inputs are CSS measurements and logical dimensions, independent of DPR.
/// The output dimensions follow the exact order of the measured surfaces.
pub fn plan_race_pixel_grid(
    logical_size: [f64; 2],
    root_css_width: f64,
    visible_css_sizes: &[[f64; 2]],
) -> Result<Vec<[u32; 2]>, String> {
    let [width, height] = logical_size;
    if width <= 0.0 || height <= 0.0 || root_css_width <= 0.0 {
        return Ok(Vec::new());
    }
    let scale = root_css_width / width;
    let budget = width * height * PIXEL_BUDGET_MULTIPLIER;
    let mut total = 0.0;
    let mut ratio = 1.0 / scale;
    for &[w, h] in visible_css_sizes {
        if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
            return Err("Invalid visible race pixel surface size".into());
        }
        total += w * h;
        ratio = ratio.min(f64::from(MAX_PIXEL_EDGE) / w.max(h));
    }
    ratio = ratio.min((budget / total.max(1.0_f64)).sqrt());
    Ok(visible_css_sizes
        .iter()
        .map(|&[w, h]| [grid_extent(w * ratio), grid_extent(h * ratio)])
        .collect())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PixelGridRequest {
    logical_size: [f64; 2],
    root_css_width: f64,
    visible_css_sizes: Vec<[f64; 2]>,
}

pub fn normal_race_pixel_grid_json(request: &str) -> Result<String, String> {
    let request: PixelGridRequest = serde_json::from_str(request).map_err(|err| err.to_string())?;
    let sizes = plan_race_pixel_grid(
        request.logical_size,
        request.root_css_width,
        &request.visible_css_sizes,
    )?;
    serde_json::to_string(&sizes).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn rect(left: f64, width: f64, height: f64) -> PresentationRect {
        PresentationRect {
            left,
            top: 10.0,
            width,
            height,
        }
    }

    #[test]
    fn display_filter_keeps_exact_geometry_direct_only_when_off() {
        let base = rect(20.0, 800.0, 600.0);
        let surface = PresentationSurface {
            rect: base,
            width: 800,
            height: 600,
        };
        for filter in [
            DisplayFilter::Off,
            DisplayFilter::Pixel,
            DisplayFilter::Crt,
            DisplayFilter::CrtHeavy,
        ] {
            let off = filter == DisplayFilter::Off;
            assert_eq!(
                plan_race_presentation_layout(filter, 1.0, surface, base, &[surface]),
                PresentationLayout {
                    separated: !off,
                    direct_geometry: off
                }
            );
            assert_eq!(
                plan_race_presentation_layout(filter, 1.0, surface, base, &[]),
                PresentationLayout {
                    separated: false,
                    direct_geometry: off
                }
            );
        }
    }

    #[test]
    fn unfiltered_layout_preserves_layer_count_and_resampling_constraints() {
        let base = rect(20.0, 800.0, 600.0);
        let surface = PresentationSurface {
            rect: base,
            width: 800,
            height: 600,
        };
        let cropped = PresentationSurface {
            rect: rect(20.0, 400.0, 600.0),
            width: 400,
            height: 600,
        };
        let subpixel = PresentationSurface {
            rect: rect(20.01, 400.0, 600.0),
            ..cropped
        };
        for (dpr, main, layers, separated, direct) in [
            (2.0, base, vec![surface], false, false),
            (1.5, base, vec![surface], true, false),
            (0.0, base, vec![surface], false, true),
            (1.0, cropped.rect, vec![surface], false, false),
            (1.0, base, vec![cropped], false, false),
            (1.0, base, vec![subpixel], true, false),
            (1.0, base, vec![surface, surface], true, false),
        ] {
            assert_eq!(
                plan_race_presentation_layout(DisplayFilter::Off, dpr, surface, main, &layers),
                PresentationLayout {
                    separated,
                    direct_geometry: direct
                }
            );
        }
    }

    #[test]
    fn pixel_output_uses_one_ratio_and_handles_scale_area_and_edge_limits() {
        let logical = [800.0, 600.0];
        let order = [[1599.9999, 1200.0], [800.0, 1199.2], [0.5, 0.5]];
        assert_eq!(
            plan_race_pixel_grid(logical, 1600.0, &order).unwrap(),
            [[800, 600], [400, 599], [1, 1]]
        );
        let multiple = [[1600.0, 1200.0]; 9];
        assert_eq!(
            plan_race_pixel_grid(logical, 800.0, &multiple).unwrap(),
            [[754, 565]; 9]
        );
        let wide = [[8192.0, 300.0], [2048.0, 150.0]];
        assert_eq!(
            plan_race_pixel_grid([2048.0, 900.0], 2048.0, &wide).unwrap(),
            [[4096, 150], [1024, 75]]
        );
        assert!(plan_race_pixel_grid(logical, 0.0, &order)
            .unwrap()
            .is_empty());
        assert!(plan_race_pixel_grid(logical, 800.0, &[[0.0, 600.0]]).is_err());
    }

    fn final_plan(mode: &str, geometry: Value) -> Value {
        let request = json!({"filterMode": mode, "finalComposite": geometry});
        serde_json::from_str(&normal_race_presentation_layout_json(&request.to_string()).unwrap())
            .unwrap()
    }

    fn final_geometry(wide_world: bool, dpr: f64) -> Value {
        json!({
            "rootRect": {"left": 20.0, "top": 50.0, "width": 1600.0, "height": 1200.0},
            "windowSize": [1800.0, 1320.0], "wideWorld": wide_world, "dpr": dpr,
        })
    }

    #[test]
    fn final_pixel_plan_submits_the_scene_before_painting_ui_in_measured_order() {
        let mut geometry = final_geometry(true, 2.0);
        geometry["pixel"] = json!({
            "logicalSize": [800, 600],
            "sources": [
                {"cssSize": [400, 200], "world": false},
                {"cssSize": [1600, 1200], "world": true},
                {"cssSize": [800, 1199.2], "world": false}
            ],
        });
        let layers = json!([{"index": 0, "size": [200, 100]}, {"index": 2, "size": [400, 599]}]);
        assert_eq!(
            final_plan("pixel", geometry.clone()),
            json!({"passes": [
                {"pass": "present", "pixelGrid": [800, 600]},
                {"pass": "paintPixelUi", "layers": layers},
                {"pass": "crtOverlay", "overlay": null}
            ]})
        );
        // A valid UI layer can still paint when the platform has no world canvas.
        geometry["pixel"]["sources"] = json!([{"cssSize": [400, 200], "world": false}]);
        let plan = final_plan("pixel", geometry);
        assert_eq!(plan["passes"][0]["pixelGrid"], Value::Null);
        assert_eq!(
            plan["passes"][1]["layers"],
            json!([{"index": 0, "size": [200, 100]}])
        );
        assert_eq!(
            final_plan("pixel", final_geometry(true, 1.0))["passes"][1]["layers"],
            json!([])
        );
    }

    #[test]
    fn final_crt_bounds_and_visibility_follow_the_active_world_and_filter() {
        let boxed = final_geometry(false, 2.0);
        let wide = final_geometry(true, 0.0);
        let mut hidden = boxed.clone();
        hidden["rootRect"]["height"] = json!(0.0);
        for (mode, geometry, overlay) in [
            ("off", boxed.clone(), Value::Null),
            (
                "crt",
                boxed.clone(),
                json!({"mode": "crt", "rect": boxed["rootRect"],
                "scanlineCssPx": 2.0, "phosphorCssPx": 1.5}),
            ),
            (
                "crt-heavy",
                wide,
                json!({"mode": "crt-heavy",
                "rect": {"left": 0.0, "top": 0.0, "width": 1800.0, "height": 1320.0},
                "scanlineCssPx": 4.0, "phosphorCssPx": 3.0}),
            ),
            ("crt", hidden, Value::Null),
        ] {
            assert_eq!(
                final_plan(mode, geometry),
                json!({"passes": [
                    {"pass": "releasePixelUi"},
                    {"pass": "present", "pixelGrid": null},
                    {"pass": "crtOverlay", "overlay": overlay}
                ]})
            );
        }
    }

    #[test]
    fn inner_layout_request_keeps_its_existing_wire_shape() {
        let rect = json!({"left": 0.0, "top": 0.0, "width": 800.0, "height": 600.0});
        let result = normal_race_presentation_layout_json(
            &json!({
                "filterMode": "off", "dpr": 1.0,
                "surface": {"rect": rect, "width": 800, "height": 600}, "mainRect": rect,
                "visibleLayers": [{"rect": rect, "width": 800, "height": 600}]
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&result).unwrap(),
            json!({"separated": false, "directGeometry": true})
        );
    }
}
