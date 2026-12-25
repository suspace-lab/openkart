//! Both art-backed and procedural HUDs extend the same resident frame plan.
//! The surface owns pass ordering, depth, AA, bars and the single submission.
use super::*;
use openkart_race_engine::race_frame_presentation::NormalRaceFrame;

#[derive(Clone, Copy)]
pub(crate) struct RaceSurface {
    pub session: u32,
    pub race: u32,
    pub view: u32,
    pub target: u32,
    pub size: [u32; 2],
    pub video: VideoSettings,
    pub clear_color: [f32; 4],
    pub flags: u32,
    pub crt: Option<u32>,
}
impl RaceSurface {
    pub fn plan(
        &self,
        renderer: &mut BevyRenderer,
        obs: &FrameObservation,
        overlays: FrameCapabilities,
        story_failure_age_ms: Option<u32>,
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
                story_failure_age_ms,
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
        overlay: impl FnMut(
            &mut BevyRenderer,
            FramePass,
            &mut Vec<u32>,
            &mut Vec<f32>,
            &mut Vec<u8>,
            &mut Vec<u8>,
        ) -> Result<(), RuntimeError>,
    ) -> Result<Vec<u32>, RuntimeError> {
        self.submit_to(renderer, frame, time_ms, white_image, self, overlay)
    }
    fn submit_to(
        &self,
        renderer: &mut BevyRenderer,
        frame: &NormalRaceFrame,
        time_ms: f64,
        white_image: Option<u32>,
        present: &Self,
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
                        if let Some(image) = present.crt {
                            append_crt(present, image, &mut commands, &mut bytes)?;
                        }
                        renderer.port_frame(
                            time_ms.max(0.),
                            &commands,
                            &floats,
                            &bytes,
                            present.target,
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

/// One live world, one render-only projection, two depth targets. The race
/// and its assets stay owned by the parent view across redraws and resizes.
pub(crate) struct SplitScreen {
    view: u32,
    camera: openkart_race_engine::DriverCamera,
    targets: [u32; 2],
    size: [u32; 2],
}

impl SplitScreen {
    pub fn new(
        g: &mut BevyRenderer,
        session: u32,
        size: [u32; 2],
        allocated: &mut impl FnMut() -> Result<(), RuntimeError>,
    ) -> Result<Self, RuntimeError> {
        let view = g.create_view()?;
        let result = (|| {
            allocated()?;
            g.map_create(view, session, false)?;
            allocated()?;
            let targets = Self::allocate(g, size, allocated)?;
            Ok(Self {
                view,
                camera: Default::default(),
                targets,
                size,
            })
        })();
        if result.is_err() {
            let _ = g.remove_view(view);
        }
        result
    }

    fn pane([w, h]: [u32; 2], slot: usize) -> [u32; 2] {
        [(if slot == 0 { w / 2 } else { w - w / 2 }).max(1), h]
    }

    fn allocate(
        g: &mut BevyRenderer,
        size: [u32; 2],
        allocated: &mut impl FnMut() -> Result<(), RuntimeError>,
    ) -> Result<[u32; 2], RuntimeError> {
        let mut images = [None; 2];
        for slot in 0..2 {
            let [w, h] = Self::pane(size, slot);
            let result = g
                .port_image(w, h, &[1001, 1001, 1006, 1006], &[], true)
                .and_then(|image| {
                    images[slot] = Some(image);
                    allocated()
                });
            if let Err(e) = result {
                for id in images.into_iter().flatten() {
                    let _ = g.port_remove(2, id);
                }
                return Err(e);
            }
        }
        Ok(images.map(Option::unwrap))
    }

    #[cfg(test)]
    pub(crate) fn targets(&self) -> [u32; 2] {
        self.targets
    }

    pub fn reset(&mut self) {
        self.camera = Default::default();
    }

    pub fn dispose(&self, g: &mut BevyRenderer) {
        let _ = g.remove_view(self.view);
        for image in self.targets {
            let _ = g.port_remove(2, image);
        }
    }

    pub(crate) fn draw_pair(
        &mut self,
        g: &mut BevyRenderer,
        surface: &RaceSurface,
        frame: &NormalRaceFrame,
        obs: &FrameObservation,
        peer: &crate::RolloutFrame,
        time: f64,
        far: f64,
        instruments: &crate::desktop::hud::Hud,
        laps: u32,
        standing: &crate::desktop::hud::Standing,
        local: &[crate::RolloutFrame],
    ) -> Result<(), RuntimeError> {
        use crate::desktop::hud;
        let mut second = FrameObservation::default();
        second.project(peer, obs.revision.simulation, peer.phase == 4);
        let peer_hud =
            openkart_race_engine::race_frame_presentation::NormalRaceFrame::driver_hud(peer)?;
        let shared = frame.hud.pause_menu_visible || matches!(standing, hud::Standing::Local(_));
        self.draw(
            g,
            surface,
            frame,
            obs,
            peer,
            time,
            far,
            |slot, pane, commands, bytes| {
                if shared != slot.is_none() {
                    return Ok(());
                }
                let (driver, hud) = if slot == Some(1) {
                    (&second, peer_hud)
                } else {
                    (obs, frame.hud)
                };
                instruments.draw(
                    pane.size,
                    pane.target,
                    driver,
                    hud,
                    laps,
                    standing,
                    local,
                    slot,
                    commands,
                    bytes,
                )
            },
        )?;
        Ok(())
    }
    fn draw(
        &mut self,
        g: &mut BevyRenderer,
        dest: &RaceSurface,
        frame: &NormalRaceFrame,
        obs: &FrameObservation,
        peer: &crate::RolloutFrame,
        time: f64,
        far: f64,
        mut hud: impl FnMut(
            Option<usize>,
            &RaceSurface,
            &mut Vec<u32>,
            &mut Vec<u8>,
        ) -> Result<(), RuntimeError>,
    ) -> Result<(), RuntimeError> {
        if self.size != dest.size {
            let next = Self::allocate(g, dest.size, &mut || Ok(()))?;
            for old in std::mem::replace(&mut self.targets, next) {
                let _ = g.port_remove(2, old);
            }
            self.size = dest.size;
        }
        let panes = [0, 1].map(|slot| RaceSurface {
            view: [dest.view, self.view][slot],
            target: self.targets[slot],
            size: Self::pane(self.size, slot),
            ..*dest
        });
        panes[0].prepare(g, frame, obs, time, far, false)?;
        self.camera.project(
            g,
            self.view,
            dest.view,
            peer,
            time.max(0.) as u32,
            panes[1].size,
            far,
            dest.video.adaptive_fov,
        )?;
        // The Port admits one base world per submission. As with the
        // rear-view projection, flag 2 orders the child before the sole
        // window presentation. Neither submission advances the race.
        let child = RaceSurface {
            flags: 2,
            crt: None,
            ..panes[1]
        };
        child.submit(g, frame, time, None, |_, pass, commands, _, bytes, _| {
            if matches!(pass, FramePass::NativeUi { .. }) {
                hud(Some(1), &child, commands, bytes)?;
            }
            Ok(())
        })?;
        panes[0].submit_to(
            g,
            frame,
            time,
            None,
            dest,
            |_, pass, commands, _, bytes, _| {
                match pass {
                    FramePass::NativeUi { .. } => hud(Some(0), &panes[0], commands, bytes)?,
                    FramePass::Present => {
                        for (slot, pane) in panes.iter().enumerate() {
                            let mut copy = [0; 40];
                            let [w, h] = pane.size;
                            let x = if slot == 0 { 0 } else { self.size[0] / 2 };
                            copy[..9].copy_from_slice(&[
                                2,
                                pane.target,
                                dest.target,
                                0,
                                0,
                                w,
                                h,
                                x,
                                0,
                            ]);
                            commands.extend(copy);
                        }
                        hud(None, dest, commands, bytes)?;
                    }
                    _ => {}
                }
                Ok(())
            },
        )?;
        Ok(())
    }
}

pub(crate) fn crt(
    renderer: &mut BevyRenderer,
    video: VideoSettings,
    [width, height]: [u32; 2],
    cache: &mut Option<u32>,
) -> Result<Option<u32>, RuntimeError> {
    use openkart_race_hud::display_filter::DisplayFilter;
    if !matches!(
        video.display_filter,
        DisplayFilter::Crt | DisplayFilter::CrtHeavy
    ) {
        return Ok(None);
    }
    if cache.is_none() {
        let pixels = crt_overlay_pixels(video.display_filter, width as usize, height as usize);
        *cache =
            Some(renderer.port_image(width, height, &[1001, 1001, 1003, 1003], &pixels, false)?);
    }
    Ok(*cache)
}
fn append_crt(
    present: &RaceSurface,
    image: u32,
    commands: &mut Vec<u32>,
    bytes: &mut Vec<u8>,
) -> Result<(), RuntimeError> {
    let [width, height] = present.size;
    let quad = openkart_native_ui::quads::encode(
        [0., 0., f64::from(width), f64::from(height)],
        [1., 0., 0., 1., 0., 0.],
        [0., 0., 1., 1.],
        [1., 1., 1., 1.],
        [0., 0., f64::from(width), f64::from(height)],
    )
    .ok_or_else(|| RuntimeError::from("Invalid CRT overlay geometry"))?;
    let mut row = [0; 40];
    row[..5].copy_from_slice(&[12, present.target, image, 1, bytes.len() as u32]);
    row[9] = 1; // Multiply the already composited scene and HUD by the CRT mask.
    commands.extend_from_slice(&row);
    bytes.extend_from_slice(&quad);
    Ok(())
}
