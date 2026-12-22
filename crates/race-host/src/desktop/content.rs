//! Load rigid scene assets, native HUD inputs and optional PCM as one unit.
//! All uploads use the same immutable selection as the simulation.
use super::*;
use crate::host::{
    textures::{pack_rgba_texture, TextureSampler},
    world::frame::SplitScreen,
    FrameObservation,
};
use openkart_content::ModelData;
use openkart_race_engine::{
    content::{Mesh, Part},
    race_frame_presentation::{FrameCapabilities, FramePass},
    RuntimeError,
};
use openkart_race_hud::finish::FinishFrame;
use std::path::Path;

pub(super) mod audio;
mod hud;
use hud::Hud;

type Gpu = BevyRenderer;
type ResultGpu<T> = Result<T, RuntimeError>;

pub(super) enum Scene {
    Legacy(Box<WorldScene>),
    Content(Box<StaticScene>),
}

impl Scene {
    pub(super) fn legacy(&mut self) -> Result<&mut WorldScene, String> {
        match self {
            Self::Legacy(s) => Ok(s),
            _ => Err("Legacy presentation required".into()),
        }
    }
    pub(super) fn reset_race_presentation(&mut self, g: &mut Gpu) -> Result<(), String> {
        match self {
            Self::Legacy(s) => s.reset_race_presentation(g),
            Self::Content(s) => {
                s.standing = Default::default();
                if let Some(split) = &mut s.split {
                    split.reset();
                }
                g.map_command(s.view, 0, 0., 0.).map_err(|e| e.to_string())
            }
        }
    }
    pub(super) fn dispose(&mut self, g: &mut Gpu) {
        match self {
            Self::Legacy(s) => s.dispose(g),
            Self::Content(s) => s.dispose(g),
        }
    }
    pub(super) fn resize(&mut self, g: &mut Gpu, size: [u32; 2]) -> ResultGpu<()> {
        match self {
            Self::Legacy(s) => s.resize(g, size),
            Self::Content(s) => {
                if s.size != size && !size.contains(&0) {
                    g.resize(size[0], size[1])?;
                    let next = target(g, size)?;
                    let _ = g.port_remove(2, s.target);
                    s.target = next;
                    s.size = size;
                }
                Ok(())
            }
        }
    }
    pub(super) fn project_drivers(
        &mut self,
        g: &mut Gpu,
        frames: &[crate::RolloutFrame],
        step: u32,
        receipt: Option<(&[Option<u8>], usize)>,
    ) -> Result<(), String> {
        match self {
            Self::Legacy(s) => s.project_drivers(g, frames, step, receipt.map(|(r, _)| r)),
            Self::Content(s) => {
                if frames.len() != s.drivers.len() {
                    return Err("Wrong content driver count".into());
                }
                // Only the frames follow the camera. Receipts stay in grid order.
                let rank = match receipt {
                    Some((ranks, focus)) if ranks.len() == frames.len() && focus < ranks.len() => {
                        ranks[focus]
                    }
                    Some(_) => return Err("Mismatched receipt".into()),
                    None => None,
                };
                g.map_race_projection(s.view, frames, step)
                    .map_err(|e| e.to_string())?;
                s.hud.room_peers.clear();
                s.hud
                    .room_peers
                    .extend(frames[1..].iter().map(|f| f.position));
                s.standing = hud::Standing::Projected(rank);
                Ok(())
            }
        }
    }
    pub(super) fn set_receipt(&mut self, ranks: &[Option<u8>]) -> Result<(), String> {
        match self {
            Self::Legacy(s) => s.set_receipt(ranks),
            Self::Content(s) => {
                if ranks.len() != s.drivers.len() {
                    return Err("Mismatched receipt".into());
                }
                s.standing = hud::Standing::Local(ranks.to_vec());
                Ok(())
            }
        }
    }
    pub(super) fn draw(
        &mut self,
        g: &mut Gpu,
        client: Option<&mut Client<'_>>,
        obs: &FrameObservation,
        remainder: f64,
        laps: u32,
        metrics: ViewportMetrics,
        record: (bool, Option<u32>),
    ) -> ResultGpu<Option<FinishFrame>> {
        match self {
            Self::Legacy(s) => s.draw(
                g,
                client.ok_or("Missing race client")?,
                obs,
                remainder,
                laps,
                metrics,
                record,
            ),
            Self::Content(s) => s.draw(g, obs, remainder, laps),
        }
    }
    pub(super) fn save_png(&self, g: &mut Gpu, path: &Path) -> ResultGpu<()> {
        match self {
            Self::Legacy(s) => s.save_png(g, path),
            Self::Content(s) => g.save_presented_png(s.target, path),
        }
    }
    pub(super) fn race_vehicle_evidence(&self, g: &Gpu) -> Result<String, String> {
        match self {
            Self::Legacy(s) => s.race_vehicle_evidence(g),
            Self::Content(s) => Ok(format!("rigid instances {:?}", s.drivers)),
        }
    }
    pub(super) fn notice_backdrop(&self, size: [u32; 2]) -> Option<u32> {
        match self {
            Self::Legacy(s) => s.notice_backdrop(size),
            Self::Content(s) => (size == s.size).then_some(s.target),
        }
    }
    pub(super) fn pause_hit(
        &self,
        g: &mut Gpu,
        p: [f64; 2],
    ) -> Result<Option<PauseIntent>, String> {
        match self {
            Self::Legacy(s) => s.pause_hit(g, p),
            Self::Content(s) => Ok(s.hud.hit(s.size, p)),
        }
    }
    pub(super) fn set_pause_interaction(
        &mut self,
        h: Option<PauseIntent>,
        p: Option<PauseIntent>,
        f: Option<PauseIntent>,
    ) {
        match self {
            Self::Legacy(s) => s.set_pause_interaction(h, p, f),
            Self::Content(s) => s.hud.focus = p.or(h).or(f),
        }
    }
    pub(super) fn next_pause_focus(&self, c: Option<PauseIntent>, d: i8) -> Option<PauseIntent> {
        match self {
            Self::Legacy(s) => s.next_pause_focus(c, d),
            Self::Content(_) => openkart_race_hud::presentation::next_pause_focus(&hud::MENU, c, d),
        }
    }
}

impl Desktop {
    // One Bevy App owns a single numerical world. A resource reload can
    // stage a second view there without restarting or advancing that world.
    pub(super) fn refresh_content_scene(&mut self) -> Result<(), String> {
        let race = self.race.as_ref().ok_or("Missing race")?;
        let c = race.content().ok_or("Missing static selection")?;
        let session = self.session.as_mut().ok_or("Missing live session")?;
        let mut scene = StaticScene::load(
            session,
            c,
            race.other_drivers() + 1,
            race.feed.is_some(),
            || Ok(()),
        )
        .map_err(|e| e.to_string())?;
        if let Some(ranks) = &race.ranks {
            scene.standing = match &race.feed {
                Some(feed) => hud::Standing::Projected(ranks[feed.slot.unwrap_or(0)]),
                None => hud::Standing::Local(ranks.clone()),
            };
        }
        self.install_content_scene(scene);
        Ok(())
    }
    fn install_content_scene(&mut self, mut scene: StaticScene) {
        let session = self.session.as_mut().expect("mounted numerical world");
        if let Some(old) = self.audio.take() {
            old.close(&mut session.engine);
        }
        if let Some(mut old) = self.world.take() {
            old.dispose(&mut session.engine);
        }
        self.audio = scene.audio.take().map(Sound::Loops);
        if let Some(a) = &mut self.audio {
            a.set_config(self.audio_config.clone());
        }
        scene.video = self.video;
        self.world = Some(Scene::Content(Box::new(scene)));
    }
    pub(super) fn load_content_candidate(&mut self, g: Gpu) -> Result<(), String> {
        let race = self.race.as_ref().ok_or("Missing race")?;
        let c = race.content().ok_or("Missing static selection")?;
        let data = c
            .scene
            .as_ref()
            .ok_or("Missing content presentation snapshot")?;
        data.check_generation(&c.inputs)
            .map_err(|e| e.to_string())?;
        // Keep the numerical grid ordered. Subscription::poll moves the
        // focus car to the front only when it projects an admitted frame.
        let mut extra: Vec<_> = (1..=race.other_drivers() as u8)
            .map(|slot| (slot, [0.; 3]))
            .collect();
        let mut session = c.start_on(g, race.start_slot(), &mut extra)?;
        if let Err(e) = race.attach_desktop_drivers(
            &mut session.engine,
            session.session,
            session.race,
            &extra,
            false,
        ) {
            session.end();
            return Err(e);
        }
        session.local_drivers = race
            .local_drivers
            .iter()
            .cloned()
            .map(DesktopInput::new)
            .collect();
        session.retry_output_once = true;
        let scene = match StaticScene::load(
            &mut session,
            c,
            extra.len() + 1,
            race.feed.is_some(),
            || Ok(()),
        ) {
            Ok(s) => s,
            Err(e) => {
                session.end();
                return Err(e.to_string());
            }
        };
        // No fallible work after this point. A failed candidate never borrows
        // the previous renderer or changes its session or presentation.
        self.release_candidate();
        self.entry_renderer = None;
        self.session = Some(session);
        self.install_content_scene(scene);
        self.pacing = FramePacing::new(Instant::now());
        self.clock = SimulationClock::new();
        self.personal_settled = false;
        self.settlement_complete = false;
        self.input.clear();
        self.audio_reset_pending = false;
        self.ticks = 0;
        if let Some(observer) = &mut self.observer {
            observer.ready(self.race.as_ref().expect("loaded"), self.preview.is_some());
        }
        Ok(())
    }
}

pub(super) struct StaticScene {
    session: u32,
    race: u32,
    view: u32,
    target: u32,
    size: [u32; 2],
    drivers: Vec<[u32; 2]>,
    flags: u32,
    video: VideoSettings,
    hud: Hud,
    audio: Option<audio::Output>,
    standing: hud::Standing,
    split: Option<SplitScreen>,
}

fn target(g: &mut Gpu, [w, h]: [u32; 2]) -> ResultGpu<u32> {
    g.port_image(w, h, &[1001, 1001, 1006, 1006], &[], true)
}
fn upload(
    g: &mut Gpu,
    view: u32,
    model: &ModelData,
    allocated: &mut impl FnMut() -> ResultGpu<()>,
) -> ResultGpu<Vec<Part>> {
    let mut images = std::collections::BTreeMap::new();
    for (&i, image) in &model.images {
        let sampler = TextureSampler {
            srgb: true,
            ..TextureSampler::repeat_linear()
        };
        let layout = pack_rgba_texture([image.width, image.height], &image.rgba, sampler);
        images.insert(i, g.map_texture(view, &layout, &image.rgba)?);
        allocated()?;
    }
    let mut parts = vec![];
    for p in model.nodes.iter().flat_map(|n| &n.primitives) {
        let texture = p
            .material
            .image
            .map(|id| images.get(&id).copied().ok_or("Missing content texture"))
            .transpose()?;
        parts.push(g.content_mesh(
            view,
            Mesh {
                positions: &p.positions,
                normals: &p.normals,
                uv: p.uv.as_deref(),
                indices: &p.indices,
                color: p.material.base_color,
                texture,
                double_sided: p.material.double_sided,
            },
        )?);
        allocated()?;
    }
    Ok(parts)
}

impl StaticScene {
    fn load(
        session: &mut NativeSession<Gpu>,
        c: &crate::content::StaticRace,
        count: usize,
        projected: bool,
        mut allocated: impl FnMut() -> ResultGpu<()>,
    ) -> ResultGpu<Self> {
        if !(1..=8).contains(&count) {
            return Err("Invalid rigid roster".into());
        }
        let data = c.scene.as_ref().ok_or("Missing content snapshot")?;
        data.check_generation(&c.inputs)
            .map_err(|_| "Stale scene generation")?;
        let g = &mut session.engine;
        let size = g.surface_size();
        let mut hud = Hud::new(c)?;
        let view = g.create_view()?;
        let mut output = None;
        let mut split = None;
        let result = (|| {
            allocated()?;
            g.map_create(view, session.session, false)?;
            allocated()?;
            g.map_world_depth16(view)?;
            let track = upload(g, view, &data.track, &mut allocated)?;
            g.content_instance(view, &track)?;
            allocated()?;
            let kart = upload(g, view, &data.kart, &mut allocated)?;
            let rider = upload(g, view, &data.character, &mut allocated)?;
            let mut drivers = vec![];
            for _ in 0..count {
                let k = g.content_instance(view, &kart)?;
                allocated()?;
                let r = g.content_instance(view, &rider)?;
                allocated()?;
                drivers.push([k, r]);
            }
            g.map_rigid_driver(view, session.race, &drivers, data.rider_local())?;
            allocated()?;
            let id = target(g, size)?;
            output = Some(id);
            allocated()?;
            hud.upload(g, data, &mut allocated)?;
            if count == 2 && !projected {
                split = Some(SplitScreen::new(g, session.session, size, &mut allocated)?);
            }
            let audio = audio::Output::open(data, &mut allocated)?;
            Ok((id, drivers, audio))
        })();
        match result {
            Ok((target, drivers, audio)) => Ok(Self {
                session: session.session,
                race: session.race,
                view,
                target,
                size,
                drivers,
                flags: 0,
                video: VideoSettings::default(),
                hud,
                audio,
                standing: if projected {
                    hud::Standing::Projected(None)
                } else {
                    Default::default()
                },
                split,
            }),
            Err(e) => {
                if let Some(split) = split {
                    split.dispose(g);
                }
                hud.dispose(g);
                if let Some(id) = output {
                    let _ = g.port_remove(2, id);
                }
                let _ = g.remove_view(view);
                Err(e)
            }
        }
    }
    fn dispose(&mut self, g: &mut Gpu) {
        self.audio.take();
        if let Some(split) = self.split.take() {
            split.dispose(g);
        }
        self.hud.dispose(g);
        let _ = g.port_remove(2, self.target);
        let _ = g.remove_view(self.view);
    }
    fn draw(
        &mut self,
        g: &mut Gpu,
        obs: &FrameObservation,
        remainder: f64,
        laps: u32,
    ) -> ResultGpu<Option<FinishFrame>> {
        let surface = crate::host::world::frame::RaceSurface {
            session: self.session,
            race: self.race,
            view: self.view,
            target: self.target,
            size: self.size,
            video: self.video,
            clear_color: [0., 0., 0., 1.],
            flags: self.flags,
        };
        let frame = surface.plan(
            g,
            obs,
            FrameCapabilities {
                native_ui: true,
                ..Default::default()
            },
            (false, None),
        )?;
        // Read committed poses only. Projected fields already supply a focused
        // observation and must never display this renderer's local simulation.
        let local =
            if self.drivers.len() > 1 && !matches!(self.standing, hud::Standing::Projected(_)) {
                g.race_driver_frames(self.session, self.race)?
            } else {
                Vec::new()
            };
        let time = frame.world_time_ms(remainder);
        if let (Some(split), [_, peer]) = (&mut self.split, local.as_slice()) {
            let mut second = FrameObservation::default();
            second.project(peer, obs.revision.simulation, peer.phase == 4);
            second.small_boost_ready = Some(peer.small_boost_ready);
            let peer_hud =
                openkart_race_engine::race_frame_presentation::NormalRaceFrame::driver_hud(peer)?;
            let shared =
                frame.hud.pause_menu_visible || matches!(self.standing, hud::Standing::Local(_));
            split.draw(
                g,
                &surface,
                &frame,
                obs,
                peer,
                time,
                4096.,
                |slot, pane, commands, bytes| {
                    if shared != slot.is_none() {
                        return Ok(());
                    }
                    let (driver, hud) = if slot == Some(1) {
                        (&second, peer_hud)
                    } else {
                        (obs, frame.hud)
                    };
                    self.hud.draw(
                        pane.size,
                        pane.target,
                        driver,
                        hud,
                        laps,
                        &self.standing,
                        &local,
                        slot,
                        commands,
                        bytes,
                    )
                },
            )?;
            return Ok(frame.hud.finish);
        }
        surface.prepare(g, &frame, obs, time, 4096., false)?;
        surface.submit(g, &frame, time, None, |_, pass, commands, _, bytes, _| {
            if let FramePass::NativeUi { .. } = pass {
                self.hud.draw(
                    self.size,
                    self.target,
                    obs,
                    frame.hud,
                    laps,
                    &self.standing,
                    &local,
                    None,
                    commands,
                    bytes,
                )?;
            }
            Ok(())
        })?;
        Ok(frame.hud.finish)
    }
}

#[cfg(all(test, unix))]
mod tests;
