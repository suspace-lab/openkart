//! Ordinary solo touch HUD decisions over existing race observations.
use crate::presentation::HudTiming;
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TouchHud {
    pub nitro_slots: [bool; 3],
    pub nitro_usable: bool,
    /// Top-down logical HUD coordinates, [left, top, width, height].
    pub minimap_rect: Option<[f64; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub controls: Option<TouchControls>,
}

/// Existing activity state and local input facts supplied by the touch adapter.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TouchControlInput {
    pub input_active: bool,
    #[serde(default)]
    pub launched: bool,
    #[serde(default)]
    pub start_pressed: bool,
    #[serde(default)]
    pub small_boost_consumed: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct TouchControlGate {
    pub surface_ready: bool,
    pub finish_menu: bool,
    pub rewinding: bool,
    pub settings_open: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct TouchDriveObservation {
    pub small_boost_ready: bool,
    pub secondary: Option<(f64, bool)>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TouchControls {
    /// Whether to offer the race pause/resume control.
    pub available: bool,
    pub paused: bool,
    /// Whether the race admits driving contacts, before editor/DOM gates.
    pub drive_available: bool,
    /// A live window observation can rearm the host's queued manual edges.
    /// None keeps that latch unchanged during rewind preview.
    pub small_boost_ready: Option<bool>,
    pub small_boost_usable: bool,
    pub secondary: Option<SecondaryControl>,
    pub start: StartControl,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecondaryControl {
    pub usable: bool,
    pub charge: f64,
    pub active: bool,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartControl {
    pub can_launch: bool,
    pub visible: bool,
    pub animation_seconds: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layers: Option<[crate::touch_start::Paint; 4]>,
}

impl TouchHud {
    pub fn new(timing: HudTiming, nitro_slots: [bool; 3], minimap_rect: Option<[f64; 4]>) -> Self {
        Self {
            nitro_slots,
            nitro_usable: timing.phase == 2 && !timing.paused,
            minimap_rect,
            controls: None,
        }
    }

    pub fn with_controls(
        mut self,
        timing: HudTiming,
        input: TouchControlInput,
        gate: TouchControlGate,
        live: Option<TouchDriveObservation>,
    ) -> Self {
        let paused = timing.paused || gate.finish_menu;
        let available = input.input_active
            && gate.surface_ready
            && !gate.rewinding
            && !gate.finish_menu
            && !gate.settings_open
            && (matches!(timing.phase, 1 | 2) || timing.paused);
        let drive_available = available && !paused;
        self.nitro_usable &= drive_available;
        let live = live.filter(|_| !gate.rewinding);
        let small_boost_ready = live.map(|live| live.small_boost_ready);
        let can_launch =
            drive_available && !input.launched && (timing.countdown.visible || self.nitro_usable);
        self.controls = Some(TouchControls {
            available,
            paused,
            drive_available,
            small_boost_ready,
            small_boost_usable: self.nitro_usable
                && small_boost_ready == Some(true)
                && !input.small_boost_consumed,
            secondary: live.and_then(|live| {
                live.secondary.map(|(charge, active)| SecondaryControl {
                    usable: self.nitro_usable,
                    charge: if charge.is_nan() {
                        0.
                    } else {
                        charge.clamp(0., 1.)
                    },
                    active,
                })
            }),
            start: StartControl {
                layers: None,
                can_launch,
                visible: drive_available && (can_launch || input.start_pressed),
                animation_seconds: if gate.rewinding {
                    0.
                } else {
                    timing.countdown.elapsed_seconds
                },
            },
        });
        self
    }

    pub fn sample_start_artwork(&mut self, artwork: &crate::touch_start::StartArtwork, editing: bool) {
        if let Some(controls) = &mut self.controls {
            let start = &mut controls.start;
            let seconds = if editing { 3. } else { start.animation_seconds };
            start.layers = Some(artwork.sample(seconds));
        }
    }
}

pub fn nitro_slots(slots: impl IntoIterator<Item = (f64, bool)>) -> [bool; 3] {
    let mut available = [false; 3];
    for (button, (item, disabled)) in available.iter_mut().zip(slots) {
        *button = item == 6. && !disabled;
    }
    available
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MinimapGeometry {
    pub toolbar_size: [f64; 2],
    pub pad: [f64; 4],
    pub canvas: [f64; 4],
    pub viewport: [f64; 2],
    pub hud_origin: [f64; 2],
    /// Saved center (percent of pad) and scale. Both control modes share the default.
    pub profile: Option<[f64; 3]>,
}

impl MinimapGeometry {
    pub fn layout(self) -> Option<[f64; 4]> {
        let [toolbar_w, toolbar_h] = self.toolbar_size;
        let [pad_x, pad_y, pad_w, pad_h] = self.pad;
        let [canvas_x, canvas_y, canvas_w, canvas_h] = self.canvas;
        let [view_w, view_h] = self.viewport;
        let [origin_x, origin_y] = self.hud_origin;
        let positive = |value: f64| value.is_finite() && value > 0.;
        if ![
            toolbar_w, toolbar_h, pad_w, pad_h, canvas_w, canvas_h, view_w, view_h,
        ]
        .into_iter()
        .all(positive)
            || ![pad_x, pad_y, canvas_x, canvas_y, origin_x, origin_y]
                .into_iter()
                .all(f64::is_finite)
        {
            return None;
        }

        let scale = (toolbar_w / 1136.).min(toolbar_h / 640.);
        let [center_x, center_y, size] = self.profile.unwrap_or([
            (1. - 115. * scale / toolbar_w) * 100.,
            (1. - 465. * scale / toolbar_h) * 100.,
            1.,
        ]);
        let width = (160. * scale / toolbar_w) * pad_w * size;
        let height = (160. / 640.) * pad_h * size;
        if !positive(width) || !positive(height) || !center_x.is_finite() || !center_y.is_finite() {
            return None;
        }

        let left = pad_x.max(canvas_x);
        let top = pad_y.max(canvas_y);
        let right = (pad_x + pad_w).min(canvas_x + canvas_w);
        let bottom = (pad_y + pad_h).min(canvas_y + canvas_h);
        let fit = 1f64
            .min((right - left) / width)
            .min((bottom - top) / height);
        if !positive(fit) {
            return None;
        }

        let width = width * fit;
        let height = height * fit;
        let x = left.max((pad_x + center_x / 100. * pad_w - width / 2.).min(right - width));
        let y = top.max((pad_y + center_y / 100. * pad_h - height / 2.).min(bottom - height));
        let map_w = (width / canvas_w * view_w).min(view_w);
        let map_h = (height / canvas_h * view_h).min(view_h);
        let result = [
            ((x - canvas_x) / canvas_w * view_w)
                .min(view_w - map_w)
                .max(0.)
                - origin_x,
            ((y - canvas_y) / canvas_h * view_h)
                .min(view_h - map_h)
                .max(0.)
                - origin_y,
            map_w,
            map_h,
        ];
        result.into_iter().all(f64::is_finite).then_some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geometry() -> MinimapGeometry {
        MinimapGeometry {
            toolbar_size: [1136., 640.],
            pad: [0., 0., 1136., 640.],
            canvas: [0., 0., 1136., 640.],
            viewport: [1136., 640.],
            hud_origin: [0., 0.],
            profile: None,
        }
    }

    fn close(actual: [f64; 4], expected: [f64; 4]) {
        for (actual, expected) in actual.into_iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-8, "{actual} != {expected}");
        }
    }

    #[test]
    fn default_and_saved_minimap_use_css_bounds_then_apply_hud_origin() {
        close(geometry().layout().unwrap(), [941., 95., 160., 160.]);
        let translated = MinimapGeometry {
            pad: [32., 20., 1136., 640.],
            canvas: [32., 20., 1136., 640.],
            viewport: [2272., 1280.],
            hud_origin: [8., 12.],
            profile: Some([50., 50., 0.5]),
            ..geometry()
        };
        close(translated.layout().unwrap(), [1048., 548., 160., 160.]);
    }

    #[test]
    fn oversized_minimap_fits_inside_letterbox_without_changing_proportions() {
        let clipped = MinimapGeometry {
            canvas: [100., 120., 936., 400.],
            viewport: [936., 400.],
            profile: Some([99., 0., 4.]),
            ..geometry()
        };
        close(clipped.layout().unwrap(), [536., 0., 400., 400.]);
        assert!(MinimapGeometry {
            canvas: [0., 641., 1136., 640.],
            ..clipped
        }
        .layout()
        .is_none());
        assert!(MinimapGeometry {
            pad: [0.; 4],
            ..clipped
        }
        .layout()
        .is_none());
    }
}
