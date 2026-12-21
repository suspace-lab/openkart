//! Native authored event-effect pool, observation and sound-dispatch policy.
//! Platform scene builds, attachment calls, and AudioBufferSource nodes remain
//! capabilities. Every mutation follows the original call/acknowledgement phase.
use crate::{RuntimeError, RuntimeErrorExt};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
fn error(s: impl AsRef<str>) -> RuntimeError {
    RuntimeError::message(s.as_ref())
}
fn uint(v: f64) -> u32 {
    if !v.is_finite() {
        0
    } else {
        v.trunc().rem_euclid(4294967296.) as u32
    }
}
fn get(values: &[f64], i: usize) -> f64 {
    values.get(i).copied().unwrap_or(0.)
}
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn json(s: &str) -> Result<Value, RuntimeError> {
    serde_json::from_str(s).map_err(|_| error("Invalid event effect metadata"))
}
pub(crate) fn model_path(model: &str) -> String {
    format!("item/eventObject/{model}.1s")
}

pub(crate) fn key(model: &str) -> String {
    model.to_lowercase()
}
fn prefix(value: &str) -> String {
    let replaced = value.replace('\\', "/");
    replaced
        .strip_prefix("./")
        .unwrap_or(&replaced)
        .trim_matches('/')
        .to_lowercase()
}
pub(crate) fn has_sound(kind: f64, distance: f64) -> bool {
    kind == 0. || kind == 1. || kind == 2. && distance >= 0.
}
fn bytes(value: &str) -> Vec<f64> {
    value.as_bytes().iter().map(|v| *v as f64).collect()
}
#[cfg(test)]
mod delivery_tests {
    use super::*;
    #[test]
    fn invalid_later_driver_row_leaves_both_queues_unchanged() {
        let mut owner = State::default();
        owner.driver_effects = vec![1];
        owner.effects.insert(
            1,
            Effect {
                model: String::new(),
                sound: String::new(),
                sound_key: 0,
                sound_type: 0.,
                tick: 0.,
                distance: 0.,
            },
        );
        assert_eq!(
            owner.enqueue_driver_checked(&[(0, 1.), (9, 2.)], &[]),
            Err("Unknown Driver event effect")
        );
        assert!(owner.driver_triggers.is_empty());
        assert!(owner.driver_expired.is_empty());
        assert_eq!(
            owner.enqueue_driver_checked(&[(0, 1.)], &[9]),
            Err("Unknown Driver event effect")
        );
        assert!(owner.driver_triggers.is_empty());
        assert!(owner.driver_expired.is_empty());
        owner.enqueue_driver_checked(&[(0, 1.)], &[0]).unwrap();
        assert_eq!(owner.driver_triggers, vec![(1, 1.)]);
        assert_eq!(owner.driver_expired, vec![1]);
    }
}
#[derive(Clone)]
struct Effect {
    model: String,
    sound: String,
    sound_key: u32,
    sound_type: f64,
    tick: f64,
    distance: f64,
}
#[derive(Clone)]
struct Template {
    model: String,
    path: String,
    count: usize,
    committed: bool,
    spare: Vec<u32>,
}
#[derive(Clone)]
struct Scene {
    template: u32,
    at: u32,
}
#[derive(Clone)]
struct Active {
    effect: u32,
    scene: u32,
}
#[derive(Clone)]
struct Observed {
    key: String,
    effect: u32,
    scene: u32,
    at: f64,
}
#[derive(Clone)]
pub struct EventSceneFrame {
    pub scene: u32,
    pub template: u32,
    pub at_ms: u32,
}
#[derive(Clone, Default)]
pub(crate) struct State {
    driver_effects: Vec<u32>,
    driver_triggers: Vec<(u32, f64)>,
    driver_expired: Vec<u32>,
    commits: Vec<State>,
    generation: u32,
    plan_error: Option<String>,
    observe_error: Option<String>,
    next_effect: u32,
    next_template: u32,
    next_scene: u32,
    next_build: u32,
    next_sound: u32,
    next_source: u32,
    effects: BTreeMap<u32, Effect>,
    templates: BTreeMap<u32, Template>,
    template_order: Vec<u32>,
    by_model: BTreeMap<String, u32>,
    scenes: BTreeMap<u32, Scene>,
    active: Vec<Active>,
    observed: Vec<Observed>,
    pending: BTreeMap<u32, u32>,
    sound_keys: BTreeMap<String, u32>,
    buffers: BTreeSet<u32>,
    playing: Vec<(u32, u32)>,
    disposed: bool,
    textures_disposed: bool,
    load_failed: bool,
    resident_visuals: bool,
    resident_audio: Vec<u32>,
}
impl State {
    pub(crate) fn bindable(&self) -> Result<(), RuntimeError> {
        if self.disposed {
            Err(error("Event effect owner disposed"))
        } else {
            Ok(())
        }
    }
    pub(crate) fn template_ids(&self) -> Vec<u32> {
        self.template_order.clone()
    }
    pub(crate) fn new() -> Self {
        Self::default()
    }
    pub(crate) fn resident() -> Self {
        Self { resident_visuals: true, ..Self::default() }
    }
    pub(crate) fn resident_audio_bind(&mut self, placement: u32) -> Result<u32, RuntimeError> {
        if !self.resident_visuals {
            return Err(error("Event audio already uses the platform event dispatcher"));
        }
        let id = self.driver_effects.get(placement as usize).copied()
            .ok_or_else(|| error("Event audio placement missing"))?;
        let effect = self.effect(id)?;
        if !has_sound(effect.sound_type, effect.distance) {
            return Err(error("Event placement has no admitted sound"));
        }
        let key = effect.sound_key;
        self.buffers.insert(key);
        Ok(key)
    }
    pub(crate) fn resident_audio_frame(&mut self) -> Result<Vec<(u32, u32)>, RuntimeError> {
        let mut commands = Vec::new();
        for effect in std::mem::take(&mut self.resident_audio) {
            let words = self.command(20, &[effect.into()], "")?;
            if let [key, token] = words.as_slice() {
                self.command(21, &[effect.into(), *token], "")?;
                commands.push((uint(*key), uint(*token)));
            }
        }
        Ok(commands)
    }
    pub(crate) fn resident_audio_stop(&mut self) {
        self.resident_audio.clear();
        self.playing.clear();
    }
    fn effect(&self, id: u32) -> Result<&Effect, RuntimeError> {
        self.effects
            .get(&id)
            .ok_or_else(|| error("Unknown event effect identity"))
    }
    fn template(&self, id: u32) -> Result<&Template, RuntimeError> {
        self.templates
            .get(&id)
            .ok_or_else(|| error("Unknown event effect template"))
    }
    fn available(&self, effect: u32) -> Result<Option<u32>, RuntimeError> {
        let e = self.effect(effect)?;
        Ok(self.by_model.get(&key(&e.model)).copied())
    }
    fn failure(&self) -> Result<(), RuntimeError> {
        if self.load_failed {
            return Err(error("Event effect scene load failed"));
        }
        Ok(())
    }
    fn check_open(&self) -> Result<(), RuntimeError> {
        if self.disposed {
            return Err(error("Event effect owner disposed"));
        }
        self.failure()
    }
    fn take_scene(&mut self, template: u32, observed: bool) -> Result<u32, RuntimeError> {
        let t = self
            .templates
            .get_mut(&template)
            .ok_or_else(|| error("Unknown event effect template"))?;
        t.spare.pop().ok_or_else(|| {
            error(if observed {
                format!("{} observed effect clone pool exhausted", t.path)
            } else {
                format!("{} event effect pool has not been restored", t.path)
            })
        })
    }
    pub(crate) fn active_scenes(&self) -> Vec<EventSceneFrame> {
        self.active
            .iter()
            .filter_map(|a| {
                self.scenes.get(&a.scene).map(|s| EventSceneFrame {
                    scene: a.scene,
                    template: s.template,
                    at_ms: s.at,
                })
            })
            .chain(self.observed.iter().filter_map(|a| {
                self.scenes.get(&a.scene).map(|s| EventSceneFrame {
                    scene: a.scene,
                    template: s.template,
                    at_ms: s.at,
                })
            }))
            .collect()
    }
    pub(crate) fn enqueue_driver(
        &mut self,
        triggers: &[(u32, f64)],
        expired: &[u32],
    ) -> Result<(), RuntimeError> {
        self.enqueue_driver_checked(triggers, expired)
            .map_err(error)
    }
    fn enqueue_driver_checked(
        &mut self,
        triggers: &[(u32, f64)],
        expired: &[u32],
    ) -> Result<(), &'static str> {
        if self.disposed {
            return Err("Event effect owner disposed");
        }
        // Validate the entire batch before mutating either destination. A
        // failed later row can then be retried by the observation outbox.
        let resolve = |id: u32| -> Result<u32, &'static str> {
            let effect = self
                .driver_effects
                .get(id as usize)
                .copied()
                .filter(|id| *id != 0)
                .ok_or("Unknown Driver event effect")?;
            if !self.effects.contains_key(&effect) {
                return Err("Unknown event effect identity");
            }
            Ok(effect)
        };
        for (id, time) in triggers {
            let _ = (resolve(*id)?, time);
        }
        for id in expired {
            resolve(*id)?;
        }
        if self.resident_visuals {
            let triggers = triggers.iter().map(|(id, at)| {
                let effect = resolve(*id)?;
                let template = self.available(effect).map_err(|_| "Unknown event effect identity")?
                    .ok_or("Resident event effect template missing")?;
                Ok((effect, template, *at))
            }).collect::<Result<Vec<_>, &'static str>>()?;
            self.next_scene.checked_add(u32::try_from(triggers.len()).map_err(|_| "Event scene identity budget")?)
                .ok_or("Event scene identity budget")?;
            for (effect, template, at) in triggers {
                self.next_scene += 1;
                let scene = self.next_scene;
                self.scenes.insert(scene, Scene { template, at: uint(at) });
                self.active.push(Active { effect, scene });
                if self.buffers.contains(&self.effects[&effect].sound_key)
                    && !self.resident_audio.contains(&effect)
                {
                    self.resident_audio.push(effect);
                }
            }
            for id in expired {
                let effect = self.driver_effects[*id as usize];
                if let Some(index) = self.active.iter().position(|active| active.effect == effect) {
                    let active = self.active.remove(index);
                    self.scenes.remove(&active.scene);
                }
            }
            return Ok(());
        }
        self.driver_triggers.extend(
            triggers
                .iter()
                .map(|(id, time)| (self.driver_effects[*id as usize], *time)),
        );
        self.driver_expired
            .extend(expired.iter().map(|id| self.driver_effects[*id as usize]));
        Ok(())
    }
    // Optimization note (event-platform-journal): full bounded command checkpoints
    // preserve exact partial progress when platform reset/connect/start throws.
    // A compact reversible delta journal could reduce cloning; NOT_MEASURED.
    // Require sequential host error/order, async completion and owner-release A/B.
    fn checkpoint(&mut self) -> usize {
        let history = std::mem::take(&mut self.commits);
        let snapshot = self.clone();
        self.commits = history;
        let index = self.commits.len();
        self.commits.push(snapshot);
        index
    }
    fn driver_plan(&mut self) -> Result<Vec<f64>, RuntimeError> {
        self.check_open()?;
        if let Some(message) = self.plan_error.take() {
            return Err(error(message));
        }
        if self.driver_triggers.is_empty() && self.driver_expired.is_empty() {
            return Ok(vec![]);
        }
        if !self.commits.is_empty() {
            return Err(error("Unacknowledged event platform command batch"));
        }
        self.generation = self
            .generation
            .checked_add(1)
            .ok_or_else(|| error("Event command generation budget"))?;
        let count = self.driver_triggers.len().min(4);
        let triggers = self.driver_triggers.drain(..count).collect::<Vec<_>>();
        let baseline = self.clone();
        let mut rows = Vec::<[f64; 9]>::new();
        let planned = (|| {
            for (effect, time) in triggers {
                let plan = self.command(7, &[effect as f64, time], "")?;
                if plan.is_empty() {
                    continue;
                }
                let scene = plan[0];
                let template = plan[1];
                let at = plan[2];
                let before = self.checkpoint();
                self.command(8, &[effect as f64, scene, time], "")?;
                let after = self.checkpoint();
                rows.push([
                    1.,
                    scene,
                    effect as f64,
                    template,
                    at,
                    0.,
                    0.,
                    before as f64,
                    after as f64,
                ]);
                let sound = self.command(20, &[effect as f64], "")?;
                if !sound.is_empty() {
                    let before = self.checkpoint();
                    rows.push([
                        2.,
                        scene,
                        effect as f64,
                        template,
                        at,
                        sound[0],
                        sound[1],
                        before as f64,
                        before as f64,
                    ]);
                    self.command(21, &[effect as f64, sound[1]], "")?;
                    let before = self.checkpoint();
                    rows.push([
                        3.,
                        scene,
                        effect as f64,
                        template,
                        at,
                        sound[0],
                        sound[1],
                        before as f64,
                        before as f64,
                    ]);
                }
                let build = self.command(10, &[template], "")?[0];
                let before = self.checkpoint();
                rows.push([
                    4.,
                    scene,
                    effect as f64,
                    template,
                    at,
                    0.,
                    build,
                    before as f64,
                    before as f64,
                ]);
            }
            if self.driver_triggers.is_empty() {
                let count = self.driver_expired.len().min(16);
                let expired = self.driver_expired.drain(..count).collect::<Vec<_>>();
                for effect in expired {
                    let removed = self.command(9, &[effect as f64], "")?;
                    if let Some(scene) = removed.first() {
                        let before = self.checkpoint();
                        rows.push([
                            5.,
                            *scene,
                            effect as f64,
                            0.,
                            0.,
                            0.,
                            0.,
                            before as f64,
                            before as f64,
                        ]);
                    }
                }
            }
            Ok::<_, RuntimeError>(())
        })();
        if let Err(failure) = planned {
            let message = failure.into_message();
            self.driver_triggers.clear();
            if rows.is_empty() {
                self.commits.clear();
                return Err(error(message));
            }
            self.plan_error = Some(message);
        }
        let final_checkpoint = self.checkpoint();
        let more = self.plan_error.is_some()
            || !self.driver_triggers.is_empty()
            || !self.driver_expired.is_empty();
        let mut output = vec![
            self.generation as f64,
            final_checkpoint as f64,
            more as u8 as f64,
        ];
        output.extend(rows.into_iter().flatten());
        let history = std::mem::take(&mut self.commits);
        *self = baseline;
        self.commits = history;
        Ok(output)
    }
    pub(crate) fn command(
        &mut self,
        op: u32,
        values: &[f64],
        source: &str,
    ) -> Result<Vec<f64>, RuntimeError> {
        let v = |i| get(values, i);
        Ok(match op {
            0 => {
                let data = json(source)?;
                let model = text(&data, "model").to_owned();
                let sound = text(&data, "soundName").to_owned();
                let canonical = key(&sound);
                let sound_key = if let Some(id) = self.sound_keys.get(&canonical) {
                    *id
                } else {
                    self.next_sound = self
                        .next_sound
                        .checked_add(1)
                        .ok_or_else(|| error("Event sound identity budget"))?;
                    self.sound_keys.insert(canonical, self.next_sound);
                    self.next_sound
                };
                self.next_effect = self
                    .next_effect
                    .checked_add(1)
                    .ok_or_else(|| error("Event effect identity budget"))?;
                let id = self.next_effect;
                self.effects.insert(
                    id,
                    Effect {
                        model,
                        sound,
                        sound_key,
                        sound_type: v(0),
                        tick: v(1),
                        distance: v(2),
                    },
                );
                vec![id as f64, sound_key as f64]
            }
            1 => {
                let multiplier = v(0);
                let mut counts = Vec::<(String, u32, usize)>::new();
                for id in &values[1..] {
                    let id = uint(*id);
                    let e = self.effect(id)?;
                    let canonical = key(&e.model);
                    if let Some((_, _, count)) = counts.iter_mut().find(|(k, _, _)| k == &canonical)
                    {
                        *count += 1
                    } else {
                        counts.push((canonical, id, 1))
                    }
                }
                let mut out = Vec::new();
                for (_, effect, count) in counts {
                    let model = self.effect(effect)?.model.clone();
                    self.next_template = self
                        .next_template
                        .checked_add(1)
                        .ok_or_else(|| error("Event template identity budget"))?;
                    let id = self.next_template;
                    self.templates.insert(
                        id,
                        Template {
                            model: model.clone(),
                            path: model_path(&model),
                            count: if multiplier.is_finite() && multiplier > 0. {
                                (count as f64 * multiplier).ceil() as usize
                            } else {
                                0
                            },
                            committed: false,
                            spare: vec![],
                        },
                    );
                    out.extend([id as f64, effect as f64, count as f64 * multiplier]);
                }
                out
            }
            2 => {
                let template = uint(v(0));
                let count = v(1);
                let t = self.template(template)?;
                if count > 1. {
                    return Err(error(format!("{} source count is {}", t.path, count)));
                }
                vec![(count == 1.) as u8 as f64, t.count as f64]
            }
            3 => {
                let template = uint(v(0));
                self.template(template)?;
                self.next_scene = self
                    .next_scene
                    .checked_add(1)
                    .ok_or_else(|| error("Event scene identity budget"))?;
                let id = self.next_scene;
                self.scenes.insert(id, Scene { template, at: 0 });
                vec![id as f64]
            }
            4 => {
                let template = uint(v(0));
                let t = self
                    .templates
                    .get_mut(&template)
                    .ok_or_else(|| error("Unknown event effect template"))?;
                t.committed = true;
                let canonical = key(&t.model);
                if !self.by_model.contains_key(&canonical) {
                    self.template_order.push(template)
                } else if let Some(old) = self.by_model.get(&canonical) {
                    if let Some(slot) = self.template_order.iter_mut().find(|id| *id == old) {
                        *slot = template
                    }
                }
                self.by_model.insert(canonical, template);
                vec![]
            }
            5 => {
                let mut names = BTreeSet::new();
                let mut plan = Vec::new();
                for id in values {
                    let id = uint(*id);
                    let e = self.effect(id)?;
                    if self.available(id)?.is_some()
                        && has_sound(e.sound_type, e.distance)
                        && names.insert(e.sound.clone())
                    {
                        plan.push(id as f64)
                    }
                }
                plan
            }
            6 => {
                let id = self.effect(uint(v(0)))?.sound_key;
                self.buffers.insert(id);
                vec![id as f64]
            }
            7 => {
                self.check_open()?;
                let effect = uint(v(0));
                if let Some(template) = self.available(effect)? {
                    let scene = self.take_scene(template, false)?;
                    vec![scene as f64, template as f64, uint(v(1)) as f64]
                } else {
                    vec![]
                }
            }
            8 => {
                let effect = uint(v(0));
                self.effect(effect)?;
                let scene = uint(v(1));
                let s = self
                    .scenes
                    .get_mut(&scene)
                    .ok_or_else(|| error("Unknown event effect scene"))?;
                s.at = uint(v(2));
                self.active.push(Active { effect, scene });
                vec![]
            }
            9 => {
                let effect = uint(v(0));
                if let Some(index) = self.active.iter().position(|a| a.effect == effect) {
                    let active = self.active.remove(index);
                    self.scenes.remove(&active.scene);
                    vec![active.scene as f64]
                } else {
                    vec![]
                }
            }
            10 => {
                let template = uint(v(0));
                self.template(template)?;
                self.next_build = self
                    .next_build
                    .checked_add(1)
                    .ok_or_else(|| error("Event build identity budget"))?;
                self.pending.insert(self.next_build, template);
                vec![self.next_build as f64]
            }
            11 => {
                let build = uint(v(0));
                let template = *self
                    .pending
                    .get(&build)
                    .ok_or_else(|| error("Unknown pending event build"))?;
                let scene = uint(v(1));
                if self.disposed {
                    self.scenes.remove(&scene);
                    vec![1.]
                } else {
                    self.templates
                        .get_mut(&template)
                        .ok_or_else(|| error("Unknown event effect template"))?
                        .spare
                        .push(scene);
                    vec![0.]
                }
            }
            12 => {
                if !self.pending.contains_key(&uint(v(0))) {
                    return Err(error("Unknown pending event build"));
                }
                if !self.disposed {
                    self.load_failed = true;
                }
                vec![(!self.disposed) as u8 as f64]
            }
            13 => {
                self.pending.remove(&uint(v(0)));
                vec![
                    (self.disposed && self.pending.is_empty() && !self.textures_disposed) as u8
                        as f64,
                    (self.disposed && self.pending.is_empty()) as u8 as f64,
                ]
            }
            14 => {
                if self.textures_disposed {
                    vec![0.]
                } else {
                    self.textures_disposed = true;
                    vec![1.]
                }
            }
            15 => {
                let template = uint(v(0));
                let scene = uint(v(1));
                if self
                    .scenes
                    .get(&scene)
                    .is_none_or(|s| s.template != template)
                {
                    return Err(error("Event scene/template identity mismatch"));
                }
                self.templates
                    .get_mut(&template)
                    .ok_or_else(|| error("Unknown event effect template"))?
                    .spare
                    .push(scene);
                vec![]
            }
            16 => self
                .template(uint(v(0)))?
                .spare
                .iter()
                .map(|id| *id as f64)
                .collect(),
            17 => self
                .active
                .iter()
                .flat_map(|a| [a.effect as f64, a.scene as f64])
                .collect(),
            18 => self
                .observed
                .iter()
                .flat_map(|a| {
                    [
                        a.effect as f64,
                        a.scene as f64,
                        self.scenes.get(&a.scene).map(|s| s.template).unwrap_or(0) as f64,
                        a.at,
                        a.key
                            .split(':')
                            .next()
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0) as f64,
                    ]
                })
                .collect(),
            19 => vec![
                self.disposed as u8 as f64,
                self.textures_disposed as u8 as f64,
                self.pending.len() as f64,
            ],
            20 => {
                let e = self.effect(uint(v(0)))?;
                if !has_sound(e.sound_type, e.distance)
                    || !self.buffers.contains(&e.sound_key)
                    || self.playing.iter().any(|(key, _)| *key == e.sound_key)
                {
                    vec![]
                } else {
                    let key = e.sound_key;
                    self.next_source = self
                        .next_source
                        .checked_add(1)
                        .ok_or_else(|| error("Event audio source identity budget"))?;
                    vec![key as f64, self.next_source as f64]
                }
            }
            21 => {
                let effect = uint(v(0));
                let key = self.effect(effect)?.sound_key;
                let token = uint(v(1));
                if let Some((_, current)) = self.playing.iter_mut().find(|(k, _)| *k == key) {
                    *current = token
                } else {
                    self.playing.push((key, token))
                }
                vec![key as f64]
            }
            22 => {
                let key = uint(v(0));
                let token = uint(v(1));
                vec![self.playing.iter().any(|(k, t)| *k == key && *t == token) as u8 as f64]
            }
            23 => self
                .playing
                .iter()
                .flat_map(|(key, token)| [*key as f64, *token as f64])
                .collect(),
            24 => {
                self.playing.clear();
                vec![]
            }
            25 => {
                self.check_open()?;
                let record_time = v(0);
                let display_time = v(1);
                let count = uint(v(2)) as usize;
                if values.len() < 3 + count {
                    return Err(error("Observed event layout"));
                }
                let effects = &values[3..3 + count];
                let observations = &values[3 + count..];
                if observations.len() % 2 != 0 {
                    return Err(error("Observed event layout"));
                }
                let mut desired = Vec::<(String, u32, f64)>::new();
                for entry in observations.chunks_exact(2) {
                    if !entry[0].is_finite() || entry[0] < 0. || entry[0].fract() != 0. {
                        return Err(error("Unknown observed track event"));
                    }
                    let index = entry[0] as usize;
                    let effect = effects
                        .get(index)
                        .copied()
                        .map(uint)
                        .filter(|id| *id != 0)
                        .ok_or_else(|| error("Unknown observed track event"))?;
                    let data = self.effect(effect)?;
                    let at = record_time - entry[1];
                    if display_time >= at && display_time <= at + data.tick {
                        let key = format!("{}:{}", index, ryu_js::Buffer::new().format(at));
                        if let Some(row) = desired.iter_mut().find(|(k, _, _)| k == &key) {
                            row.1 = effect;
                            row.2 = at
                        } else {
                            desired.push((key, effect, at))
                        }
                    }
                }
                if !self.commits.is_empty() {
                    return Err(error("Unacknowledged event platform command batch"));
                }
                self.generation = self
                    .generation
                    .checked_add(1)
                    .ok_or_else(|| error("Event command generation budget"))?;
                let baseline = self.clone();
                let mut rows = Vec::<[f64; 6]>::new();
                let planned = (|| {
                    let mut index = 0;
                    while index < self.observed.len() {
                        if desired
                            .iter()
                            .any(|(key, _, _)| key == &self.observed[index].key)
                        {
                            index += 1;
                            continue;
                        }
                        let before = self.checkpoint();
                        let old = self.observed.remove(index);
                        if let Some(scene) = self.scenes.get(&old.scene) {
                            self.templates
                                .get_mut(&scene.template)
                                .ok_or_else(|| error("Unknown event effect template"))?
                                .spare
                                .push(old.scene);
                        }
                        let after = self.checkpoint();
                        rows.push([0., old.scene as f64, 0., 0., before as f64, after as f64]);
                    }
                    for (key, effect, at) in desired {
                        if self.observed.iter().any(|a| a.key == key) {
                            continue;
                        }
                        let Some(template) = self.available(effect)? else {
                            continue;
                        };
                        let scene = self.take_scene(template, true)?;
                        let before = self.checkpoint();
                        self.scenes.get_mut(&scene).unwrap().at = uint(at);
                        self.observed.push(Observed {
                            key,
                            effect,
                            scene,
                            at,
                        });
                        let after = self.checkpoint();
                        rows.push([
                            1.,
                            scene as f64,
                            effect as f64,
                            uint(at) as f64,
                            before as f64,
                            after as f64,
                        ]);
                    }
                    Ok::<_, RuntimeError>(())
                })();
                if let Err(failure) = planned {
                    let message = failure.into_message();
                    if rows.is_empty() {
                        *self = baseline;
                        return Err(error(message));
                    }
                    self.observe_error = Some(message);
                }
                let final_checkpoint = self.checkpoint();
                let mut out = vec![self.generation as f64, final_checkpoint as f64];
                out.extend(rows.into_iter().flatten());
                let history = std::mem::take(&mut self.commits);
                *self = baseline;
                self.commits = history;
                out
            }
            26 => {
                let mut out = Vec::new();
                for old in self.observed.drain(..) {
                    if let Some(scene) = self.scenes.get(&old.scene) {
                        self.templates
                            .get_mut(&scene.template)
                            .ok_or_else(|| error("Unknown event effect template"))?
                            .spare
                            .push(old.scene);
                    }
                    out.push(old.scene as f64)
                }
                out
            }
            27 => {
                if self.disposed {
                    vec![0.]
                } else {
                    self.disposed = true;
                    vec![1.]
                }
            }
            28 => {
                let mut ids = self.active.iter().map(|a| a.scene).collect::<Vec<_>>();
                for template in self.templates.values() {
                    ids.extend(template.spare.iter().copied());
                }
                let mut seen = ids.iter().copied().collect::<BTreeSet<_>>();
                for id in self.scenes.keys() {
                    if seen.insert(*id) {
                        ids.push(*id)
                    }
                }
                self.active.clear();
                self.by_model.clear();
                self.template_order.clear();
                self.templates.clear();
                self.scenes.clear();
                vec![self.pending.is_empty() as u8 as f64]
                    .into_iter()
                    .chain(ids.into_iter().map(|id| id as f64))
                    .collect()
            }
            29 => {
                self.driver_effects = values.iter().map(|id| uint(*id)).collect();
                for id in &self.driver_effects {
                    if *id != 0 {
                        self.effect(*id)?;
                    }
                }
                vec![]
            }
            40 => return self.driver_plan(),
            41 => {
                if uint(v(0)) != self.generation {
                    return Err(error("Stale event command checkpoint"));
                }
                let index = uint(v(1)) as usize;
                let mut state = self
                    .commits
                    .get(index)
                    .cloned()
                    .ok_or_else(|| error("Invalid event command checkpoint"))?;
                state.commits = std::mem::take(&mut self.commits);
                *self = state;
                vec![]
            }
            42 => {
                if uint(v(0)) != self.generation {
                    return Err(error("Stale event command checkpoint"));
                }
                self.commits.clear();
                if v(1) != 0. {
                    self.driver_triggers.clear();
                    self.plan_error = None;
                }
                vec![]
            }
            44 => {
                if uint(v(0)) != self.generation {
                    return Err(error("Stale event command checkpoint"));
                }
                self.commits.clear();
                let failure = self.observe_error.take();
                if v(1) == 0. {
                    if let Some(message) = failure {
                        return Err(error(message));
                    }
                }
                vec![]
            }
            45 => {
                let key = uint(v(0));
                let token = uint(v(1));
                if let Some(index) = self
                    .playing
                    .iter()
                    .position(|(k, t)| *k == key && *t == token)
                {
                    self.playing.remove(index);
                }
                vec![]
            }
            _ => return Err(error("Unknown event effect operation")),
        })
    }
}
pub(crate) fn compute(op: u32, values: &[f64], source: &str) -> Result<Vec<f64>, RuntimeError> {
    let v = |i| get(values, i);
    Ok(match op {
        110 => {
            let data = json(source)?;
            let result = if text(&data, "op") == "normalize" {
                prefix(text(&data, "text"))
            } else {
                key(text(&data, "text"))
            };
            bytes(&result)
        }
        111 => vec![has_sound(v(0), v(1)) as u8 as f64],
        112 => {
            let data = json(source)?;
            let models = data
                .as_array()
                .ok_or_else(|| error("Invalid event model list"))?;
            let mut counts = Vec::<(String, usize, usize)>::new();
            for (i, m) in models.iter().enumerate() {
                let k = key(m.as_str().unwrap_or(""));
                if let Some((_, _, n)) = counts.iter_mut().find(|(s, _, _)| s == &k) {
                    *n += 1
                } else {
                    counts.push((k, i, 1))
                }
            }
            counts
                .into_iter()
                .flat_map(|(_, i, n)| [i as f64, n as f64])
                .collect()
        }
        113 => {
            let root = if v(0) == 0. {
                "item/eventObject"
            } else {
                "sound_/fx/surround"
            };
            if v(1) > 1. {
                return Err(error(format!(
                    "{}/{} sound source count is {}",
                    root,
                    source,
                    v(1)
                )));
            }
            vec![(v(1) == 1.) as u8 as f64]
        }
        114 => {
            let data = json(source)?;
            if text(&data, "kind") == "track" && prefix(text(&data, "prefix")) == "item/eventobject"
            {
                vec![1.]
            } else {
                let name = data["name"].as_str().unwrap_or("<unnamed>");
                vec![0.]
                    .into_iter()
                    .chain(bytes(&format!(
                        "{} escaped the item/eventObject source",
                        name
                    )))
                    .collect()
            }
        }
        _ => return Err(error("Unknown event effect metadata operation")),
    })
}

#[cfg(test)]
mod resident_tests {
    use super::*;

    #[test]
    fn driver_triggers_publish_resident_frames_once_and_expiry_removes_them() {
        let mut owner = State::resident();
        let effect = owner.command(0, &[2., 300., -1.], r#"{"model":"jump","soundName":""}"#).unwrap()[0];
        let template = owner.command(1, &[1., effect], "").unwrap()[0];
        owner.command(4, &[template], "").unwrap();
        owner.command(29, &[0., effect], "").unwrap();
        assert!(owner.active_scenes().is_empty());
        assert!(owner.enqueue_driver(&[(1, 20.), (0, 30.)], &[]).is_err());
        assert!(owner.active_scenes().is_empty());
        owner.enqueue_driver(&[(1, 20.), (1, 25.)], &[]).unwrap();
        let active = owner.active_scenes();
        assert_eq!(active.len(), 2);
        assert_ne!(active[0].scene, active[1].scene);
        assert_eq!(active[0].template, template as u32);
        assert_eq!([active[0].at_ms, active[1].at_ms], [20, 25]);
        assert!(owner.command(40, &[], "").unwrap().is_empty());
        owner.enqueue_driver(&[], &[1]).unwrap();
        assert_eq!(owner.active_scenes()[0].scene, active[1].scene);
        owner.enqueue_driver(&[], &[1]).unwrap();
        assert!(owner.active_scenes().is_empty());
    }

    #[test]
    fn one_driver_trigger_owns_visuals_and_one_audio_source_until_completion() {
        let mut owner = State::resident();
        let effect = owner.command(0, &[2., 300., 1.], r#"{"model":"jump","soundName":"Cue"}"#).unwrap()[0];
        let template = owner.command(1, &[1., effect], "").unwrap()[0];
        owner.command(4, &[template], "").unwrap();
        owner.command(29, &[effect], "").unwrap();
        let key = owner.resident_audio_bind(0).unwrap();
        owner.enqueue_driver(&[(0, 10.), (0, 15.)], &[]).unwrap();
        assert_eq!(owner.active_scenes().len(), 2);
        let plays = owner.resident_audio_frame().unwrap();
        assert_eq!(plays.len(), 1);
        let (actual, token) = plays[0];
        assert_eq!(actual, key);
        owner.enqueue_driver(&[(0, 20.)], &[0]).unwrap();
        assert!(owner.resident_audio_frame().unwrap().is_empty());
        owner.command(45, &[key.into(), token.into()], "").unwrap();
        owner.enqueue_driver(&[(0, 30.)], &[]).unwrap();
        assert_ne!(owner.resident_audio_frame().unwrap()[0].1, token);
        owner.resident_audio_stop();
        assert_eq!(owner.active_scenes().len(), 3);
        assert!(owner.resident_audio_frame().unwrap().is_empty());
    }
}
