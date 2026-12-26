//! Course audio binds the admitted event driver and the shared spatial scheduler.
//! Hosts resolve exact resource paths, decode clips and execute playback commands.
use crate::{
    process_fx, race_lifecycle, spatial_audio, world_scene, BevyRenderer, RuntimeError,
    RuntimeErrorExt,
};
use openkart_simulation::app_runtime::scenes;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const SURROUND: &str = "sound_/fx/surround";
const EVENT: &str = "item/eventObject";

fn rain_stem(base: bool) -> Result<String, RuntimeError> {
    // The client binds this built-in cue separately from track-defined sound
    // rows. Its catalog entry is a virtual pack path, like those rows.
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Cues {
        rain_reduction: String,
        rain_base: String,
    }
    let cues: Cues = serde_json::from_str(include_str!("course-sound-cues.json"))
        .map_err(|err| RuntimeError::message(&err.to_string()))?;
    let (_, name) = (if base {
        &cues.rain_base
    } else {
        &cues.rain_reduction
    })
    .rsplit_once('/')
    .filter(|(root, _)| *root == SURROUND)
    .ok_or_else(|| RuntimeError::message("Rain cue must be a surround asset"))?;
    name.strip_suffix(".ogg")
        .map(str::to_owned)
        .ok_or_else(|| RuntimeError::message("Rain cue must be an Ogg asset"))
}

#[derive(Debug, PartialEq, Eq)]
pub struct CourseSoundRequest {
    pub filename: String,
    pub roots: Vec<&'static str>,
    pub extensions: &'static [&'static str],
}

impl CourseSoundRequest {
    /// Search ordered groups. Alternatives inside one group must have a unique exact owner.
    pub fn resolve<T>(
        &self,
        mut read: impl FnMut(&str) -> Result<Option<T>, String>,
    ) -> Result<Option<(String, T)>, String> {
        for root in &self.roots {
            let mut selected = None;
            for extension in self.extensions {
                let path = format!("{root}/{}.{extension}", self.filename);
                if let Some(value) = read(&path)? {
                    if selected.is_some() {
                        return Err(format!(
                            "{root}/{} has multiple exact sound sources",
                            self.filename
                        ));
                    }
                    selected = Some((path, value));
                }
            }
            if selected.is_some() {
                return Ok(selected);
            }
        }
        Ok(None)
    }
}

enum Location {
    Node(u16),
    Placement([f64; 3]),
}

struct AmbientRequest {
    location: Location,
    config: Value,
    clip: usize,
}

#[derive(Default)]
pub struct RaceCourseAudioPlan {
    sounds: Vec<CourseSoundRequest>,
    event_sounds: Vec<(u32, usize)>,
    ambient: Vec<AmbientRequest>,
    rain: Option<usize>,
    rain_base: Option<(usize, f64, bool)>,
}

impl RaceCourseAudioPlan {
    /// Uses the same ordered admitted placement rows as RaceTrackEventPlan.
    pub fn from_admission(events: &[Value], rain_enabled: bool) -> Result<Self, RuntimeError> {
        Self::from_admission_with_effects(events, rain_enabled, |_| true)
    }

    pub fn from_admission_with_effects(
        events: &[Value],
        rain_enabled: bool,
        has_effect: impl Fn(usize) -> bool,
    ) -> Result<Self, RuntimeError> {
        let mut plan = Self::default();
        for (index, event) in events.iter().enumerate() {
            let row = &event["admission"];
            if row["status"] != "parsed" {
                return Err(RuntimeError::message(
                    "Course audio requires admitted track events",
                ));
            }
            if let Some(name) = row["effect"]["soundName"]
                .as_str()
                .filter(|name| !name.is_empty() && has_effect(index))
            {
                let kind = row["effect"]["soundType"].as_f64().unwrap_or(-1.);
                let distance = row["effect"]["distance"].as_f64().unwrap_or(-1.);
                if process_fx::events::has_sound(kind, distance) {
                    let clip = plan.request(name, &[EVENT, SURROUND], &["ogg", "wav", "flac"])?;
                    plan.event_sounds.push((index as u32, clip));
                }
            }
            if let Some(config) = row["sound"].as_object() {
                let name = config
                    .get("filename")
                    .and_then(Value::as_str)
                    .ok_or_else(|| RuntimeError::message("Ambient sound filename missing"))?;
                let object = event["renderRootObjectId"]
                    .as_u64()
                    .and_then(|id| u16::try_from(id).ok())
                    .ok_or_else(|| RuntimeError::message("Ambient sound root object missing"))?;
                let clip = plan.request(name, &[SURROUND], &["ogg", "wav", "flac"])?;
                plan.ambient.push(AmbientRequest {
                    location: Location::Node(object),
                    config: row["sound"].clone(),
                    clip,
                });
            }
        }
        if rain_enabled {
            plan.rain = Some(plan.request(&rain_stem(false)?, &[SURROUND], &["ogg"])?);
        }
        Ok(plan)
    }

    pub fn with_placements(
        mut self,
        placements: &[Value],
        rain_volume: Option<f64>,
        rain_on_start: bool,
    ) -> Result<Self, RuntimeError> {
        for row in placements {
            let config = &row["config"];
            let Some(name) = config["filename"].as_str() else {
                continue;
            };
            let Ok(position) = serde_json::from_value(row["position"].clone()) else {
                continue;
            };
            // Optional scene audio must not prevent unrelated track geometry loading.
            let Ok(clip) = self.request(name.trim_end(), &[SURROUND], &["ogg", "wav", "flac"])
            else {
                continue;
            };
            self.ambient.push(AmbientRequest {
                location: Location::Placement(position),
                config: config.clone(),
                clip,
            });
        }
        if let Some(volume) = rain_volume.filter(|_| self.rain.is_some()) {
            let clip = self.request(&rain_stem(true)?, &[SURROUND], &["ogg"])?;
            self.rain_base = Some((clip, volume, rain_on_start));
        }
        Ok(self)
    }

    fn request(
        &mut self,
        name: &str,
        roots: &[&'static str],
        extensions: &'static [&'static str],
    ) -> Result<usize, RuntimeError> {
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', ':', '\0']) {
            return Err(RuntimeError::message("Invalid course sound filename"));
        }
        if let Some(index) = self.sounds.iter().position(|known| {
            known.filename.to_lowercase() == name.to_lowercase()
                && known.roots == roots
                && known.extensions == extensions
        }) {
            return Ok(index);
        }
        let id = self.sounds.len();
        self.sounds.push(CourseSoundRequest {
            filename: name.into(),
            roots: roots.into(),
            extensions,
        });
        Ok(id)
    }

    pub fn sounds(&self) -> &[CourseSoundRequest] {
        &self.sounds
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AmbientAction {
    Stop,
    Update {
        volume: f64,
        pan: Option<f64>,
    },
    Start {
        clip: usize,
        volume: f64,
        pan: Option<f64>,
        looping: bool,
    },
}

#[derive(Debug, Default)]
pub struct CourseAudioFrame {
    pub ambient: Vec<(usize, AmbientAction)>,
    pub events: Vec<EventAudioStart>,
    pub rain: Option<usize>,
    pub rain_base: Option<(usize, f64)>,
}

impl CourseAudioFrame {
    fn apply_weather(
        &mut self,
        route: Option<openkart_simulation::race_driver::RoutePresentation>,
        base: Option<(usize, f64, bool)>,
        reduction: Option<usize>,
        stops: &mut u32,
    ) {
        if let Some((clip, volume, on_start)) = base {
            self.rain_base = route
                .as_ref()
                .and_then(|state| state.rain)
                .unwrap_or(on_start)
                .then_some((clip, volume));
        }
        if let Some(route) = route {
            if route.rain_stops != *stops {
                self.rain = reduction;
                *stops = route.rain_stops;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventAudioStart {
    pub clip: usize,
    pub key: u32,
    pub token: u32,
}

/// Lease for the player's authored course sounds. Call release before disposing the race.
pub struct RaceCourseAudio {
    view: u32,
    session: u32,
    ambient: Option<u32>,
    ambient_clips: Vec<usize>,
    event_owner: Option<u32>,
    event_clips: BTreeMap<u32, usize>,
    rain: Option<usize>,
    rain_base: Option<(usize, f64, bool)>,
    rain_stops: u32,
}

impl RaceCourseAudio {
    /// Bind after the visual event bank. Event triggers come from that same owner,
    /// including triggers delivered during simulation steps without a draw.
    pub fn bind(
        renderer: &mut BevyRenderer,
        view: u32,
        plan: &RaceCourseAudioPlan,
        durations: &[Option<f64>],
        track_scene: u32,
        track_node: impl Fn(u16) -> Option<u32>,
    ) -> Result<Self, RuntimeError> {
        if durations.len() != plan.sounds.len() {
            return Err(RuntimeError::message("Course audio clip coverage mismatch"));
        }
        let mut world = renderer.main_world()?;
        let model = world_scene::get_model(&world, view)
            .ok_or_else(|| RuntimeError::message("Stale course audio view"))?;
        let session = model.session;
        let event_owner = world_scene::track_event_owner(model.instance);
        let mut sounds = Vec::new();
        let mut ambient_clips = Vec::new();
        for row in &plan.ambient {
            let Some(duration) = durations[row.clip] else {
                continue;
            };
            let (position, placement) = match row.location {
                Location::Node(object) => {
                    let node = track_node(object)
                        .ok_or_else(|| RuntimeError::message("Missing ambient sound node"))?;
                    let matrix = scenes::client_matrix(&world, track_scene, node)
                        .ok_or_else(|| RuntimeError::message("Missing ambient sound transform"))?;
                    (
                        [matrix[12] as f64, matrix[13] as f64, matrix[14] as f64],
                        false,
                    )
                }
                Location::Placement(position) => (position, true),
            };
            sounds.push(json!({"config":row.config, "position":position, "duration":duration,"placement":placement}));
            ambient_clips.push(row.clip);
        }
        let ambient = if sounds.is_empty() {
            None
        } else {
            Some(spatial_audio::create(
                &mut world,
                &json!({"kind":"course","sounds":sounds}).to_string(),
            )?)
        };
        let event_clips = (|| {
            let mut clips = BTreeMap::new();
            for &(placement, clip) in &plan.event_sounds {
                if durations[clip].is_none() {
                    continue;
                }
                let owner = event_owner
                    .ok_or_else(|| RuntimeError::message("Missing resident event audio owner"))?;
                let key = process_fx::with_event_audio(&mut world, owner, |state| {
                    state.resident_audio_bind(placement)
                })?;
                clips.insert(key, clip);
            }
            Ok::<_, RuntimeError>(clips)
        })();
        let event_clips = match event_clips {
            Ok(clips) => clips,
            Err(err) => {
                if let Some(id) = ambient {
                    spatial_audio::control(&mut world, id, 2)?;
                }
                return Err(err);
            }
        };
        let rain_stops =
            race_lifecycle::route_presentation(&world, session).map_or(0, |state| state.rain_stops);
        Ok(Self {
            view,
            session,
            ambient,
            ambient_clips,
            event_owner,
            event_clips,
            rain_stops,
            rain_base: plan
                .rain_base
                .filter(|(index, _, _)| durations[*index].is_some()),
            rain: plan.rain.filter(|index| durations[*index].is_some()),
        })
    }

    pub fn ambient_slots(&self) -> usize {
        self.ambient_clips.len()
    }

    /// Listener position and right axis are both in render coordinates.
    pub fn frame(
        &mut self,
        renderer: &mut BevyRenderer,
        time: f64,
        [x, y, z]: [f64; 3],
        right: [f64; 3],
        playing: &[bool],
    ) -> Result<CourseAudioFrame, RuntimeError> {
        let mut world = renderer.main_world()?;
        if !world_scene::get_model(&world, self.view)
            .is_some_and(|view| view.session == self.session)
            || playing.len() != self.ambient_clips.len()
        {
            return Err(RuntimeError::message(
                "Stale course audio binding or ambient player shape",
            ));
        }
        let mut frame = CourseAudioFrame::default();
        if !self.event_clips.is_empty() {
            let owner = self.event_owner.unwrap();
            let pending = process_fx::with_event_audio(&mut world, owner, |state| {
                state.resident_audio_frame()
            })?;
            for (key, token) in pending {
                let clip = self
                    .event_clips
                    .get(&key)
                    .copied()
                    .ok_or_else(|| RuntimeError::message("Missing event audio clip binding"))?;
                frame.events.push(EventAudioStart { clip, key, token });
            }
        }
        if let Some(id) = self.ambient {
            let mut input = vec![time, x, y, z, 0., 0., 0., 1.];
            input.extend(playing.iter().map(|&on| f64::from(on)));
            let rows = spatial_audio::update_with_right(&mut world, id, &input, Some(right))?;
            for row in rows.chunks_exact(7) {
                let slot = row[0] as usize;
                let volume = row[2];
                let pan = (row[6] != 0.).then_some(row[3]);
                let action = match row[1] as u32 {
                    0 => AmbientAction::Stop,
                    1 => AmbientAction::Update { volume, pan },
                    2 => AmbientAction::Start {
                        clip: self.ambient_clips[slot],
                        pan,
                        looping: row[4] != 0.,
                        volume,
                    },
                    _ => return Err(RuntimeError::message("Unknown ambient audio action")),
                };
                frame.ambient.push((slot, action));
            }
        }
        frame.apply_weather(
            race_lifecycle::route_presentation(&world, self.session),
            self.rain_base,
            self.rain,
            &mut self.rain_stops,
        );
        Ok(frame)
    }

    pub fn acknowledge_ambient(
        &self,
        renderer: &mut BevyRenderer,
        failed: Option<u32>,
    ) -> Result<(), RuntimeError> {
        if let Some(id) = self.ambient {
            spatial_audio::acknowledge(
                &mut *renderer.main_world()?,
                id,
                failed.unwrap_or(u32::MAX),
                failed.is_none(),
            )?;
        }
        Ok(())
    }

    pub fn event_ended(
        &self,
        renderer: &mut BevyRenderer,
        play: EventAudioStart,
    ) -> Result<(), RuntimeError> {
        let owner = self
            .event_owner
            .ok_or_else(|| RuntimeError::message("Course event audio has no owner"))?;
        process_fx::command(
            &mut *renderer.main_world()?,
            owner,
            45,
            &[play.key.into(), play.token.into()],
            "",
        )?;
        Ok(())
    }

    pub fn stop(&mut self, renderer: &mut BevyRenderer, reset: bool) -> Result<(), RuntimeError> {
        let mut world = renderer.main_world()?;
        if let Some(owner) = self.event_owner {
            process_fx::with_event_audio(&mut world, owner, |state| {
                state.resident_audio_stop();
                Ok(())
            })?;
        }
        if let Some(id) = self.ambient {
            spatial_audio::control(&mut world, id, u32::from(reset))?;
        }
        self.rain_stops = race_lifecycle::route_presentation(&world, self.session)
            .map_or(0, |state| state.rain_stops);
        Ok(())
    }

    pub fn release(mut self, renderer: &mut BevyRenderer) -> Result<(), RuntimeError> {
        self.stop(renderer, true)?;
        if let Some(id) = self.ambient {
            spatial_audio::control(&mut *renderer.main_world()?, id, 2)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_av_rejects_f32_overflow() {
        let mut world = bevy::prelude::World::new();
        let input = json!({"kind":"course","sounds":[{"placement":true,"position":[10.,0.,0.],"duration":1.,
            "config":{"maxRadius":5.,"minRadius":1e40,"maxVolume":1e40,"minVolume":0.,"spacing":0.,
            "timeLineOffset":-1.,"timeLine":[],"panning":true}}]});
        assert!(spatial_audio::create(&mut world, &input.to_string()).is_err());
    }

    #[test]
    fn placement_av_rain_follows_shelter_and_reduces_once() {
        let mut route = openkart_simulation::race_driver::RoutePresentation::default();
        let mut stops = 0;
        let mut step = |tag: &str, on_start| {
            route.accept_tag(tag);
            let mut frame = CourseAudioFrame::default();
            frame.apply_weather(Some(route), Some((1, 0.5, on_start)), Some(2), &mut stops);
            (frame.rain_base, frame.rain)
        };
        assert_eq!(step("", false), (None, None));
        assert_eq!(step("", true), (Some((1, 0.5)), None));
        assert_eq!(step("norain:in:next", true), (None, Some(2)));
        assert_eq!(step("", true), (None, None));
        assert_eq!(step("norain:out:next", true), (Some((1, 0.5)), None));
    }

    #[test]
    fn placement_av_reuses_clips_and_keeps_rain_independent() {
        let placement = json!({"position":[1.,2.,3.],"config":{"filename":"loop "}});
        let plan = RaceCourseAudioPlan::from_admission(&[], true)
            .unwrap()
            .with_placements(&[placement.clone(), placement], Some(0.5), true)
            .unwrap();
        assert_eq!(plan.sounds.len(), 3);
        assert_eq!(plan.ambient.len(), 2);
        assert_eq!(plan.sounds[plan.ambient[0].clip].filename, "loop");
        assert_eq!(plan.ambient[0].clip, plan.ambient[1].clip);
        let (base, volume, on_start) = plan.rain_base.unwrap();
        assert_ne!(Some(base), plan.rain);
        assert_eq!((volume, on_start), (0.5, true));
        assert!(plan.sounds[base]
            .resolve::<()>(|_| Ok(None))
            .unwrap()
            .is_none());
        let dry = RaceCourseAudioPlan::from_admission(&[], false)
            .unwrap()
            .with_placements(&[], Some(1.), true)
            .unwrap();
        assert!(dry.sounds.is_empty());
    }

    #[test]
    fn placement_av_mixed_sources_pan_schedule_reset_and_release() {
        let mut world = bevy::prelude::World::new();
        let sound = |placement: bool, timeline: Vec<f64>| {
            json!({"placement":placement,"position":[10.,20.,30.],"duration":1.,
            "config":{"maxRadius":5.,"minRadius":25.,"maxVolume":1.,"minVolume":0.,"spacing":0.,
            "timeLineOffset":-1.,"timeLine":timeline,"panning":placement}})
        };
        let id = spatial_audio::create(
            &mut world,
            &json!({"kind":"course","sounds":[
                sound(false,vec![]),sound(true,vec![]),sound(true,vec![200.,500.])
            ]})
            .to_string(),
        )
        .unwrap();
        let step = |world: &mut bevy::prelude::World, time, x, axis| {
            let commands = spatial_audio::update_with_right(
                world,
                id,
                &[time, x, 30., -20., 0., 0., 0., 1., 0., 0., 0.],
                Some([axis, 0., 0.]),
            )
            .unwrap();
            spatial_audio::acknowledge(world, id, u32::MAX, true).unwrap();
            commands
        };
        let first = step(&mut world, 100., 5., 1.);
        assert_eq!(first.len(), 14);
        assert_eq!(first[..5], [0., 2., 1., 0., 1.]);
        assert_eq!(first[7..12], [1., 2., 1., 1., 1.]);
        let next = step(&mut world, 200., 5., -1.);
        assert_eq!(next[7..12], [1., 1., 1., -1., 1.]);
        assert_eq!(next[14..19], [2., 2., 1., -1., 0.]);
        assert_eq!(step(&mut world, 300., 50., 1.)[8], 0.);
        assert_eq!(step(&mut world, 400., 5., 1.)[8], 2.);
        spatial_audio::control(&mut world, id, 1).unwrap();
        assert_eq!(step(&mut world, 100., 5., 1.), first);
        spatial_audio::control(&mut world, id, 2).unwrap();
        assert_eq!(spatial_audio::count(&world), 0);
    }

    #[test]
    fn ambient_route_sound_starts_at_range_updates_and_releases() {
        let mut world = bevy::prelude::World::new();
        let id = spatial_audio::create(
            &mut world,
            &json!({"kind":"ambient","sounds":[{
                "position":[10.,20.,30.], "duration":2.,
                "config":{"filename":"loop","maxRadius":5.,"minRadius":25.,
                    "maxVolume":1.,"minVolume":0.,"spacing":0.,"timeLineOffset":-1.,
                    "timeLine":[],"panning":false}
            }]})
            .to_string(),
        )
        .unwrap();
        let observe = |world: &mut bevy::prelude::World, time, distance, playing| {
            spatial_audio::update(
                world,
                id,
                &[time, 10. + distance, 20., 30., 0., 0., 0., 1., playing],
            )
            .unwrap()
        };
        assert_eq!(
            observe(&mut world, 100., 30., 0.)[..5],
            [0., 0., 0., 0., 0.]
        );
        spatial_audio::acknowledge(&mut world, id, u32::MAX, true).unwrap();
        assert_eq!(observe(&mut world, 200., 0., 0.)[..5], [0., 2., 1., 0., 1.]);
        spatial_audio::acknowledge(&mut world, id, u32::MAX, true).unwrap();
        assert!(observe(&mut world, 299., 15., 1.).is_empty());
        assert_eq!(
            observe(&mut world, 300., 15., 1.)[..5],
            [0., 1., 0.5, 0., 1.]
        );
        spatial_audio::acknowledge(&mut world, id, u32::MAX, true).unwrap();
        assert_eq!(
            observe(&mut world, 400., 30., 1.)[..5],
            [0., 0., 0., 0., 0.]
        );
        spatial_audio::acknowledge(&mut world, id, u32::MAX, true).unwrap();
        spatial_audio::control(&mut world, id, 2).unwrap();
        assert_eq!(spatial_audio::count(&world), 0);
        assert!(spatial_audio::update(&mut world, id, &[0.; 9]).is_err());
    }

    #[test]
    fn course_sounds_choose_event_first_and_guard_ambiguous_sources() {
        let effect = |distance| {
            json!({"admission":{"status":"parsed","effect":{
                "soundName":"Cue","soundType":2,"distance":distance,
            }}})
        };
        let plan =
            RaceCourseAudioPlan::from_admission(&[effect(-1), effect(1), effect(2)], true).unwrap();
        assert_eq!(plan.event_sounds, [(1, 0), (2, 0)]);
        assert_eq!(plan.sounds().len(), 2);
        let rain = &plan.sounds()[plan.rain.unwrap()];
        assert_eq!(
            rain.resolve(|_| Ok(Some(()))).unwrap().unwrap().0,
            "sound_/fx/surround/비소리작아짐.ogg"
        );
        let request = &plan.sounds()[0];
        let file = request
            .resolve(|path| Ok(path.ends_with("/Cue.wav").then_some(())))
            .unwrap()
            .unwrap();
        assert_eq!(file.0, "item/eventObject/Cue.wav");
        assert!(request
            .resolve(|_| Ok(Some(())))
            .unwrap_err()
            .contains("multiple"));
        let file = request
            .resolve(
                |path| Ok((path.starts_with(SURROUND) && path.ends_with(".ogg")).then_some(())),
            )
            .unwrap()
            .unwrap();
        assert_eq!(file.0, "sound_/fx/surround/Cue.ogg");
    }
}
