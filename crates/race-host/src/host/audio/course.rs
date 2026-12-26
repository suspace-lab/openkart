use super::*;
use openkart_race_engine::race_course_audio::{
    AmbientAction, EventAudioStart, RaceCourseAudio, RaceCourseAudioPlan,
};
use openkart_race_engine::BevyRenderer;

use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc,
};

struct Voice {
    player: Player,
    pan: Option<Arc<AtomicU32>>,
}

fn stereo_gains(pan: f32, channels: f32) -> [f32; 2] {
    let pan = pan.clamp(-1., 1.);
    [(1. - pan.max(0.)) / channels, (1. + pan.min(0.)) / channels]
}

fn panned(source: impl Source, pan: Arc<AtomicU32>) -> impl Source {
    // ChannelVolume sums the input channels before applying the stereo gains.
    let channels = source.channels().get() as f32;
    let initial = stereo_gains(f32::from_bits(pan.load(Ordering::Relaxed)), channels);
    rodio::source::ChannelVolume::new(source, initial.to_vec()).periodic_access(
        std::time::Duration::from_millis(10),
        move |source| {
            let [left, right] = stereo_gains(f32::from_bits(pan.load(Ordering::Relaxed)), channels);
            source.set_volume(0, left);
            source.set_volume(1, right);
        },
    )
}

pub(super) struct CoursePlayback {
    binding: RaceCourseAudio,
    clips: Vec<Option<SamplesBuffer>>,
    ambient: Vec<Option<Voice>>,
    events: Vec<(EventAudioStart, Player)>,
    rain: Option<Player>,
    rain_base: Option<Player>,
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
        self.rain_base = None;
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
        right: [f64; 3],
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
            .map(|slot| slot.as_ref().is_some_and(|voice| !voice.player.empty()))
            .collect::<Vec<_>>();
        let frame = self
            .binding
            .frame(renderer, time, position, right, &playing)
            .map_err(|error| error.to_string())?;
        for (slot, action) in frame.ambient {
            match action {
                AmbientAction::Stop => {
                    if self.ambient[slot].take().is_some() && self.trace {
                        eprintln!("course audio {time} ambient stop slot={slot}");
                    }
                }
                AmbientAction::Update { volume, pan } => {
                    if let Some(voice) = &self.ambient[slot] {
                        if let (Some(control), Some(value)) = (&voice.pan, pan) {
                            control.store((value as f32).to_bits(), Ordering::Relaxed);
                        }
                        voice
                            .player
                            .set_volume((volume as f32 * gain).clamp(0., 1.));
                    }
                }
                AmbientAction::Start {
                    clip,
                    volume,
                    pan,
                    looping,
                } => {
                    let level = (volume as f32 * gain).clamp(0., 1.);
                    let start = if let Some(value) = pan {
                        let control = Arc::new(AtomicU32::new((value as f32).to_bits()));
                        self.clips[clip]
                            .as_ref()
                            .ok_or_else(|| "Missing spatial clip".to_owned())
                            .map(|buffer| {
                                let player = Player::connect_new(mixer);
                                player.set_volume(level);
                                if looping {
                                    player.append(panned(
                                        buffer.clone().repeat_infinite(),
                                        control.clone(),
                                    ));
                                } else {
                                    player.append(panned(buffer.clone(), control.clone()));
                                }
                                Voice {
                                    player,
                                    pan: Some(control),
                                }
                            })
                    } else {
                        Self::start(&self.clips, mixer, clip, level, looping)
                            .map(|player| Voice { player, pan: None })
                    };
                    match start {
                        Ok(voice) => self.ambient[slot] = Some(voice),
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
        // Follow the route weather state. Reduction remains a separate one-shot.
        if let Some((clip, volume)) = frame.rain_base {
            if self.rain_base.is_none() {
                self.rain_base = Some(Self::start(
                    &self.clips,
                    mixer,
                    clip,
                    (volume as f32 * gain).clamp(0., 1.),
                    true,
                )?);
            }
        } else {
            self.rain_base = None;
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

fn load_clips(
    requests: &[openkart_race_engine::race_course_audio::CourseSoundRequest],
    mut read: impl FnMut(&str) -> Result<Option<Vec<u8>>, String>,
    issues: &mut Vec<String>,
    trace: bool,
) -> Vec<Option<SamplesBuffer>> {
    // Keep indices stable even when a single optional source is unreadable.
    requests
        .iter()
        .enumerate()
        .map(|(index, request)| {
            let result = request.resolve(&mut read).and_then(|source| match source {
                Some((path, file)) => decode_clip(&path, file).map(Some),
                None => Ok(None),
            });
            match result {
                Ok(Some(clip)) => {
                    if trace {
                        eprintln!(
                            "course audio clip={index} name={} samples={}",
                            request.filename,
                            clip.clone().count()
                        );
                    }
                    Some(clip)
                }
                Ok(None) => {
                    if trace {
                        eprintln!("course audio missing {}", request.filename);
                    }
                    issues.push(format!("Course sound {}", request.filename));
                    None
                }
                Err(error) => {
                    let diagnostic = format!("Course sound {}: {error}", request.filename);
                    eprintln!("{diagnostic}");
                    issues.push(diagnostic);
                    None
                }
            }
        })
        .collect()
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
        if !self.has_output() || plan.sounds().is_empty() {
            return Ok(());
        }
        let clips = load_clips(
            plan.sounds(),
            |path| Ok(client.find_exact(path)?.map(|file| file.bytes)),
            &mut self.missing_optional,
            trace,
        );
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
            rain_base: None,
            resume: false,
            trace,
        });
        Ok(())
    }

    pub(crate) fn update_course(
        &mut self,
        renderer: &mut BevyRenderer,
        time_ms: f64,
        listener_position: [f64; 3],
        listener_right: [f64; 3],
        phase: u32,
        reset: bool,
    ) -> Result<(), String> {
        let (Some(output), Some(course)) = (&self.output, &mut self.course) else {
            return Ok(());
        };
        if reset || phase >= 4 {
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
            time_ms,
            listener_position,
            listener_right,
            1.0,
        )
    }

    pub(crate) fn release_course(&mut self, renderer: &mut BevyRenderer) -> Result<(), String> {
        if let Some(course) = self.course.take() {
            course.release(renderer)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_av_isolates_resolution_and_decode_errors() {
        let rows = ["bad", "broken", "good"].map(
            |filename| serde_json::json!({"position":[0.,0.,0.],"config":{"filename":filename}}),
        );
        let plan = RaceCourseAudioPlan::default()
            .with_placements(&rows, None, false)
            .unwrap();
        let mut issues = vec![];
        let clips = load_clips(
            plan.sounds(),
            |path| {
                if path.ends_with("bad.ogg") {
                    return Err("read failure".into());
                }
                if path.ends_with("broken.ogg") {
                    return Ok(Some(vec![0]));
                }
                if path.ends_with("good.wav") {
                    return Ok(Some(b"RIFF&\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0\0\0".to_vec()));
                }
                Ok(None)
            },
            &mut issues,
            false,
        );
        assert_eq!(
            clips.iter().map(Option::is_some).collect::<Vec<_>>(),
            [false, false, true]
        );
        assert_eq!(issues.len(), 2);
        assert!(issues[0].contains("bad") && issues[1].contains("broken"));
    }

    #[test]
    fn placement_av_stereo_follows_pan_without_restarting() {
        let buffer = SamplesBuffer::new(
            2.try_into().unwrap(),
            8000.try_into().unwrap(),
            vec![0.5; 800],
        );
        let pan = Arc::new(AtomicU32::new(1_f32.to_bits()));
        let mut samples = panned(buffer, pan.clone());
        assert_eq!(samples.by_ref().take(2).collect::<Vec<_>>(), [0., 0.5]);
        pan.store((-1_f32).to_bits(), Ordering::Relaxed);
        assert_eq!(samples.skip(400).take(2).collect::<Vec<_>>(), [0.5, 0.]);
    }
}
