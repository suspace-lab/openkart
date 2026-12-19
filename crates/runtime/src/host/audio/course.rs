use super::*;
use openkart_renderer::race_course_audio::{
    AmbientAction, EventAudioStart, RaceCourseAudio, RaceCourseAudioPlan,
};
use openkart_renderer::BevyRenderer;

pub(super) struct CoursePlayback {
    binding: RaceCourseAudio,
    clips: Vec<Option<SamplesBuffer>>,
    ambient: Vec<Option<Player>>,
    events: Vec<(EventAudioStart, Player)>,
    rain: Option<Player>,
    resume: bool,
    trace: bool,
}

impl CoursePlayback {
    pub(super) fn stop_sources(&mut self) {
        self.ambient.iter_mut().for_each(|slot| {
            slot.take();
        });
        self.events.clear();
        self.rain = None;
        self.resume = true;
    }

    fn start(
        clips: &[Option<SamplesBuffer>],
        mixer: &Mixer,
        id: usize,
        volume: f32,
        looping: bool,
    ) -> Result<Player, String> {
        let clip = clips
            .get(id)
            .and_then(Option::as_ref)
            .ok_or("Missing course playback clip")?;
        let player = Player::connect_new(mixer);
        player.set_volume(volume);
        if looping {
            player.append(clip.clone().repeat_infinite());
        } else {
            player.append(clip.clone());
        }
        Ok(player)
    }

    fn frame(
        &mut self,
        renderer: &mut BevyRenderer,
        mixer: &Mixer,
        time: f64,
        position: [f64; 3],
        gain: f32,
    ) -> Result<(), String> {
        if self.resume {
            self.binding
                .stop(renderer, false)
                .map_err(|error| error.to_string())?;
            self.resume = false;
        }
        let mut failure = None;
        self.events.retain(|(play, player)| {
            if !player.empty() {
                return true;
            }
            if let Err(err) = self.binding.event_ended(renderer, *play) {
                failure = Some(err.to_string());
                return true;
            }
            false
        });
        if let Some(error) = failure {
            return Err(error);
        }
        let playing = self
            .ambient
            .iter()
            .map(|slot| slot.as_ref().is_some_and(|player| !player.empty()))
            .collect::<Vec<_>>();
        let frame = self
            .binding
            .frame(renderer, time, position, &playing)
            .map_err(|error| error.to_string())?;
        for (slot, action) in frame.ambient {
            match action {
                AmbientAction::Stop => {
                    if self.ambient[slot].take().is_some() && self.trace {
                        eprintln!("course audio {time} ambient stop slot={slot}");
                    }
                }
                AmbientAction::Update { volume } => {
                    if let Some(player) = &self.ambient[slot] {
                        player.set_volume((volume as f32 * gain).clamp(0., 1.));
                    }
                }
                AmbientAction::Start { clip, volume } => {
                    let level = (volume as f32 * gain).clamp(0., 1.);
                    match Self::start(&self.clips, mixer, clip, level, true) {
                        Ok(player) => self.ambient[slot] = Some(player),
                        Err(err) => {
                            self.binding
                                .acknowledge_ambient(renderer, Some(slot as u32))
                                .map_err(|error| error.to_string())?;
                            return Err(err);
                        }
                    }
                    if self.trace {
                        eprintln!("course audio {time} ambient start slot={slot} clip={clip} gain={level:.4}");
                    }
                }
            }
        }
        self.binding
            .acknowledge_ambient(renderer, None)
            .map_err(|error| error.to_string())?;
        for event in frame.events {
            match Self::start(&self.clips, mixer, event.clip, gain, false) {
                Ok(player) => self.events.push((event, player)),
                Err(err) => {
                    self.binding
                        .event_ended(renderer, event)
                        .map_err(|error| error.to_string())?;
                    return Err(err);
                }
            }
            if self.trace {
                eprintln!(
                    "course audio {time} event start clip={} key={} token={}",
                    event.clip, event.key, event.token
                );
            }
        }
        if let Some(clip) = frame.rain {
            self.rain = Some(Self::start(&self.clips, mixer, clip, gain, false)?);
            if self.trace {
                eprintln!("course audio {time} rain reduction clip={clip}");
            }
        }
        Ok(())
    }

    fn release(mut self, renderer: &mut BevyRenderer) -> Result<(), String> {
        self.stop_sources();
        self.binding
            .release(renderer)
            .map_err(|error| error.to_string())?;
        if self.trace {
            eprintln!("course audio released");
        }
        Ok(())
    }
}

impl AudioEngine {
    pub(crate) fn load_course(
        &mut self,
        client: &mut Client<'_>,
        renderer: &mut BevyRenderer,
        view: u32,
        plan: &RaceCourseAudioPlan,
        track_scene: u32,
        track_node: impl Fn(u16) -> Option<u32>,
        trace: bool,
    ) -> Result<(), String> {
        if !self.has_output() || self.config.fx_gain() <= 0. || plan.sounds().is_empty() {
            return Ok(());
        }
        let mut clips = Vec::new();
        for request in plan.sounds() {
            let clip = match request
                .resolve(|path| Ok(client.find_exact(path)?.map(|file| file.bytes)))?
            {
                Some((path, file)) => {
                    let clip = decode_clip(&path, file).map_err(|err| format!("{path}: {err}"))?;
                    if trace {
                        eprintln!(
                            "course audio clip={} path={path} samples={}",
                            clips.len(),
                            clip.clone().count()
                        );
                    }
                    Some(clip)
                }
                None => {
                    self.missing_optional
                        .push(format!("Course sound {}", request.filename));
                    if trace {
                        eprintln!("course audio missing {}", request.filename);
                    }
                    None
                }
            };
            clips.push(clip);
        }
        let durations = clips
            .iter()
            .map(|clip| {
                clip.as_ref().map(|clip| {
                    clip.total_duration()
                        .map_or(0., |duration| duration.as_secs_f64())
                })
            })
            .collect::<Vec<_>>();
        let binding =
            RaceCourseAudio::bind(renderer, view, plan, &durations, track_scene, track_node)
                .map_err(|error| error.to_string())?;
        let ambient = (0..binding.ambient_slots()).map(|_| None).collect();
        self.course = Some(CoursePlayback {
            binding,
            clips,
            ambient,
            events: Vec::new(),
            rain: None,
            resume: false,
            trace,
        });
        Ok(())
    }

    pub(crate) fn update_course(
        &mut self,
        renderer: &mut BevyRenderer,
        obs: &FrameObservation,
        reset: bool,
    ) -> Result<(), String> {
        let (Some(output), Some(course)) = (&self.output, &mut self.course) else {
            return Ok(());
        };
        if reset || obs.phase == 5 {
            course.stop_sources();
            course
                .binding
                .stop(renderer, reset)
                .map_err(|error| error.to_string())?;
            course.resume = false;
            return Ok(());
        }
        course.frame(
            renderer,
            &output.mixer,
            obs.time_ms,
            obs.position,
            self.config.fx_gain(),
        )
    }

    pub(crate) fn release_course(&mut self, renderer: &mut BevyRenderer) -> Result<(), String> {
        if let Some(course) = self.course.take() {
            course.release(renderer)?;
        }
        Ok(())
    }
}
