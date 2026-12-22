//! Some item scenes cover the local player's screen. Their orthographic
//! camera is part of the effect and must never replace the race camera.
use super::*;
use crate::authored_panel_camera;

#[derive(Clone)]
pub(super) struct ItemCamera {
    node: u32,
    lens: [f64; 3],
    tangent: f64,
    pub(super) camera: ViewCamera,
}

impl ItemCamera {
    pub(super) fn read(
        nodes: &[crate::asset_core_scene::Node<'_>],
    ) -> Result<Option<Box<Self>>, &'static str> {
        let Some((node, camera)) = nodes
            .iter()
            .enumerate()
            .find(|(_, n)| n.source.class() == Some("ReCamera"))
        else {
            return Ok(None);
        };
        let lens = camera
            .source
            .camera()
            .orthographic_lens()
            .ok_or("Unsupported item camera")?;
        let tangent = crate::number_math::tan(authored_panel_camera::half_angle(lens[0]));
        Ok(Some(Box::new(Self {
            node: node as u32,
            lens,
            tangent,
            camera: ViewCamera {
                projection: ident(),
                view: ident(),
                world: ident(),
                frustum: [1., 1., lens[1], lens[2]],
                occlusion: 0.,
            },
        })))
    }

    pub(super) fn sample(
        &mut self,
        scenes: &mut preparation::Scenes<'_, '_, '_>,
        scene: u32,
        time: f64,
        [width, height]: [f64; 2],
    ) -> Result<&ViewCamera, &'static str> {
        let matrix = scenes.instance(scene, |s| s.sample(self.node, time))?;
        let [fov, near, far] = self.lens;
        let (view, projection) = authored_panel_camera::mirror(
            &matrix,
            &[1., fov, near, far, width, height],
            self.tangent,
        )?;
        self.camera = ViewCamera::decode(&crate::hud_scene::panel(view, projection))?;
        Ok(&self.camera)
    }
}

pub(super) fn overlay(draw: &mut Draw, material: &mut Material) {
    // All image planes of these authored overlays require a texture.
    // An absent optional background must not become an opaque white quad.
    if material.values[0] < 0. {
        draw.count = 0;
    }
    draw.transparent = true;
    draw.display_space_effect = true;
    draw.phase = u32::MAX;
    // The viewport layer is drawn after the course. It neither tests nor
    // writes course depth, and inherits no fog from the track.
    material.values[23] = 8.;
    material.values[24] = 0.;
    material.values[30] = 1.;
}

// Some water splashes store NaN in the Z component of every scale key.
// A non-finite axis poisons the complete child matrix. Use the two matching
// axes for those keys only and leave the shared source asset untouched.
pub(super) fn repair_item_scales(compiled: &mut openkart_race_core::scene::Compiled<'_>) {
    let (tracks, keys) = compiled.buffers.split_at_mut(13);
    let keys = &mut keys[0].1;
    for prs in tracks[12].1.chunks_exact(32) {
        if prs[13] < 0. {
            continue;
        }
        let first = prs[14] as usize * 5;
        let end = first + prs[15] as usize * 5;
        for key in keys[first..end].chunks_exact_mut(5) {
            // The packed channel stores time and four raw IEEE 754 words.
            if f32::from_bits(key[3] as u32).is_nan()
                && f32::from_bits(key[1] as u32).is_finite()
                && key[1] == key[2]
            {
                key[3] = key[1];
            }
        }
    }
}

/// Capture the actual GPU submissions for time-triggered race items.
/// Include the first drawn node basis to distinguish motion from translation.
pub(crate) fn evidence(
    model: &ModelRef<'_>,
    submitted: impl Fn(usize) -> u32,
) -> Vec<serde_json::Value> {
    let mut rows = Vec::new();
    for (source, resident) in model.instance.sources.iter().enumerate() {
        if !resident.visible
            || !matches!(
                resident.placement_started_at,
                Some(PlacementStart::Simulation(_))
            )
        {
            continue;
        }
        let mut indices = 0;
        let mut first = None;
        for (i, draw) in model.instance.draws.iter().enumerate() {
            if draw.source.scene() != Some(source) {
                continue;
            }
            let n = submitted(i);
            if n > 0 {
                indices += n;
                first.get_or_insert(i);
            }
        }
        rows.push(serde_json::json!({
            "scene": resident.scene,
            "indices": indices,
            "basis": first.map(|i| &model.view.draw_world[i][..3]),
            "position": first.map(|i| &model.view.draw_world[i][12..15]),
        }));
    }
    rows
}
