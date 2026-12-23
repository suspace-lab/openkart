//! Content PCM is already validated and decoded. No legacy bank or file lookup.
use super::*;
use openkart_content::{Pcm, SceneData};
use rodio::{
    buffer::SamplesBuffer, mixer::Mixer, DeviceSinkBuilder, MixerDeviceSink, Player, Source,
};

#[cfg(test)]
thread_local! {static LIVE:std::cell::Cell<usize>=const{std::cell::Cell::new(0)};}

struct Voice {
    player: Player,
    clip: SamplesBuffer,
}
impl Voice {
    fn new(mixer: &Mixer, pcm: &Pcm) -> ResultGpu<Self> {
        let samples = pcm
            .samples
            .iter()
            .map(|v| f32::from(*v) / 32768.)
            .collect::<Vec<_>>();
        let clip = SamplesBuffer::new(
            u16::from(pcm.channels)
                .try_into()
                .map_err(|_| "Invalid channels")?,
            pcm.rate.try_into().map_err(|_| "Invalid sample rate")?,
            samples,
        );
        let player = Player::connect_new(mixer);
        player.pause();
        player.append(clip.clone().repeat_infinite());
        #[cfg(test)]
        LIVE.with(|v| v.set(v.get() + 1));
        Ok(Self { player, clip })
    }
    fn update(&mut self, mixer: &Mixer, paused: bool, reset: bool) {
        if reset {
            self.player.stop();
            let p = Player::connect_new(mixer);
            p.pause();
            p.set_volume(self.player.volume());
            p.append(self.clip.clone().repeat_infinite());
            self.player = p;
        }
        if paused {
            self.player.pause()
        } else {
            self.player.play()
        }
    }
}
impl Drop for Voice {
    fn drop(&mut self) {
        #[cfg(test)]
        LIVE.with(|v| v.set(v.get() - 1));
        self.player.stop()
    }
}

pub(crate) struct Output {
    music: Option<Voice>,
    engine: Option<Voice>,
    mixer: Mixer,
    _device: Option<MixerDeviceSink>,
    generation: Option<u32>,
}
impl Output {
    pub(crate) fn open(
        data: &SceneData,
        allocated: &mut impl FnMut() -> ResultGpu<()>,
    ) -> ResultGpu<Option<Self>> {
        Self::open_with(data, allocated, || {
            std::panic::catch_unwind(DeviceSinkBuilder::open_default_sink)
                .ok()?
                .ok()
        })
    }
    fn open_with(
        data: &SceneData,
        allocated: &mut impl FnMut() -> ResultGpu<()>,
        open: impl FnOnce() -> Option<MixerDeviceSink>,
    ) -> ResultGpu<Option<Self>> {
        if data.music.is_none() && data.engine_sound.is_none() {
            return Ok(None);
        }
        let Some(mut device) = open() else {
            eprintln!("audio output unavailable: could not open device for supplied PCM");
            return Ok(None);
        };
        device.log_on_drop(false);
        allocated()?;
        Self::new(data, device.mixer().clone(), Some(device), allocated).map(Some)
    }
    fn new(
        data: &SceneData,
        mixer: Mixer,
        device: Option<MixerDeviceSink>,
        allocated: &mut impl FnMut() -> ResultGpu<()>,
    ) -> ResultGpu<Self> {
        let mut load = |pcm: &Pcm| -> ResultGpu<Voice> {
            let voice = Voice::new(&mixer, pcm)?;
            allocated()?;
            Ok(voice)
        };
        let music = data.music.as_ref().map(&mut load).transpose()?;
        let engine = data.engine_sound.as_ref().map(load).transpose()?;
        Ok(Self {
            music,
            engine,
            mixer,
            _device: device,
            generation: None,
        })
    }
    pub(crate) fn pause(&self) {
        for voice in self.music.iter().chain(&self.engine) {
            voice.player.pause()
        }
    }
    pub(crate) fn volume(&self, config: &AudioConfig) {
        if let Some(v) = &self.music {
            v.player.set_volume(config.bgm_gain())
        }
        if let Some(v) = &self.engine {
            v.player.set_volume(config.fx_gain())
        }
    }
    pub(crate) fn update(&mut self, frame: &crate::AudioFrame) {
        let reset = self
            .generation
            .replace(frame.race_generation)
            .is_some_and(|old| old != frame.race_generation);
        for voice in self.music.iter_mut().chain(&mut self.engine) {
            voice.update(&self.mixer, frame.paused || frame.finished, reset);
        }
    }
}

#[cfg(all(test, unix))]
#[test]
fn content_loop_voices_pause_restart_and_release() {
    let (_tmp, path) = crate::world_session::content::fixture();
    let source = openkart_content::Collection::open(&path).unwrap();
    let mut data = Race::prepare_content(&source, None, None, None, None)
        .unwrap()
        .content_scene(&source)
        .unwrap();
    let pcm = || Pcm {
        rate: 44100,
        channels: 1,
        samples: (0..4410)
            .map(|i| (160. * (i as f32 * 440. * std::f32::consts::TAU / 44100.).sin()) as i16)
            .collect(),
    };
    data.music = Some(pcm());
    data.engine_sound = Some(pcm());
    let baseline = LIVE.with(|v| v.get());
    assert!(Output::open_with(&data, &mut || unreachable!(), || None)
        .unwrap()
        .is_none());
    if std::env::var_os("OPENKART_C2_AUDIO_DEVICE").is_some() {
        let mut output = Output::open(&data, &mut || Ok(()))
            .unwrap()
            .expect("requested live audio test");
        let mut frame = crate::AudioFrame::default();
        for (paused, generation) in [(false, 0), (true, 0), (false, 1)] {
            frame.paused = paused;
            frame.race_generation = generation;
            output.update(&frame);
            std::thread::sleep(std::time::Duration::from_millis(120));
            assert_eq!(output.music.as_ref().unwrap().player.is_paused(), paused);
        }
        drop(output);
        assert_eq!(LIVE.with(|v| v.get()), baseline);
        eprintln!("PCM tone playback, pause, restart and stop on default device");
    }
    for fail in (1..=2).chain(std::iter::repeat_n(0, 20)) {
        let (mixer, mut stream) =
            rodio::mixer::mixer(1.try_into().unwrap(), 44100.try_into().unwrap());
        let mut stage = 0;
        let output = Output::new(&data, mixer, None, &mut || {
            stage += 1;
            if stage == fail {
                Err("injected voice failure".into())
            } else {
                Ok(())
            }
        });
        if fail == 0 {
            let mut output = output.unwrap();
            assert_eq!(LIVE.with(|v| v.get()), baseline + 2);
            let mut frame = crate::AudioFrame::default();
            output.update(&frame);
            assert!(stream.by_ref().take(4096).any(|x| x != 0.));
            frame.paused = true;
            output.update(&frame);
            assert!(output.music.as_ref().unwrap().player.is_paused());
            frame.paused = false;
            frame.race_generation += 1;
            output.update(&frame);
            assert!(!output.engine.as_ref().unwrap().player.is_paused());
            output.pause();
            assert!(output.engine.as_ref().unwrap().player.is_paused());
        } else {
            assert!(output.is_err());
        }
        assert_eq!(LIVE.with(|v| v.get()), baseline);
    }
}
