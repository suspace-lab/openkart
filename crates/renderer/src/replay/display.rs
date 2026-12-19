use super::codec::MotionPresentation;
use serde_json::Value;

#[derive(Clone, Copy, Default)]
pub(crate) struct ActorDisplay {
    pub(super) motion: MotionDisplay,
    pub(super) animation: AnimationDisplay,
    pub(crate) front_lamp: bool,
    pub(crate) rear_lamp: bool,
}

#[derive(Clone, Copy, Default)]
pub(super) struct MotionDisplay {
    pub(super) forward_speed: Option<f64>,
    pub(super) raw_steer: Option<f64>,
    pub(super) tire_transient: Option<f64>,
    pub(super) booster_state: Option<f64>,
    pub(super) instant_acceleration: Option<bool>,
    pub(super) visual_scale_mode: Option<f64>,
    pub(super) motorcycle: bool,
    pub(super) landing: bool,
    pub(super) collision: bool,
    pub(super) collision_strength: Option<f64>,
    pub(super) item_aiming: Option<bool>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct AnimationDisplay {
    pub(super) physics_state: Option<f64>,
    pub(super) dual_mode: Option<f64>,
    pub(super) display_speed: Option<f64>,
    pub(super) dual_team: Option<bool>,
    pub(super) charger_active: bool,
    pub(super) charger_duration: Option<f64>,
}

pub(super) fn finite(value: f64) -> Option<f64> {
    value.is_finite().then_some(value)
}

impl MotionDisplay {
    pub(super) fn from_wire(value: &Value) -> Self {
        Self {
            forward_speed: value["forwardSpeed"].as_f64(),
            raw_steer: value["rawSteer"].as_f64(),
            tire_transient: value["tireTransient"].as_f64(),
            booster_state: value["boosterState"].as_f64(),
            instant_acceleration: value["instantAccelerationActive"].as_bool(),
            visual_scale_mode: value["visualScaleMode"].as_f64(),
            motorcycle: value["motorcycle"] == true,
            landing: value["landingTrigger"] == true,
            collision: value["collisionHit"] == true,
            collision_strength: value["collisionStrength"].as_f64(),
            item_aiming: value["itemAiming"].as_bool(),
        }
    }
}

impl ActorDisplay {
    pub(super) fn from_wire(value: &Value) -> Self {
        let animation = &value["animation"];
        Self {
            motion: MotionDisplay::from_wire(value),
            animation: AnimationDisplay {
                physics_state: animation["physicsState"].as_f64(),
                dual_mode: animation["dualMode"].as_f64(),
                display_speed: animation["displaySpeedKmh"].as_f64(),
                dual_team: animation["dualTeam"].as_bool(),
                charger_active: animation["chargerActive"] == true,
                charger_duration: animation["chargerDurationMs"].as_f64(),
            },
            front_lamp: value["frontLamp"] == true,
            rear_lamp: value["rearLamp"] == true,
        }
    }

    pub(super) fn from_packet(value: &MotionPresentation) -> Self {
        Self {
            motion: MotionDisplay {
                forward_speed: finite(value.forward_speed),
                raw_steer: finite(value.raw_steer),
                tire_transient: finite(value.tire_transient),
                booster_state: Some(value.booster_state.into()),
                instant_acceleration: Some(value.instant_acceleration_active),
                visual_scale_mode: Some(value.visual_scale_mode.into()),
                motorcycle: value.motorcycle,
                collision_strength: finite(value.collision_strength),
                item_aiming: Some(value.item_aiming),
                ..MotionDisplay::default()
            },
            animation: value
                .animation
                .map_or_else(AnimationDisplay::default, |animation| AnimationDisplay {
                    physics_state: Some(animation.physics_state.into()),
                    dual_mode: Some(animation.dual_mode.into()),
                    display_speed: finite(animation.display_speed_kmh),
                    dual_team: Some(animation.dual_team),
                    charger_active: animation.charger_active,
                    charger_duration: None,
                }),
            front_lamp: value.front_lamp,
            rear_lamp: value.rear_lamp,
        }
    }

    pub(crate) fn charger(&self) -> (bool, Option<f64>) {
        (
            self.animation.charger_active,
            self.animation.charger_duration,
        )
    }

    pub(crate) fn physics_state(&self) -> Option<f64> {
        self.animation.physics_state
    }
}
