use super::*;
use crate::{desktop::notice, host::ghost::GhostSample};

const SAMPLER: [u32; 4] = [1001, 1001, 1006, 1006];

pub(crate) struct Panel {
    font: ab_glyph::FontVec,
    white: u32,
    label: Option<(String, u32, [u32; 2])>,
    fraction: f64,
    point: [f64; 3],
}

impl Panel {
    pub(super) fn new(gpu: &mut BevyRenderer) -> Result<Self, String> {
        Ok(Self {
            font: notice::system_font().map_err(|e| e.to_string())?,
            white: gpu
                .port_image(1, 1, &SAMPLER, &[255; 4], false)
                .map_err(|e| e.to_string())?,
            label: None,
            fraction: 0.,
            point: [0.; 3],
        })
    }

    pub(super) fn update(
        &mut self,
        gpu: &mut BevyRenderer,
        c: &Clock,
        sample: &GhostSample,
        drag: Option<f64>,
    ) -> Result<(), String> {
        let [x, y, z] = sample.position;
        self.point = [x, z, -y];
        self.fraction = drag.unwrap_or(c.position / c.duration.max(1.));
        let status = if c.paused { "PAUSED" } else { "PLAY" };
        let label = format!(
            "{}   {:.1} / {:.1} s     {:.2}x     Rider {} / {}     {:.0} km/h",
            status,
            self.fraction * c.duration / 1000.,
            c.duration / 1000.,
            c.rate,
            c.rider + 1,
            c.samplers.len(),
            sample.speed_kmh
        );
        if self.label.as_ref().is_none_or(|(s, ..)| *s != label) {
            let (size, rgba) = notice::line(&self.font, &label, 26.);
            let image = gpu
                .port_image(size[0], size[1], &SAMPLER, &rgba, false)
                .map_err(|e| e.to_string())?;
            if let Some((_, id, _)) = self.label.replace((label, image, size)) {
                gpu.port_remove(2, id).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    pub(crate) fn draw(
        &self,
        target: u32,
        camera: Option<&[f64; 53]>,
        size: [u32; 2],
        commands: &mut Vec<u32>,
        bytes: &mut Vec<u8>,
    ) -> Result<(), String> {
        let [w, h] = size.map(f64::from);
        let mut quad = |image, rect, color| {
            if let Some(encoded) = openkart_native_ui::quads::encode(
                rect,
                [1., 0., 0., 1., 0., 0.],
                [0., 0., 1., 1.],
                color,
                [0., 0., w, h],
            ) {
                let mut row = [0; 40];
                row[..5].copy_from_slice(&[12, target, image, 1, bytes.len() as u32]);
                commands.extend(row);
                bytes.extend(encoded);
            }
        };
        let cyan = [0.12, 0.9, 1., 1.];
        if let Some(camera) = camera {
            let axis = |i: usize| {
                camera[16 + i] * self.point[0]
                    + camera[20 + i] * self.point[1]
                    + camera[24 + i] * self.point[2]
                    + camera[28 + i]
            };
            let x = w * 0.5 * (1. - camera[0] * axis(0) / axis(2));
            let y = h * 0.5 * (1. + camera[5] * axis(1) / axis(2));
            quad(
                self.white,
                [x - 8., y - 8., 16., 16.],
                [0.02, 0.04, 0.08, 1.],
            );
            quad(self.white, [x - 5., y - 5., 10., 10.], cyan);
        }
        quad(self.white, [0., h - 54., w, 54.], [0.01, 0.03, 0.06, 0.95]);
        quad(self.white, [0., h - 12., w, 6.], [0.2, 0.24, 0.3, 1.]);
        quad(self.white, [0., h - 12., self.fraction * w, 6.], cyan);
        quad(
            self.white,
            [self.fraction * w - 3., h - 17., 6., 16.],
            [1.; 4],
        );
        if let Some((_, image, [tw, th])) = self.label {
            let scale = (w * 0.95 / tw as f64).min(1.);
            quad(
                image,
                [w * 0.025, h - 49., tw as f64 * scale, th as f64 * scale],
                [1.; 4],
            );
        }
        Ok(())
    }
}
