//! Player-attached visual templates for admitted track event capabilities.
use crate::{
    process_fx, resources::ResourceAsset, world_scene, BevyRenderer, RuntimeError, RuntimeErrorExt,
};
use serde::Deserialize;
use serde_json::Value;

pub const TRACK_EVENT_TEXTURE_ROOT: &str = "item/eventObject";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Effect {
    model: String,
    sound_name: String,
    sound_type: f64,
    tick_ms: f64,
    distance: f64,
}

/// Placement order matches the index assigned to the existing Driver's track event.
pub struct RaceTrackEventPlan {
    effects: Vec<Option<Effect>>,
    paths: Vec<String>,
}

impl RaceTrackEventPlan {
    pub fn from_admission(events: &[Value]) -> Result<Self, RuntimeError> {
        let mut models = std::collections::BTreeSet::new();
        let mut paths = Vec::new();
        let effects = events
            .iter()
            .map(|event| {
                if event["admission"]["status"] != "parsed" {
                    return Err(RuntimeError::message(
                        "Track event effect requires parsed admission",
                    ));
                }
                let row = &event["admission"]["effect"];
                let Some(effect) = serde_json::from_value::<Option<Effect>>(row.clone())
                    .map_err(|err| err.to_string())?
                else {
                    return Ok(None);
                };
                let model = &effect.model;
                if model.is_empty()
                    || model == "."
                    || model == ".."
                    || model.contains(['/', '\\', ':', '\0'])
                {
                    return Err(RuntimeError::message("Invalid track event model stem"));
                }
                if models.insert(process_fx::events::key(model)) {
                    paths.push(process_fx::events::model_path(model));
                }
                Ok(Some(effect))
            })
            .collect::<Result<Vec<_>, RuntimeError>>()?;
        Ok(Self { effects, paths })
    }

    pub fn paths(&self) -> &[String] {
        &self.paths
    }

    /// Keep authored placement indices when an optional effect has no model.
    /// Standalone course sounds and the event's vehicle response are independent.
    pub fn omit_missing_templates(&mut self, missing: &std::collections::BTreeSet<String>) {
        self.paths.retain(|path| !missing.contains(path));
        let missing: std::collections::BTreeSet<_> = missing
            .iter()
            .map(|path| process_fx::events::key(path))
            .collect();
        for effect in &mut self.effects {
            if effect.as_ref().is_some_and(|effect| {
                missing.contains(&process_fx::events::key(&process_fx::events::model_path(
                    &effect.model,
                )))
            }) {
                *effect = None;
            }
        }
    }

    pub fn has_effect(&self, placement: usize) -> bool {
        self.effects.get(placement).is_some_and(Option::is_some)
    }
}

pub struct TrackEventTemplate<'a> {
    pub asset: &'a ResourceAsset,
    pub textures: &'a [f64],
}

pub struct RaceTrackEventBank {
    view: u32,
    plan: RaceTrackEventPlan,
    sources: Vec<u32>,
}

impl BevyRenderer {
    /// Stage templates in paths() order before adding the driver. The view owns
    /// their raw scenes and the existing event scheduler clones them as needed.
    pub fn map_race_event_templates(
        &mut self,
        view: u32,
        plan: RaceTrackEventPlan,
        templates: &[TrackEventTemplate<'_>],
    ) -> Result<RaceTrackEventBank, RuntimeError> {
        if templates.len() != plan.paths.len() {
            return Err(RuntimeError::message(
                "Track event template coverage missing",
            ));
        }
        let mut world = self.main_world()?;
        let mut sources = Vec::with_capacity(templates.len());
        let client_to_actor = [
            1., 0., 0., 0., 0., 0., -1., 0., 0., 1., 0., 0., 0., 0., 0., 1., 0.,
        ];
        for (template, path) in templates.iter().zip(plan.paths()) {
            let source = world_scene::get_model(&world, view)
                .ok_or_else(|| RuntimeError::message("Stale event view"))?
                .instance
                .sources
                .len();
            world_scene::raw_source(
                &mut world,
                view,
                template.asset,
                &client_to_actor,
                template.textures,
            )
            .map_err(|error| format!("{path}: {error}"))?;
            sources.push(source as u32);
        }
        Ok(RaceTrackEventBank {
            view,
            plan,
            sources,
        })
    }

    /// Bind to the local actor's presentation root. The resident renderer then
    /// consumes authored Driver triggers and expiry without host redispatch.
    pub fn map_race_event_bank(
        &mut self,
        bank: RaceTrackEventBank,
        mount: u32,
    ) -> Result<(), RuntimeError> {
        if bank.sources.is_empty() {
            return Ok(());
        }
        let mut world = self.main_world()?;
        let owner = process_fx::create(&mut world, "event-effects", &[], "resident-visuals")?;
        let result = (|| {
            let mut effects = Vec::with_capacity(bank.plan.effects.len());
            for event in &bank.plan.effects {
                let id = if let Some(event) = event {
                    process_fx::command(
                        &mut world,
                        owner,
                        0,
                        &[event.sound_type, event.tick_ms, event.distance],
                        &serde_json::json!({"model":event.model,"soundName":event.sound_name})
                            .to_string(),
                    )?[0]
                } else {
                    0.
                };
                effects.push(id);
            }
            let template_ids = std::iter::once(1.)
                .chain(effects.iter().copied().filter(|&id| id != 0.))
                .collect::<Vec<_>>();
            let rows = process_fx::command(&mut world, owner, 1, &template_ids, "")?;
            if rows.len() != bank.sources.len() * 3 {
                return Err(RuntimeError::message("Track event template order mismatch"));
            }
            let mut bindings = Vec::new();
            for (row, source) in rows.chunks_exact(3).zip(bank.sources) {
                let template = row[0];
                process_fx::command(&mut world, owner, 4, &[template], "")?;
                bindings.extend([template as u32, source, 0, mount]);
            }
            process_fx::command(&mut world, owner, 29, &effects, "")?;
            world_scene::event_sources(&mut world, bank.view, owner, &bindings)
        })();
        if result.is_ok() {
            world_scene::get_native_model_mut(&mut world, bank.view)
                .unwrap()
                .instance
                .owned_effects
                .push(owner);
        } else {
            process_fx::drop_owner(&mut world, owner);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn repeated_models_share_a_template_but_keep_driver_placement_order() {
        let event = |model| {
            json!({"admission":{"status":"parsed", "effect":{
            "model":model,"soundName":"","soundType":2.,"distance":-1.,"tickMs":100.}}})
        };
        let plan = RaceTrackEventPlan::from_admission(&[
            event("Charge"),
            json!({"admission":{"status":"parsed"}}),
            event("charge"),
            event("Jump"),
        ])
        .unwrap();
        assert_eq!(
            plan.paths(),
            ["item/eventObject/Charge.1s", "item/eventObject/Jump.1s"]
        );
        assert!(plan.effects[1].is_none());
        assert!(RaceTrackEventPlan::from_admission(&[event("../jump")]).is_err());
    }

    #[test]
    fn track_sweep_missing_event_template_keeps_later_visual_and_audio_slots() {
        let event = |model, sound| {
            json!({"admission":{"status":"parsed", "effect":{
                "model":model,"soundName":sound,"soundType":2.,"distance":1.,"tickMs":100.}}})
        };
        let events = [
            event("Missing", "skipped"),
            event("Visible", "played"),
            event("missing", "skipped"),
        ];
        let mut plan = RaceTrackEventPlan::from_admission(&events).unwrap();
        plan.omit_missing_templates(&["item/eventObject/Missing.1s".to_owned()].into());
        assert_eq!(plan.paths(), ["item/eventObject/Visible.1s"]);
        assert_eq!(
            (0..events.len())
                .map(|index| plan.has_effect(index))
                .collect::<Vec<_>>(),
            [false, true, false]
        );
        let audio = crate::race_course_audio::RaceCourseAudioPlan::from_admission_with_effects(
            &events,
            false,
            |index| plan.has_effect(index),
        )
        .unwrap();
        assert_eq!(audio.sounds().len(), 1);
        assert_eq!(audio.sounds()[0].filename, "played");
    }
}
