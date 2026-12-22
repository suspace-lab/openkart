//! Both art-backed and procedural HUDs extend the same resident frame plan.
//! The surface owns pass ordering, depth, AA, bars and the single submission.
use super::*;
use openkart_race_engine::race_frame_presentation::NormalRaceFrame;

pub(crate) struct RaceSurface {
    pub session: u32,
    pub race: u32,
    pub view: u32,
    pub target: u32,
    pub size: [u32; 2],
    pub video: VideoSettings,
    pub clear_color: [f32; 4],
    pub flags: u32,
}
impl RaceSurface {
    pub fn plan(
        &self,
        renderer: &mut BevyRenderer,
        obs: &FrameObservation,
        overlays: FrameCapabilities,
        (new_record, best_ms): (bool, Option<u32>),
    ) -> Result<NormalRaceFrame, RuntimeError> {
        let mut frame = renderer.normal_race_frame(
            self.session,
            self.race,
            self.view,
            obs.time_ms as u32,
            self.size[1],
            FrameCapabilities {
                surface_ready: true,
                // The desktop Port target supports the D16-to-D32 resolve
                // and draws the outlines with the resident world.
                depth_resolve: true,
                fxaa: true,
                smaa: true,
                hud_depth: true,
                ..overlays
            },
            FrameSettings {
                boost_blur: self.video.boost_blur,
                antialiasing: self.video.antialiasing,
                hud_screen_visible: true,
                ..Default::default()
            },
        )?;
        if let Some(finish) = &mut frame.hud.finish {
            apply_settlement(finish, new_record, best_ms);
        }
        Ok(frame)
    }
    /// All mounted scenes follow the same camera, accepted simulation
    /// timestamp and AA policy, including when the item HUD needs matrices.
    pub fn prepare(
        &self,
        renderer: &mut BevyRenderer,
        frame: &NormalRaceFrame,
        obs: &FrameObservation,
        time_ms: f64,
        far: f64,
        aim: bool,
    ) -> Result<Option<([f64; 16], [f64; 16])>, RuntimeError> {
        let viewport = [
            self.size[0].into(),
            self.size[1].into(),
            far,
            f64::from(self.video.z7_head_effect),
            f64::from(Self::outline_aa(frame)),
            f64::from(self.video.adaptive_fov),
        ];
        let clock = time_ms.max(0.) as u32;
        if aim && frame.hud.screen_visible && !frame.hud.pause_menu_visible && !obs.finished {
            return renderer
                .map_native_item_prepare(self.view, clock, obs.time_ms as u32, &viewport)
                .map(Some);
        }
        renderer.map_native_view_prepare_with_simulation_time(
            self.view,
            clock,
            obs.time_ms as u32,
            &viewport,
        )?;
        Ok(None)
    }
    pub fn outline_aa(frame: &NormalRaceFrame) -> bool {
        frame
            .passes
            .iter()
            .any(|pass| matches!(pass, FramePass::Antialiasing { .. }))
    }
    pub fn submit(
        &self,
        renderer: &mut BevyRenderer,
        frame: &NormalRaceFrame,
        time_ms: f64,
        white_image: Option<u32>,
        mut overlay: impl FnMut(
            &mut BevyRenderer,
            FramePass,
            &mut Vec<u32>,
            &mut Vec<f32>,
            &mut Vec<u8>,
            &mut Vec<u8>,
        ) -> Result<(), RuntimeError>,
    ) -> Result<Vec<u32>, RuntimeError> {
        let mut commands: Vec<u32> = Vec::with_capacity(40 * 8);
        let mut floats: Vec<f32> = self.clear_color.to_vec();
        let mut bytes = vec![0; 256];
        let mut semantics = Vec::new();
        for &pass in &frame.passes {
            if let Some(row) = pass.port_row(self.target, self.view, self.size) {
                commands.extend_from_slice(&row);
                continue;
            }
            match pass {
                FramePass::WarpBars { height } | FramePass::FinishBars { height } => {
                    let white_image = white_image.ok_or("Missing desktop letterbox image")?;
                    append_warp_bars(
                        self.target,
                        white_image,
                        self.size,
                        height,
                        &mut commands,
                        &mut bytes,
                    )?;
                }
                _ => {
                    overlay(
                        renderer,
                        pass,
                        &mut commands,
                        &mut floats,
                        &mut bytes,
                        &mut semantics,
                    )?;
                    if pass == FramePass::Present {
                        renderer.port_frame(
                            time_ms.max(0.),
                            &commands,
                            &floats,
                            &bytes,
                            self.target,
                            &semantics,
                            self.flags,
                        )?;
                    }
                }
            }
        }
        Ok(commands)
    }
}
