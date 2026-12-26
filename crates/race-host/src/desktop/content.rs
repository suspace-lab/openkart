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

use hud::Hud;

type Gpu = BevyRenderer;
type ResultGpu<T> = Result<T, RuntimeError>;

pub(super) enum Scene {
    Legacy(Box<WorldScene>),
    Content(Box<StaticScene>),
}

impl Scene {
    pub(super) fn frame_capabilities(&self) -> FrameCapabilities {
        match self {
            Self::Legacy(s) => s.frame_capabilities(),
            Self::Content(s) => s.frame_capabilities(),
        }
    }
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
                s.room = Default::default();
                for (_, ghost) in &mut s.ghosts {
                    ghost.reset(g)?;
                }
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
                    if let Some(mask) = s.crt_overlay.take() {
                        let _ = g.port_remove(2, mask);
                    }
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
        focus: usize,
        receipt: Option<&[Option<u8>]>,
        dnf: [bool; 8],
    ) -> Result<(), String> {
        match self {
            Self::Legacy(s) => s.project_drivers(g, frames, step, receipt, dnf),
            Self::Content(s) => {
                if frames.len() != s.drivers.len() {
                    return Err("Wrong content driver count".into());
                }
                if focus >= frames.len() || receipt.is_some_and(|r| r.len() != frames.len()) {
                    return Err("Mismatched projected grid".into());
                }
                let rank = receipt.and_then(|r| r[focus]);
                s.hud.focus_slot = focus;
                s.hud.ranks =
                    crate::host::hud::ParticipantProgress::grid_ranks(frames, focus, receipt, dnf);
                g.map_race_projection(s.view, frames, step, None)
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

    pub(super) fn room(&mut self) -> &mut room::Results {
        match self {
            Self::Legacy(s) => &mut s.hud.room,
            Self::Content(s) => &mut s.room,
        }
    }

    pub(super) fn set_rank_teams(&mut self, teams: Option<&[u8]>) {
        let ids = teams.unwrap_or_default();
        let teams = std::array::from_fn(|slot| ids.get(slot).copied().unwrap_or(0));
        match self {
            Self::Legacy(s) => s.set_rank_teams(teams),
            Self::Content(_) => {}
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
            Self::Content(s) => s.draw(g, obs, remainder, laps, record),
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
    #[cfg(test)]
    pub(super) fn refresh_content_scene(&mut self) -> Result<(), String> {
        let race = self.race.as_ref().ok_or("Missing race")?;
        let c = race.content().ok_or("Missing static selection")?;
        let session = self.session.as_mut().ok_or("Missing live session")?;
        let mut scene = StaticScene::load(
            session,
            c,
            race.other_drivers() + 1,
            race.feed.is_some(),
            race.ghost_playback.as_ref(),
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
    #[cfg(test)]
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
    pub(super) fn stage_rigid(&mut self, g: Gpu) -> Result<MountedRace, String> {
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
        let mut extra = race.desktop_slots()?;
        let mut session = c.start_on(g, race, race.start_slot(), &mut extra)?;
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
        let mut scene = match StaticScene::load(
            &mut session,
            c,
            extra.len() + 1,
            race.feed.is_some(),
            race.ghost_playback.as_ref(),
            || Ok(()),
        ) {
            Ok(s) => s,
            Err(e) => {
                session.end();
                return Err(e.to_string());
            }
        };
        scene.video = self.video;
        Ok(MountedRace {
            session,
            audio: scene.audio.take().map(Sound::Loops),
            world: Scene::Content(Box::new(scene)),
            client: None,
            clock: SimulationClock::new(),
        })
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
    crt_overlay: Option<u32>,
    room: room::Results,
    hud: Hud,
    audio: Option<audio::Output>,
    standing: hud::Standing,
    split: Option<SplitScreen>,
    ghosts: Vec<([u32; 2], crate::host::world::ReplayProgress)>,
    seat: [[f64; 4]; 4],
}

fn target(g: &mut Gpu, [w, h]: [u32; 2]) -> ResultGpu<u32> {
    g.port_image(w, h, &[1001, 1001, 1006, 1006], &[], true)
}
pub(crate) fn upload(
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
    fn frame_capabilities(&self) -> FrameCapabilities {
        FrameCapabilities {
            native_ui: true,
            ..Default::default()
        }
    }
    fn load(
        session: &mut NativeSession<Gpu>,
        c: &crate::content::StaticRace,
        count: usize,
        projected: bool,
        playback: Option<&crate::host::ghost::GhostPlayback>,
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
        let mut ghosts = Vec::new();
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
            let mut seats = vec![data.rider_local()];
            for slot in 0..count {
                let models;
                let (kart, rider) = if slot > 0 && !c.peers.is_empty() {
                    let peer = c.peers.get(slot - 1).ok_or("Incomplete rigid peer grid")?;
                    seats.push(peer.rider_local());
                    models = (
                        upload(g, view, &peer.kart, &mut allocated)?,
                        upload(g, view, &peer.character, &mut allocated)?,
                    );
                    (&models.0, &models.1)
                } else {
                    if slot > 0 {
                        seats.push(data.rider_local());
                    }
                    (&kart, &rider)
                };
                let k = g.content_instance(view, kart)?;
                allocated()?;
                let r = g.content_instance(view, rider)?;
                allocated()?;
                drivers.push([k, r]);
            }

            if let Some(playback) = playback {
                let metadata = playback
                    .recorded_metadata()
                    .ok_or("Missing recorded driver")?;
                let other;
                let rider = if metadata.character == data.ids[2] {
                    &rider
                } else {
                    let (_, model) = c
                        .ghost_character
                        .as_ref()
                        .filter(|(id, _)| *id == metadata.character)
                        .ok_or("Missing recorded character")?;
                    other = upload(g, view, model, &mut allocated)?;
                    &other
                };
                for (words, _) in playback.drivers() {
                    let surfaces = vec![String::new(); c.inputs.course.sections.len()];
                    ghosts.push((
                        [
                            g.content_instance(view, &kart)?,
                            g.content_instance(view, rider)?,
                        ],
                        crate::host::world::ReplayProgress::new(
                            g,
                            session.session,
                            &surfaces,
                            words,
                            playback,
                        )
                        .map_err(|_| "Invalid replay trajectory")?,
                    ));
                }
            }
            g.map_rigid_grid(view, session.race, &drivers, &seats)?;
            allocated()?;
            let id = target(g, size)?;
            output = Some(id);
            allocated()?;
            hud.upload(g, Some(data), &mut allocated)?;
            if count == 2 && !projected {
                split = Some(SplitScreen::new(g, session.session, size, &mut allocated)?);
            }
            let audio = audio::Output::open(data, &mut allocated)?;
            Ok((id, drivers, audio))
        })();
        match result {
            Ok((target, drivers, audio)) => Ok(Self {
                ghosts,
                seat: data.rider_local(),
                session: session.session,
                race: session.race,
                view,
                target,
                size,
                drivers,
                flags: 0,
                video: VideoSettings::default(),
                crt_overlay: None,
                room: Default::default(),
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
                for (_, ghost) in ghosts {
                    ghost.dispose(g);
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
        for (_, ghost) in self.ghosts.drain(..) {
            ghost.dispose(g);
        }
        if let Some(split) = self.split.take() {
            split.dispose(g);
        }
        if let Some(mask) = self.crt_overlay.take() {
            let _ = g.port_remove(2, mask);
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
        record: (bool, Option<u32>),
    ) -> ResultGpu<Option<FinishFrame>> {
        let surface = crate::host::world::frame::RaceSurface {
            crt: crate::host::world::frame::crt(g, self.video, self.size, &mut self.crt_overlay)?,
            session: self.session,
            race: self.race,
            view: self.view,
            target: self.target,
            size: self.size,
            video: self.video,
            clear_color: [0., 0., 0., 1.],
            flags: self.flags,
        };
        let projected = matches!(self.standing, hud::Standing::Projected(_));
        let frame = surface.plan(
            g,
            obs,
            self.frame_capabilities(),
            None,
            (!projected).then_some(record),
        )?;
        // Read committed poses only. Projected fields already supply a focused
        // observation and must never display this renderer's local simulation.
        let local = if self.drivers.len() > 1 && !projected {
            g.race_driver_frames(self.session, self.race)?
        } else {
            Vec::new()
        };
        let time = frame.world_time_ms(remainder);
        if !self.ghosts.is_empty() {
            self.hud.room_peers.clear();
            let mut progress = crate::host::hud::ParticipantProgress::new(0, self.ghosts.len());
            let elapsed = crate::host::world::replay_elapsed_ms(obs.elapsed_ms, &local);
            for (roots, sampler) in &mut self.ghosts {
                let sample = sampler
                    .sample(g, elapsed, laps, &mut progress)
                    .map_err(|_| "Failed to sample replay")?;
                let pose =
                    openkart_rules::ghost_pose::plain_ghost_matrix(sample.position, sample.basis);
                g.rigid_replay_pose(self.view, *roots, self.seat, pose, sample.visible)?;
                if sample.visible {
                    self.hud.room_peers.push([pose[12], pose[13], pose[14]]);
                }
            }
            self.hud.ranks = progress.replay_ranks(obs, frame.hud);
            self.hud.replay = true;
        }
        if let (Some(split), [_, peer]) = (&mut self.split, local.as_slice()) {
            split.draw_pair(
                g,
                &surface,
                &frame,
                obs,
                peer,
                time,
                4096.,
                &self.hud,
                laps,
                &self.standing,
                &local,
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
pub(super) mod tests;
