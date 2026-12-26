//! Both audio adapters consume the desktop AudioFrame and lifecycle.
use super::*;
use crate::host::FrameObservation;

pub(super) enum Sound {
    Bank(Box<AudioEngine>),
    Loops(content::audio::Output),
}

impl Sound {
    pub(super) fn has_output(&self) -> bool {
        match self {
            Self::Bank(a) => a.has_output(),
            Self::Loops(_) => true,
        }
    }
    pub(super) fn result_music_complete(&self) -> bool {
        match self {
            Self::Bank(a) => a.result_music_complete(),
            Self::Loops(_) => true,
        }
    }
    pub(super) fn pause(&mut self) {
        match self {
            Self::Bank(a) => a.set_paused(true),
            Self::Loops(a) => a.pause(),
        }
    }
    pub(super) fn set_config(&mut self, config: AudioConfig) {
        match self {
            Self::Bank(a) => a.set_config(config),
            Self::Loops(a) => a.volume(&config),
        }
    }
    pub(super) fn close(self, g: &mut BevyRenderer) {
        if let Self::Bank(mut audio) = self {
            if let Err(err) = audio.release_course(g) {
                eprintln!("course audio release: {err}");
            }
            audio.stop();
        }
    }
    pub(super) fn update(
        &mut self,
        session: &mut NativeSession<BevyRenderer>,
        world: &mut Scene,
        obs: &FrameObservation,
        frame: &crate::AudioFrame,
    ) -> Result<(), String> {
        match self {
            Self::Loops(a) => a.update(frame),
            Self::Bank(audio) => {
                let phase = if frame.spectating {
                    frame.phase
                } else {
                    obs.phase
                };
                audio.update_course(
                    &mut session.engine,
                    obs.time_ms,
                    frame.listener_position,
                    frame.listener_right,
                    phase,
                    frame.reset,
                )?;
                audio.update(frame);
                if phase != 5 {
                    audio.play_pet_cues(
                        &world
                            .legacy()?
                            .take_pet_cues()
                            .map_err(|err| err.to_string())?,
                    );
                    let map_cues = std::mem::take(&mut session.last.map_audio_cues);
                    audio.play_map_item_cues(phase, &map_cues);
                }
            }
        }
        Ok(())
    }
}
