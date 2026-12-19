//! Classic and Revolution RankList RiderPanel presentation.
use crate::{DisplayLayout, Rect};
use serde::{Deserialize, Serialize};

pub const SIZE: f64 = 67.;
pub const EQUIPMENT_SLOTS: [&str; 2] = ["goggle", "uniform"];
// P872 CN RankList 0x4e22bc places the local row at 24, then
// 0x9e1108 moves the panel -20. The dimensions come from 0x4e1f3f.
const CN_ROW_INSET: f64 = 24. - 20.;

pub fn bounds(list: [f64; 4], layout: &DisplayLayout) -> [f64; 4] {
    bounds_with_offset(list, layout, 0.)
}

pub fn bounds_with_offset(
    list: [f64; 4],
    layout: &DisplayLayout,
    horizontal_offset: f64,
) -> [f64; 4] {
    layout.project_rect(
        Rect::new(list[0] + CN_ROW_INSET, list[1], SIZE, SIZE),
        horizontal_offset,
    )
}

pub(crate) fn valid_rect(rect: [f64; 4]) -> bool {
    rect.iter().all(|n| n.is_finite()) && rect[2] > 0. && rect[3] > 0.
}

pub fn visible(screen_visible: bool, local_row_visible: bool) -> bool {
    screen_visible && local_row_visible
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct FrameStamp {
    pub generation: u32,
    pub time_ms: f64,
    pub antialiasing: bool,
}

impl FrameStamp {
    /// Use the native rider's integer sample time. A one-millisecond overlap
    /// after interpolation can occur when the effective pause time takes over.
    pub fn sampled(mut self, previous: Option<Self>) -> Self {
        self.time_ms = self.time_ms.trunc();
        if let Some(old) = previous.filter(|old| {
            old.generation == self.generation && old.time_ms - self.time_ms == 1.
        }) {
            self.time_ms = old.time_ms;
        }
        self
    }

    pub fn update_from(self, previous: Option<Self>) -> (bool, bool) {
        let reset = previous
            .is_some_and(|old| old.generation != self.generation || self.time_ms < old.time_ms);
        (reset, previous != Some(self))
    }
}

/// GL camera packet shared with the WASM portrait renderer.
pub fn camera() -> [f64; 53] {
    let eye = f64::from(1.2_f32);
    let z = 4.5_f64;
    let dy = eye - f64::from(0.7_f32);
    let length = dy.hypot(z);
    let (s, c) = (dy / length, z / length);
    let near = 0.5;
    let far = 100.;
    let tan = (f64::from((75. / 4.5) as f32).to_radians() / 2.).tan();
    let mut packet = [0.; 53];
    packet[0] = 1. / tan;
    packet[5] = 1. / tan;
    packet[10] = -(far + near) / (far - near);
    packet[11] = -1.;
    packet[14] = -2. * far * near / (far - near);
    packet[16..32].copy_from_slice(&[
        1.,
        0.,
        0.,
        0.,
        0.,
        c,
        s,
        0.,
        0.,
        -s,
        c,
        0.,
        0.,
        -c * eye + s * z,
        -s * eye - c * z,
        1.,
    ]);
    packet[32..48].copy_from_slice(&[1., 0., 0., 0., 0., c, -s, 0., 0., s, c, 0., 0., eye, z, 1.]);
    packet[48..52].copy_from_slice(&[f64::from(tan as f32), 1., near, far]);
    packet
}

pub fn motion(driving: Option<&[f64; 12]>) -> [f64; 64] {
    let mut motion = [0.; 64];
    if let Some(driving) = driving {
        motion[..12].copy_from_slice(driving);
    } else {
        motion[11] = -1.;
    }
    motion
}

/// Frame planning endpoint for hosts using the renderer parameter ABI.
pub fn parameter(input: &str) -> Result<String, String> {
    use serde_json::json;
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Frame {
        rank_list: Option<[f64; 4]>,
        portrait_rect: Option<[f64; 4]>,
        projection: Option<Projection>,
        logical_size: [f64; 2],
        physical_size: [u32; 2],
        adaptive: bool,
        screen_visible: bool,
        local_row_visible: bool,
        driving_motion: Option<[f64; 12]>,
        stamp: FrameStamp,
        previous: Option<FrameStamp>,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Projection {
        origin: [f64; 2],
        ratio: f64,
    }
    let frame: Frame = serde_json::from_str(input).map_err(|err| err.to_string())?;
    if !frame.driving_motion.iter().flatten().all(|n| n.is_finite())
        || frame
            .rank_list
            .is_some_and(|rect| !rect.iter().all(|n| n.is_finite()))
        || frame.portrait_rect.is_some_and(|rect| !valid_rect(rect))
        || frame.rank_list.is_some() == frame.portrait_rect.is_some()
        || frame.projection.as_ref().is_some_and(|p| {
            frame.portrait_rect.is_none()
                || !p.ratio.is_finite()
                || p.ratio <= 0.
                || !p.origin.iter().all(|n| n.is_finite())
        })
        || !frame.logical_size.iter().all(|n| n.is_finite() && *n > 0.)
        || frame.physical_size.contains(&0)
        || frame.stamp.time_ms < 0.
        || frame.previous.is_some_and(|stamp| stamp.time_ms < 0.)
    {
        return Err("Invalid classic race portrait frame".into());
    }
    let layout =
        DisplayLayout::from_metrics(frame.physical_size, 1., frame.logical_size, frame.adaptive);
    let rect = if let Some([x, y, width, height]) = frame.portrait_rect {
        if let Some(projection) = frame.projection {
            let [left, top] = projection.origin;
            let ratio = projection.ratio;
            [
                left + x * ratio,
                top + y * ratio,
                width * ratio,
                height * ratio,
            ]
        } else {
            layout.project_rect(Rect::new(x, y, width, height), 0.)
        }
    } else {
        bounds(
            frame.rank_list.expect("validated classic rank list"),
            &layout,
        )
    };
    if !rect.iter().all(|n| n.is_finite()) {
        return Err("Invalid classic race portrait projection".into());
    }
    let show = visible(frame.screen_visible, frame.local_row_visible);
    let stamp = frame.stamp.sampled(frame.previous);
    let (reset, prepare) = stamp.update_from(frame.previous);
    Ok(json!({
        "visible": show,
        "rect": rect,
        "camera": camera().as_slice(),
        "motion": motion(frame.driving_motion.as_ref()).as_slice(),
        "equipmentSlots": EQUIPMENT_SLOTS,
        "reset": show && reset,
        "prepare": show && prepare,
        "stamp": stamp,
    })
    .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rank_list_projection_matches_p872_adaptive_and_letterboxed_frames() {
        let list = [30., 135., 200., 500.];
        let native = DisplayLayout::from_metrics([1200, 900], 2., [800., 600.], true);
        let web = DisplayLayout::from_metrics([800, 450], 1., [800., 600.], false);
        let wide = DisplayLayout::from_metrics([800, 450], 1., [800., 600.], true);
        assert_eq!(bounds(list, &native), [51., 202.5, 100.5, 100.5]);
        assert_eq!(bounds(list, &web), [125.5, 101.25, 50.25, 50.25]);
        assert_eq!(bounds(list, &wide), [25.5, 101.25, 50.25, 50.25]);
        assert!(visible(true, true));
        assert!(!visible(true, false));
        assert!(!visible(false, true));
    }

    #[test]
    fn widescreen_group_offset_moves_the_local_portrait_with_its_rank_list() {
        let list = [30., 135., 200., 500.];
        let layout = DisplayLayout::from_metrics([1600, 900], 1., [1024., 768.], true);
        let base = bounds(list, &layout);
        let shifted = bounds_with_offset(list, &layout, 20.);
        assert_eq!(shifted[0], base[0] + 20. * layout.ratio);
        assert_eq!(shifted[1..], base[1..]);
    }

    #[test]
    fn authored_revolution_rect_and_explicit_viewport_keep_camera_and_equipment() {
        let mut input = serde_json::json!({
            "portraitRect": [36., 181., 58., 58.],
            "logicalSize": [1024., 768.], "physicalSize": [1600, 900],
            "adaptive": false, "localRowVisible": true, "screenVisible": true,
            "stamp": {"generation":0, "timeMs":100., "antialiasing":false},
        });
        let plan = |input: &serde_json::Value| {
            serde_json::from_str::<serde_json::Value>(&parameter(&input.to_string()).unwrap())
                .unwrap()
        };
        let letterbox = plan(&input);
        assert_eq!(
            letterbox["rect"],
            serde_json::json!([
                200. + 36. * 75. / 64.,
                181. * 75. / 64.,
                58. * 75. / 64.,
                58. * 75. / 64.
            ])
        );
        assert_eq!(letterbox["camera"], serde_json::json!(camera().as_slice()));
        assert_eq!(
            letterbox["equipmentSlots"],
            serde_json::json!(EQUIPMENT_SLOTS)
        );
        input["projection"] = serde_json::json!({"origin":[40.,20.],"ratio":1.25});
        assert_eq!(
            plan(&input)["rect"],
            serde_json::json!([85., 246.25, 72.5, 72.5])
        );
        input["localRowVisible"] = false.into();
        let hidden = plan(&input);
        assert_eq!(hidden["visible"], false);
        assert_eq!(hidden["prepare"], false);
        input["portraitRect"] = serde_json::json!([36., 181., 0., 58.]);
        assert!(parameter(&input.to_string()).is_err());
    }

    #[test]
    fn portrait_keeps_the_local_pose_and_only_restarts_for_a_new_clock() {
        let first = FrameStamp {
            generation: 0,
            time_ms: 123.,
            antialiasing: false,
        };
        assert_eq!(first.update_from(None), (false, true));
        assert_eq!(first.update_from(Some(first)), (false, false));
        assert_eq!(
            FrameStamp {
                antialiasing: true,
                ..first
            }
            .update_from(Some(first)),
            (false, true)
        );
        assert_eq!(
            FrameStamp {
                time_ms: 0.,
                ..first
            }
            .update_from(Some(first)),
            (true, true)
        );
        assert_eq!(
            FrameStamp {
                generation: 1,
                ..first
            }
            .update_from(Some(first)),
            (true, true)
        );

        let driving = [1., -1., 1., 2., 0., 1., 0., 0., 30., 0., 1., 14.];
        let packet = motion(Some(&driving));
        assert_eq!(&packet[..12], &driving);
        assert!(packet[12..].iter().all(|&value| value == 0.));
        assert_eq!(motion(None)[11], -1.);
    }

    #[test]
    fn portrait_pause_overlap_keeps_the_pose_but_retry_has_its_own_clock() {
        let previous = FrameStamp {
            generation: 0,
            time_ms: 501.,
            antialiasing: false,
        };
        let paused = FrameStamp {
            time_ms: 500.9,
            ..previous
        };
        assert_eq!(paused.sampled(Some(previous)), previous);
        assert_eq!(
            paused.sampled(Some(previous)).update_from(Some(previous)),
            (false, false)
        );

        let retry = FrameStamp {
            generation: 1,
            ..paused
        }
        .sampled(Some(previous));
        assert_eq!(retry.time_ms, 500.);
        assert_eq!(retry.update_from(Some(previous)), (true, true));
    }
}
