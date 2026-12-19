//! Shared render-port scene configuration and per-frame HUD scene plan.
use crate::{DisplayLayout, Rect};
use serde_json::{json, Value};

pub const MINIMAP_SCENES: &[&str] = &["stage_/common/minimap.1s", "stage/common/minimap.1s"];
pub const MINIMAP_NODES: [&str; 3] = ["minimap", "me", "other"];

pub struct BoostAssets {
    pub scenes: &'static [&'static str],
    pub texture_roots: &'static [&'static str],
    pub charge_nodes: &'static [&'static str],
    pub hidden_charge_nodes: &'static [&'static str],
}

pub const CLASSIC_BOOST_ASSETS: BoostAssets = BoostAssets {
    scenes: &[
        "stage_/common/action/\u{bd80}\u{c2a4}\u{d130}\u{cc28}\u{c9c0}.1s",
        "stage_/common/action/\u{bd80}\u{c2a4}\u{d130}\u{d480}.1s",
    ],
    texture_roots: &["stage_/common/action", "stage_/common"],
    charge_nodes: &["\u{bd80}\u{c2a4}\u{d130} \u{ac8c}\u{c774}\u{c9c0}01"],
    hidden_charge_nodes: &[],
};

pub const MODERN_BOOST_ASSETS: BoostAssets = BoostAssets {
    scenes: &[
        "stage_/common/action/8\u{b2e8}\u{acc4}\u{bd80}\u{c2a4}\u{d130}\u{ac8c}\u{c774}\u{c9c0}.1s",
        "stage_/common/action/8\u{b2e8}\u{acc4}\u{bd80}\u{c2a4}\u{d130}\u{ac8c}\u{c774}\u{c9c0}_\u{c77c}\u{bc18}.1s",
        "stage_/common/action/8\u{b2e8}\u{acc4}\u{bd80}\u{c2a4}\u{d130}\u{ac8c}\u{c774}\u{c9c0}_\u{d300}.1s",
    ],
    texture_roots: &["stage_/common/action", "stage_/common"],
    charge_nodes: &["2_Geom", "3_Geom"],
    hidden_charge_nodes: &["5", "6", "7", "8"],
};

pub fn classic_widget_duration_ms(authored_ms: f64) -> u32 {
    authored_ms.max(1.0).round() as u32
}

pub struct SceneCamera {
    pub node: usize,
    pub projection_mode: u64,
    pub fov: f64,
    pub near: f64,
    pub far: f64,
}

impl SceneCamera {
    fn port_config(&self) -> Value {
        json!({
            "node": self.node,
            "mode": self.projection_mode,
            "fov": self.fov,
            "near": self.near,
            "far": self.far,
        })
    }
}

pub const HT_WIDGET_DURATION_MS: u32 = 1000;

#[derive(Clone, Copy)]
pub enum SceneConfig<'a> {
    Action {
        view: u32,
        camera: &'a SceneCamera,
    },
    Minimap {
        views: [u32; 2],
        nodes: [usize; 3],
        ghost_count: usize,
        projection: [f64; 5],
    },
    ClassicBoost {
        views: &'a [u32],
        cameras: &'a [SceneCamera],
        widget: u32,
        charge: usize,
        pose: &'a [f64],
    },
    ModernBoost {
        views: &'a [u32],
        cameras: &'a [SceneCamera],
        widgets: [u32; 2],
        marker: usize,
        fill: usize,
    },
}

impl SceneConfig<'_> {
    pub fn port_config(self) -> Value {
        match self {
            Self::Action { view, camera } => json!({
                "kind": "action",
                "views": [view],
                "cameras": [camera.port_config()],
            }),
            Self::Minimap {
                views,
                nodes: [map, marker, other],
                ghost_count,
                projection,
            } => json!({
                "kind": "minimap",
                "views": views,
                "cameras": [],
                "marker": marker,
                "other": other,
                "participants": 1 + ghost_count,
                "mapNode": map,
                "rawScale": true,
                "projection": projection,
            }),
            Self::ClassicBoost {
                views,
                cameras,
                widget,
                charge,
                pose,
            } => json!({
                "kind": "boost",
                "views": views,
                "cameras": cameras.iter().map(SceneCamera::port_config).collect::<Vec<_>>(),
                "widget": widget,
                "charge": charge,
                "pose": pose,
                "hide": false,
                "gauge": "main",
            }),
            Self::ModernBoost {
                views,
                cameras,
                widgets,
                marker,
                fill,
            } => json!({
                "kind": "ht-boost",
                "views": views,
                "cameras": cameras.iter().map(SceneCamera::port_config).collect::<Vec<_>>(),
                "ht": {
                    "widgets": widgets,
                    "durations": [HT_WIDGET_DURATION_MS, HT_WIDGET_DURATION_MS],
                    "charges": [{"marker": marker, "fill": fill}],
                },
            }),
        }
    }
}

#[derive(Clone, Copy)]
pub struct MarkerPose {
    pub position: [f64; 3],
    pub right: [f64; 3],
    pub forward: [f64; 3],
    pub up: [f64; 3],
}

pub struct MinimapFrame<'a> {
    pub group: u32,
    pub ghosts: &'a [(u32, Option<u32>)],
    pub tint: Option<u32>,
    pub local: MarkerPose,
}

pub enum SceneUpdate {
    Markers {
        group: u32,
        handles: Vec<u32>,
        payload: Vec<f64>,
    },
    Command {
        group: u32,
        operation: u32,
        time_ms: f64,
    },
}

pub fn scene_updates(
    boost: Option<u32>,
    gauge_full: bool,
    minimap: Option<MinimapFrame<'_>>,
    time_ms: f64,
) -> Vec<SceneUpdate> {
    let time_ms = time_ms.max(0.0);
    let mut updates = Vec::new();
    let command = |group, operation| SceneUpdate::Command {
        group,
        operation,
        time_ms,
    };
    if let Some(group) = boost {
        if gauge_full {
            updates.push(command(group, 2));
        }
        updates.push(command(group, 4));
    }
    if let Some(MinimapFrame {
        group,
        ghosts,
        tint,
        local,
    }) = minimap
    {
        let mut handles = vec![0];
        let mut payload = minimap_tint_words(tint).to_vec();
        for &(handle, tint) in ghosts {
            handles.push(handle);
            payload.extend(minimap_tint_words(tint.or(Some(0x9fd8ff))));
        }
        let pose = [local.position, local.right, local.forward, local.up];
        if pose.iter().flatten().all(|v| v.is_finite())
            && local.forward.iter().map(|v| v * v).sum::<f64>() > 1e-6
        {
            payload.extend(pose.into_iter().flatten());
        }
        updates.push(SceneUpdate::Markers {
            group,
            handles,
            payload,
        });
        updates.push(command(group, 0));
    }
    updates
}

/// Use the selected paint's rank color when equipped, otherwise the actor's
/// default rank color. With neither value, keep the authored marker material.
pub fn minimap_marker_tint(selected_rank: Option<u32>, factory_rank: Option<u32>) -> Option<u32> {
    selected_rank.or(factory_rank).map(|value| value & 0x00ff_ffff)
}

pub fn minimap_tint_words(tint: Option<u32>) -> [f64; 2] {
    [f64::from(tint.is_some()), f64::from(tint.unwrap_or(0x00ff_ffff) & 0x00ff_ffff)]
}

pub fn minimap_rect(layout: &DisplayLayout, bounds: [f64; 4]) -> Result<[f64; 4], String> {
    let [x, y, width, height] = bounds;
    let rect = Rect::new(x, y, width, height);
    let [offset] = crate::display::adaptive_offsets(&[(rect, Some("minimap"))], layout)?
        .try_into()
        .map_err(|_| "Invalid minimap projection")?;
    Ok(layout.project_rect(rect, offset))
}

pub fn boost_rect(layout: &DisplayLayout) -> [f64; 4] {
    let [width, height] = layout.ui_logical;
    layout.project_rect(
        Rect::new(0., 0., width, height),
        (layout.canvas_width - width) / 2.,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::emit_commands;

    #[test]
    fn minimap_uses_selected_or_factory_rank_color() {
        let (selected_base, selected_rank) = (0xff12_3456, 0xff44_5566);
        let (factory_base, factory_rank) = (0xffab_cdef, 0xff77_8899);
        let tint = minimap_marker_tint(Some(selected_rank), Some(factory_rank));
        assert_eq!(tint, Some(0x44_5566));
        let tint = minimap_marker_tint(None, Some(factory_rank));
        assert_eq!(tint, Some(0x77_8899));
        assert_ne!(tint, Some(selected_base & 0x00ff_ffff));
        assert_ne!(tint, Some(factory_base & 0x00ff_ffff));
        assert_eq!(minimap_marker_tint(None, None), None);
        assert_eq!(minimap_tint_words(None), [0., f64::from(0xff_ffff)]);
        assert_eq!(minimap_tint_words(Some(0xff00_0000)), [1., 0.]);
    }

    #[test]
    fn boost_viewport_uses_native_ui_transform_for_both_authored_canvases() {
        for logical in [[800., 600.], [1024., 768.]] {
            for (physical, scale, expected) in [
                ([800, 600], 1., [0, 0, 800, 600]),
                ([1280, 720], 1., [160, 0, 960, 720]),
                ([2520, 1080], 1.5, [540, 0, 1440, 1080]),
                ([1000, 625], 1.25, [83, 0, 833, 625]),
                ([600, 800], 1.25, [0, 175, 600, 450]),
            ] {
                let layout = DisplayLayout::from_metrics(physical, scale, logical, true);
                let mut rows = Vec::new();
                emit_commands(2, &layout, None, Some(3), None, &mut rows);
                assert_eq!(&rows[3..7], expected.as_slice());
            }
        }
    }

    #[test]
    fn boost_pulse_precedes_update_and_markers_carry_independent_tints() {
        let updates = scene_updates(
            Some(3),
            true,
            Some(MinimapFrame {
                group: 4,
                ghosts: &[(27, None), (28, Some(0xff83_44a1))],
                tint: Some(0xff12_3456),
                local: MarkerPose {
                    position: [1., 2., 3.],
                    right: [1., 0., 0.],
                    forward: [0., 0., 1.],
                    up: [0., 1., 0.],
                },
            }),
            25.,
        );
        assert!(matches!(
            updates[0],
            SceneUpdate::Command {
                group: 3,
                operation: 2,
                time_ms: 25.
            }
        ));
        assert!(matches!(
            updates[1],
            SceneUpdate::Command {
                group: 3,
                operation: 4,
                ..
            }
        ));
        let SceneUpdate::Markers {
            handles, payload, ..
        } = &updates[2]
        else {
            panic!("missing markers")
        };
        assert_eq!(handles, &[0, 27, 28]);
        assert_eq!(
            &payload[..9],
            &[
                1.,
                f64::from(0x12_3456u32),
                1.,
                f64::from(0x9fd8ffu32),
                1.,
                f64::from(0x83_44a1u32),
                1.,
                2.,
                3.
            ]
        );
        assert!(matches!(
            updates[3],
            SceneUpdate::Command {
                group: 4,
                operation: 0,
                ..
            }
        ));
    }
}
