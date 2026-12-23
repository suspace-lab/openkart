use super::*;

const STRESS: [&str; 3] = [
    "stage_/common/stress_in.1s",
    "stage_/common/stress.1s",
    "stage_/common/stress_out.1s",
];
const CUT: [&str; 2] = [
    "stage_/common/cut/attack_cut.1s",
    "stage_/common/cut/right_cut.1s",
];

#[derive(Default)]
pub(super) struct Window {
    view: Option<u32>,
    image: Option<u32>,
    scratch: Option<u32>,
    panels: Vec<(&'static str, InsetPanel)>,
    camera: Option<InsetCamera>,
    started: Option<(u32, u64)>,
    last: Option<u32>,
    draw: Option<[u32; 40]>,
}

struct Frame<'a, 'b> {
    renderer: &'a mut BevyRenderer,
    client: &'a mut Client<'b>,
    parent: u32,
    session: u32,
    target: u32,
    time: f64,
    now: u32,
    size: [u32; 2],
    roster_bottom: u32,
    clear: [f32; 4],
}

const FLY: usize = 3;

#[derive(Default)]
pub(super) struct WarningPanel {
    views: [Option<u32>; 4],
    no_fly: bool,
    draw: Option<[u32; 40]>,
}

impl WarningPanel {
    pub(super) fn dispose(&mut self, renderer: &mut BevyRenderer) {
        for view in self.views.iter_mut().filter_map(Option::take) {
            let _ = renderer.remove_view(view);
        }
        self.draw = None;
    }

    fn prepare(
        &mut self,
        f: &mut Frame<'_, '_>,
        index: usize,
        age: u32,
    ) -> Result<(), RuntimeError> {
        let view = if let Some(view) = self.views[index] {
            view
        } else {
            let (path, roots) = if index == FLY {
                let path = "item/waterFly/alert.1s";
                if self.no_fly || f.client.find_exact(path).ok().flatten().is_none() {
                    self.no_fly = true;
                    return Ok(());
                }
                // Some clients keep the warning texture beside the scene,
                // others share it with the rest of the item effects.
                (
                    path.to_string(),
                    vec!["item/waterFly".into(), "item/common".into()],
                )
            } else {
                (
                    format!("item/siren/sirenAlert{index:02}.1s"),
                    vec!["item/siren".into()],
                )
            };
            let view = match crate::host::hud::timed_panel_view(
                f.renderer, f.client, f.session, &path, &roots,
            ) {
                Ok((view, _)) => view,
                Err(e) if index == FLY => {
                    eprintln!("Optional fly warning unavailable: {e}");
                    self.no_fly = true;
                    return Ok(());
                }
                Err(e) => return Err(e.into()),
            };
            self.views[index] = Some(view);
            view
        };
        let [width, height] = f.size;
        let full_width = ((width as f32 / 5.12) as u32).max(1);
        let top = (height as f32 / 2. - 30.).max(f.roster_bottom as f32);
        let mirror_top = (f64::from(height) * crate::host::hud::MIRROR_TOP) as u32;
        let full_height = ((top + height as f32 / 6.5) as u32 - top as u32).max(1);
        let h = full_height.min(mirror_top.saturating_sub(top as u32).max(1));
        // Fit the alert uniformly into the remaining space above the mirror.
        let w = (full_width * h / full_height).max(1);
        let x = (full_width - w) / 2;
        let bottom = top as u32 + h;
        f.renderer
            .prepare_siren_alert(view, age, f64::from(w) / f64::from(h))?;
        let mut row = [0; 40];
        row[..7].copy_from_slice(&[11, f.target, view, x, height.saturating_sub(bottom), w, h]);
        self.draw = Some(row);
        Ok(())
    }
}

impl Window {
    pub(super) fn dispose(&mut self, renderer: &mut BevyRenderer) {
        for (_, panel) in self.panels.drain(..) {
            let _ = renderer.remove_view(panel.view);
        }
        if let Some(view) = self.view.take() {
            let _ = renderer.remove_view(view);
        }
        for image in [self.scratch, self.image].into_iter().flatten() {
            let _ = renderer.port_remove(2, image);
        }
        *self = Self::default();
    }

    fn prepare(
        &mut self,
        frame: &mut Frame<'_, '_>,
        index: usize,
        path: &'static str,
        age: u32,
        camera: Option<[f64; 53]>,
    ) -> Result<(), RuntimeError> {
        let renderer = &mut *frame.renderer;
        let mirror = index == MIRROR;
        let size = if mirror { [133, 180] } else { [256, 256] };
        if self.view.is_none() {
            let view = renderer.create_view()?;
            self.view = Some(view);
            renderer.map_create(view, frame.session, false)?;
            let sampler = &[1001, 1001, 1006, 1006];
            self.image = Some(renderer.port_image(256, 256, sampler, &[], true)?);
            if mirror {
                self.scratch = Some(renderer.port_image(133, 180, sampler, &[], true)?);
            }
        }
        let view = self.view.ok_or("Inset view missing")?;
        let image = self.image.ok_or("Inset target missing")?;
        let target = self.scratch.unwrap_or(image);
        if let Some(camera) = camera {
            renderer.map_project(view, frame.parent, &camera, &size.map(f64::from), true)?;
            let mut rows = Vec::with_capacity(160);
            if mirror {
                rows.extend(FramePass::Clear.port_row(image, view, [256, 256]).unwrap());
            }
            rows.extend(FramePass::Clear.port_row(target, view, size).unwrap());
            rows.extend(
                FramePass::World {
                    depth_resolve: true,
                }
                .port_row(target, view, size)
                .unwrap(),
            );
            if mirror {
                let mut copy = [0; 40];
                // Port copies are bottom-up. Authored top 76 is 256 - 76 - 180.
                copy[..9].copy_from_slice(&[2, target, image, 0, 0, 133, 180, 0, 0]);
                rows.extend(copy);
            }
            renderer.port_frame(frame.time, &rows, &frame.clear, &[0; 256], image, &[], 2)?;
            #[cfg(feature = "capture-fixtures")]
            if let Some(path) = std::env::var_os("OPENKART_CAPTURE_INSETS") {
                renderer.save_presented_png(
                    image,
                    &std::path::Path::new(&path).join(format!("inset-{index}-{}.png", frame.now)),
                )?;
            }
            self.last = Some(frame.now);
        }
        let panel = if let Some(i) = self.panels.iter().position(|(p, _)| *p == path) {
            &self.panels[i].1
        } else {
            let panel = InsetPanel::load(renderer, frame.client, frame.session, path, image)?;
            self.panels.push((path, panel));
            &self.panels.last().unwrap().1
        };
        let [width, height] = frame.size;
        let [w, h] = if mirror {
            frame.size
        } else {
            frame.size.map(|n| n / 2)
        };
        panel.prepare(renderer, age, [w, h])?;
        let x = if index == RIGHT { width - w } else { 0 };
        // Row 11 uses bottom-up viewport coordinates.
        let mut row = [0; 40];
        row[..7].copy_from_slice(&[11, frame.target, panel.view, x, height - h, w, h]);
        self.draw = Some(row);
        Ok(())
    }
}

impl WorldScene {
    pub(in crate::host::world) fn inset_drivers(
        &self,
        obs: &FrameObservation,
        peers: &[crate::RolloutFrame],
    ) -> (Field, Option<usize>) {
        let mut field = self.insets.field;
        let focus = self.primary_slot;
        if focus >= 8 {
            return ([None; 8], None);
        }
        field[focus] = Some(InsetPose {
            position: obs.position,
            right: obs.right,
            forward: obs.forward,
            up: obs.up,
        });
        let mut first = obs.finished.then_some((focus, obs.elapsed_ms));
        for (slot, f) in (0..8).filter(|&i| i != focus).zip(peers) {
            field[slot] = Some(InsetPose {
                position: f.position,
                right: f.right,
                forward: f.forward,
                up: f.up,
            });
            if let Some(t) = f.finish_ms {
                if first.is_none_or(|(k, ms)| t < ms || (t == ms && slot < k)) {
                    first = Some((slot, t));
                }
            }
        }
        let winner = self
            .receipt
            .and_then(|r| r.iter().position(|&rank| rank == Some(1)))
            .or(first.map(|(slot, _)| slot));
        (field, winner)
    }
    pub(in crate::host::world) fn prepare_insets(
        &mut self,
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
        obs: &FrameObservation,
        drivers: (Field, Option<usize>),
        visible: bool,
        time: f64,
    ) -> Result<(), RuntimeError> {
        let now = obs.time_ms as u32;
        let focus = self.primary_slot;
        let pip = &mut self.insets;
        pip.passes = 0;
        pip.warning_panel.draw = None;
        for window in &mut pip.windows {
            window.draw = None
        }
        if focus >= 8 || self.size.iter().any(|&n| n < 2) {
            return Ok(());
        }
        pip.begin(renderer, obs, focus);
        if !visible {
            // Keep event clocks but never present a pre-pause texture on resume.
            if pip.windows.iter().any(|w| w.view.is_some()) {
                pip.resize(renderer);
            }
            return Ok(());
        }
        let (field, winner) = drivers;
        pip.cuts.results(now, winner);
        let mut f = Frame {
            renderer,
            client,
            parent: self.view,
            session: self.session,
            target: self.target,
            time: time.max(0.),
            now,
            size: self.size,
            roster_bottom: self.hud.classic_roster_bottom(self.size),
            clear: self.clear_color,
        };
        for index in [LEFT, RIGHT] {
            let Some((shot, start)) = pip.cuts.windows[index] else {
                continue;
            };
            let age = now.saturating_sub(start);
            let w = &mut pip.windows[index];
            let Some(pose) = field
                .get(shot.slot)
                .copied()
                .flatten()
                .filter(|_| age < CUT_MS[index])
            else {
                pip.cuts.windows[index] = None;
                w.started = None;
                continue;
            };
            let identity = (start, pip.cuts.serials[index]);
            if w.started != Some(identity) {
                w.started = Some(identity);
                w.last = None;
                w.camera = Some(InsetCamera::new(shot.lens));
            }
            let camera = if due(w.last, now) {
                pip.passes += 1;
                Some(
                    w.camera
                        .as_mut()
                        .unwrap()
                        .sample(f.renderer, now, pose, [0.; 3])?,
                )
            } else {
                None
            };
            w.prepare(&mut f, index, CUT[index], age, camera)?;
        }
        let stress = &mut pip.stress;
        if let Some((age, refresh)) = stress.plan(
            self.video.stress_mirror && obs.phase == 2,
            now,
            &field,
            focus,
        ) {
            let camera = if refresh {
                let (pose, q) = stress.pose.ok_or("Missing trailing car")?;
                let camera = InsetCamera::new(InsetShot::Rear).sample(f.renderer, now, pose, q)?;
                stress.last = Some(now);
                pip.passes += 1;
                Some(camera)
            } else {
                None
            };
            pip.windows[MIRROR].prepare(&mut f, MIRROR, STRESS[stress.stage - 1], age, camera)?;
        } else if !self.video.stress_mirror && pip.windows[MIRROR].view.is_some() {
            pip.windows[MIRROR].dispose(f.renderer);
        }
        if !self.video.stress_mirror || obs.phase != 2 {
            pip.alert = Alert::Off;
            pip.fly = None;
        } else {
            let siren = pip.alert.tick(now, stress.stage == 2 && stress.tagged);
            if let Some(age) = fly_warning(&mut pip.fly, now, stress.warning.fly_remaining) {
                pip.warning_panel.prepare(&mut f, FLY, age)?;
            } else if let Some((index, age)) = siren {
                pip.warning_panel.prepare(&mut f, index, age)?;
            }
        }
        Ok(())
    }
}

impl Insets {
    pub(in crate::host::world) fn evidence(&self) -> serde_json::Value {
        serde_json::json!({
            "stage":self.stress.stage,
            "warningViewport": self.warning_panel.draw.map(|r|[r[3],r[4],r[5],r[6]]),
            "waterFly": self.warning_panel.draw.is_some_and(|r| self.warning_panel.views[FLY]==Some(r[2])),
            "siren":self.warning_panel.draw.and_then(|r| self.warning_panel.views[..FLY].iter().position(|v| *v == Some(r[2]))),
            "subjects":self.cuts.windows.map(|e|e.map(|(shot,_)|shot.slot)),
            "lenses":self.cuts.windows.map(|e|e.map(|(shot,_)|format!("{:?}",shot.lens))),
            "viewports":self.windows.each_ref().map(|w|w.draw.map(|r|[r[3],r[4],r[5],r[6]])),
            "lastDraw":self.windows.each_ref().map(|w|w.last),
        })
    }
    pub(in crate::host::world) fn emit(&self, commands: &mut Vec<u32>, size: [u32; 2]) {
        let mut draws = self
            .windows
            .iter()
            .filter_map(|w| w.draw)
            .chain(self.warning_panel.draw)
            .peekable();
        if let Some(draw) = draws.peek() {
            commands.extend(
                FramePass::ClearHudDepth
                    .port_row(draw[1], draw[2], size)
                    .unwrap(),
            );
        }
        for draw in draws {
            commands.extend(draw);
        }
    }
}
