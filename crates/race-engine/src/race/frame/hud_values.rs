//! HUD facts are projected from the resident Kart, never host runtime mirrors.
use openkart_simulation::app_runtime::{
    number_word,
    physics::{BoosterHudEvent, ChargerPresentation},
};
use serde_json::{json, Value};
fn f(v: f64) -> f64 {
    v as f32 as f64
}
pub(super) struct TachometerValues {
    pub display_speed: f64,
    pub layer_threshold: f64,
    pub inc_gauge: bool,
    pub draft_on: bool,
    pub state_code: f64,
    pub animation_state: f64,
    pub dual_booster_mode: f64,
    pub dual_booster_state: f64,
    pub drift_max_gauge: f64,
    pub team_settled_at_ms: f64,
    pub collision_crash: bool,
    pub collision_charging: bool,
    pub collision_timer_enabled: bool,
    pub collision_anchor_ms: f64,
    pub refill_anchor_ms: f64,
    pub cooldown_ms: f64,
    pub exceed_active: bool,
    pub exceed_usable: bool,
    pub exceed_usable_threshold_ratio: f64,
    pub exceed_full: bool,
    pub charger_count: f64,
    pub charger_capacity: f64,
    pub charger_active: bool,
    pub charger_duration_ms: f64,
    pub normal_booster: Option<(f64, f64)>,
}

impl TachometerValues {
    pub(super) fn compute(
        a: &[f64],
        flags: &[u8],
        draft_on: bool,
        charger: ChargerPresentation,
        normal_booster: Option<(f64, f64)>,
    ) -> Self {
        let n = |slot: usize| a[32 + slot];
        let flag = |slot: usize| flags[slot] != 0;
        let length = f(a[301]);
        Self {
            display_speed: n(57),
            layer_threshold: a[300],
            inc_gauge: flag(7),
            draft_on,
            state_code: n(35),
            animation_state: n(50),
            dual_booster_mode: n(37),
            dual_booster_state: n(38),
            drift_max_gauge: a[292],
            team_settled_at_ms: number_word(n(83)) as f64,
            collision_crash: f(n(57)) >= f(a[276]),
            collision_charging: n(15) != 0. && n(13) == 0.,
            collision_timer_enabled: f(n(12)) > 0.,
            collision_anchor_ms: number_word(n(15)) as f64,
            refill_anchor_ms: number_word(n(13)) as f64,
            cooldown_ms: number_word(a[320]) as f64,
            exceed_active: flag(6),
            exceed_usable: f(n(7)) >= f(a[314]),
            exceed_usable_threshold_ratio: if length == 0. {
                0.
            } else {
                f(f(a[314]) / length).clamp(0., 1.)
            },
            exceed_full: f(n(7)) == length,
            charger_count: number_word(n(48)) as f64,
            charger_capacity: number_word(a[323]) as f64,
            charger_active: charger.active,
            charger_duration_ms: charger.duration,
            normal_booster,
        }
    }

    pub(super) fn to_json(&self) -> Value {
        json!({
            "speed":{"displaySpeed":self.display_speed,"layerThreshold":self.layer_threshold},
            "incGauge":self.inc_gauge,"draftOn":self.draft_on,
            "stateCode":self.state_code,"animationState":self.animation_state,
            "dualBoosterMode":self.dual_booster_mode,"dualBoosterState":self.dual_booster_state,
            "driftMaxGauge":self.drift_max_gauge,"teamSettledAtMs":self.team_settled_at_ms as u32,
            "collision":{"crash":self.collision_crash,"charging":self.collision_charging,
                "timerEnabled":self.collision_timer_enabled,"collisionAnchorMs":self.collision_anchor_ms as u32,
                "refillAnchorMs":self.refill_anchor_ms as u32,"cooldownMs":self.cooldown_ms as u32},
            "exceed":{"active":self.exceed_active,"usable":self.exceed_usable,
                "usableThresholdRatio":self.exceed_usable_threshold_ratio,
                "full":self.exceed_full},
            "charger":{"count":self.charger_count as u32,"capacity":self.charger_capacity as u32,"active":self.charger_active,
                "durationMs":self.charger_duration_ms},
            "normalBooster":match self.normal_booster {
                Some((at_ms, duration_ms)) => json!({"atMs":at_ms as u32,"durationMs":duration_ms}),
                None => Value::Null,
            }
        })
    }
}

pub(super) fn project(
    a: &[f64],
    flags: &[u8],
    draft_on: bool,
    charger: ChargerPresentation,
    booster: Option<BoosterHudEvent>,
) -> Value {
    let normal = booster.and_then(|event| {
        event
            .duration_ms
            .map(|duration| (f64::from(event.at_ms), f64::from(duration)))
    });
    let mut hud = TachometerValues::compute(a, flags, draft_on, charger, normal).to_json();
    if let Some(event) = booster {
        hud["boosterHudEvent"] = json!({
            "sequence": event.sequence,
            "atMs": event.at_ms,
            "durationMs": event.duration_ms,
        });
    }
    hud
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_immutable_main_hud_facts() {
        fn numbers(value: Value) -> Value {
            match value {
                Value::Number(n) => json!(n.as_f64().unwrap()),
                Value::Array(rows) => Value::Array(rows.into_iter().map(numbers).collect()),
                Value::Object(rows) => {
                    Value::Object(rows.into_iter().map(|(k, v)| (k, numbers(v))).collect())
                }
                other => other,
            }
        }
        let fixture: Value =
            serde_json::from_str(include_str!("../../../tests/fixtures/native-hud-main.json"))
                .unwrap();
        let cases = fixture["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 32);
        for row in cases {
            let mut a = [0.; 512];
            let mut flags = [0; 36];
            for (index, value) in row["numbers"].as_object().unwrap() {
                a[32 + index.parse::<usize>().unwrap()] = value.as_f64().unwrap();
            }
            for (index, value) in row["constants"].as_object().unwrap() {
                a[index.parse::<usize>().unwrap()] = value.as_f64().unwrap();
            }
            for flag in row["flags"].as_array().unwrap() {
                flags[flag.as_u64().unwrap() as usize] = 1;
            }
            let charger = ChargerPresentation {
                active: flags[17] != 0,
                duration: f(f(a[324]) * a[32 + 89]).max(1.).trunc(),
            };
            let normal = row["normalBooster"]
                .as_bool()
                .unwrap()
                .then(|| (number_word(a[32 + 19]) as f64, a[413]));
            // The original fixture only contains steady-state samples. Decode
            // its input once, then set the physics word to the opposite edge.
            let draft_on = a[32 + 88] > 1.;
            a[32 + 88] = if draft_on { 1. } else { 1.1 };
            assert_eq!(
                numbers(TachometerValues::compute(&a, &flags, draft_on, charger, normal).to_json()),
                numbers(row["expected"].clone()),
                "{}",
                row["id"]
            );
        }
    }
}
