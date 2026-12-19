use super::{
    rules::{Defense, EquipmentResponse},
    ImpactResults, Skill, SkillEvent, SkillSource,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{value::RawValue, Number, Value};
use std::collections::BTreeMap;

#[derive(Clone, Serialize)]
#[serde(untagged)]
enum EffectField<T> {
    Typed(T),
    Opaque(Box<RawValue>),
}

impl<'de, T> Deserialize<'de> for EffectField<T>
where
    T: DeserializeOwned + Serialize,
{
    fn deserialize<D: serde::Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(reader)?;
        let wire = value.to_string();
        if let Ok(typed) = T::deserialize(&value) {
            if serde_json::to_value(&typed).is_ok_and(|encoded| encoded.to_string() == wire) {
                return Ok(Self::Typed(typed));
            }
        }
        RawValue::from_string(wire)
            .map(Self::Opaque)
            .map_err(serde::de::Error::custom)
    }
}

impl<T> EffectField<T> {
    fn typed(&self) -> Option<&T> {
        match self {
            Self::Typed(value) => Some(value),
            Self::Opaque(_) => None,
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum GearEffect {
    Balloon {
        success: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        popped: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        lucci: Option<Number>,
    },
    HeadBand {
        success: bool,
    },
}

impl GearEffect {
    pub(super) fn starts_balloon_cooldown(&self) -> bool {
        matches!(
            self,
            Self::Balloon { success: true, .. }
                | Self::Balloon {
                    popped: Some(true),
                    ..
                }
        )
    }

    pub(super) fn successful_balloon(&self) -> bool {
        matches!(self, Self::Balloon { success: true, .. })
    }

    pub(super) fn successful_head_band(&self) -> bool {
        matches!(self, Self::HeadBand { success: true })
    }
}

type ByParticipant<T> = EffectField<BTreeMap<String, T>>;
type Words<const N: usize> = EffectField<[Number; N]>;

/// Legacy host events can carry extensions in these published fields. Borrow
/// those values exactly as received, using the original presence rules.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LegacyEventEffects<'a> {
    #[serde(skip_serializing_if = "super::is_false")]
    area_ufo: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    bonuses: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    defense_instances: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    defenses: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gear: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    map_item: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    placement_basis: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    responses: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rolling: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rolling_end: Option<&'a Value>,
    #[serde(flatten)]
    skill: Option<SkillEvent>,
}

impl<'a> LegacyEventEffects<'a> {
    pub(super) fn from_wire(wire: &'a Value) -> Self {
        let present = |key| wire.get(key).filter(|value| !value.is_null());
        let present_nonempty = |key| {
            present(key).filter(|value| !value.as_object().is_some_and(|rows| rows.is_empty()))
        };
        Self {
            area_ufo: wire["areaUfo"].as_bool() == Some(true),
            bonuses: present_nonempty("bonuses"),
            defense_instances: present_nonempty("defenseInstances"),
            defenses: present("defenses"),
            gear: present_nonempty("gear"),
            map_item: present("mapItem"),
            placement_basis: present("placementBasis"),
            responses: present_nonempty("responses"),
            rolling: present("rolling"),
            rolling_end: present("rollingEnd"),
            skill: SkillEvent::deserialize(wire).ok(),
        }
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct EventEffects {
    #[serde(skip_serializing_if = "Option::is_none")]
    defenses: Option<ByParticipant<Number>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gear: Option<ByParticipant<GearEffect>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    responses: Option<ByParticipant<EquipmentResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    map_item: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bonuses: Option<ByParticipant<Option<Number>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rolling: Option<Words<13>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rolling_end: Option<Words<9>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    placement_basis: Option<Words<9>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    defense_instances: Option<ByParticipant<Option<Number>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    area_ufo: Option<bool>,
    #[serde(flatten)]
    skill: Option<SkillEvent>,
}

impl EventEffects {
    pub(super) fn with_skill(mut self, skill: Option<SkillEvent>) -> Self {
        self.skill = skill;
        self
    }

    pub(super) fn collection(amount: f64) -> Self {
        Self {
            bonuses: (amount > 0.).then(|| participant("local", Number::from_f64(amount))),
            ..Self::default()
        }
    }

    pub(super) fn map(index: Option<usize>) -> Self {
        Self {
            map_item: index.map(|index| u32::try_from(index).expect("validated map item index")),
            ..Self::default()
        }
    }

    pub(super) fn map_contact(
        index: usize,
        defense: Option<Defense>,
        response: Option<EquipmentResponse>,
        amount: f64,
    ) -> Self {
        let mut effects = Self::map(Some(index));
        effects.bonuses = Self::collection(amount).bonuses;
        if let Some(defense) = defense {
            effects.defenses = Some(participant("local", defense.item.into()));
            effects.defense_instances =
                Some(participant("local", Number::from_f64(defense.event_id)));
        }
        effects.responses = response.map(|response| participant("local", response));
        effects
    }

    pub(super) fn siren_defense(player: &str, item: i32, instance: f64) -> Self {
        Self {
            defenses: Some(participant(player, item.into())),
            defense_instances: Some(participant(player, Number::from_f64(instance))),
            ..Self::default()
        }
    }

    pub(super) fn area_ufo() -> Self {
        Self {
            area_ufo: Some(true),
            ..Self::default()
        }
    }

    pub(super) fn hit(impact: &ImpactResults) -> Self {
        Self {
            gear: Some(EffectField::Typed(impact.gear.clone())),
            responses: Some(EffectField::Typed(impact.hit_responses.clone())),
            bonuses: Some(EffectField::Typed(Self::bonuses(impact, &impact.hit))),
            ..Self::default()
        }
    }

    pub(super) fn blocked(impact: &ImpactResults) -> Self {
        Self {
            defenses: Some(EffectField::Typed(
                impact
                    .defenses
                    .iter()
                    .map(|(id, defense)| (id.clone(), defense.item.into()))
                    .collect(),
            )),
            defense_instances: Some(EffectField::Typed(
                impact
                    .defenses
                    .iter()
                    .filter_map(|(id, defense)| {
                        Number::from_f64(defense.event_id)
                            .map(|instance| (id.clone(), Some(instance)))
                    })
                    .collect(),
            )),
            responses: Some(EffectField::Typed(impact.responses.clone())),
            bonuses: Some(EffectField::Typed(Self::bonuses(impact, &impact.blocked))),
            ..Self::default()
        }
    }

    fn bonuses(impact: &ImpactResults, players: &[String]) -> BTreeMap<String, Option<Number>> {
        players
            .iter()
            .filter_map(|id| {
                let amount = impact
                    .bonuses
                    .get(id)
                    .copied()
                    .filter(|amount| *amount != 0.)?;
                Number::from_f64(amount).map(|amount| (id.clone(), Some(amount)))
            })
            .collect()
    }
}

fn participant<T>(id: &str, value: T) -> ByParticipant<T> {
    EffectField::Typed(BTreeMap::from([(id.to_owned(), value)]))
}

#[derive(Clone, Default)]
pub(super) struct CastEffects {
    pub(super) rolling: Option<[Number; 13]>,
    pub(super) rolling_end: Option<[Number; 9]>,
    pub(super) placement_basis: Option<[Number; 9]>,
}

impl CastEffects {
    pub(super) fn for_event(&self) -> EventEffects {
        EventEffects {
            rolling: self.rolling.clone().map(EffectField::Typed),
            rolling_end: self.rolling_end.clone().map(EffectField::Typed),
            placement_basis: self.placement_basis.clone().map(EffectField::Typed),
            ..EventEffects::default()
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(transparent)]
pub(super) struct OpaqueReply(Box<RawValue>);

impl OpaqueReply {
    pub(super) fn retain(value: &Value) -> Self {
        Self(serde_json::value::to_raw_value(value).expect("valid callback response"))
    }
}

impl<'de> Deserialize<'de> for OpaqueReply {
    fn deserialize<D: serde::Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        Value::deserialize(reader).map(|value| Self::retain(&value))
    }
}

fn retained<'de, D: serde::Deserializer<'de>, T: DeserializeOwned + Serialize>(
    reader: D,
) -> Result<Option<EffectField<T>>, D::Error> {
    EffectField::deserialize(reader).map(Some)
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct ShotEffects {
    #[serde(deserialize_with = "retained", skip_serializing_if = "Option::is_none")]
    contacted: Option<EffectField<Vec<String>>>,
    #[serde(deserialize_with = "retained", skip_serializing_if = "Option::is_none")]
    contact_targets: Option<EffectField<Vec<String>>>,
    #[serde(deserialize_with = "retained", skip_serializing_if = "Option::is_none")]
    follow_target: Option<EffectField<String>>,
    #[serde(deserialize_with = "retained", skip_serializing_if = "Option::is_none")]
    basis: Option<Words<9>>,
    #[serde(deserialize_with = "retained", skip_serializing_if = "Option::is_none")]
    timer_resolved: Option<EffectField<bool>>,
    #[serde(deserialize_with = "retained", skip_serializing_if = "Option::is_none")]
    water_exploded: Option<EffectField<bool>>,
    #[serde(deserialize_with = "retained", skip_serializing_if = "Option::is_none")]
    special_id: Option<EffectField<Number>>,
    #[serde(deserialize_with = "retained", skip_serializing_if = "Option::is_none")]
    skill_source: Option<EffectField<SkillSource>>,
    #[serde(flatten)]
    extensions: BTreeMap<String, OpaqueReply>,
}

impl ShotEffects {
    pub(super) fn special(skill: SkillEvent) -> Self {
        Self {
            special_id: Some(EffectField::Typed(u8::from(skill.special_id).into())),
            skill_source: Some(EffectField::Typed(skill.skill_source)),
            ..Self::default()
        }
    }

    pub(super) fn skill(&self) -> Option<SkillEvent> {
        let id = self.special_id.as_ref()?.typed()?.as_u64()?;
        Some(SkillEvent {
            special_id: Skill::try_from(u8::try_from(id).ok()?).ok()?,
            skill_source: *self.skill_source.as_ref()?.typed()?,
            kit_count: None,
        })
    }

    pub(super) fn cast(rolling: bool, basis: Option<[Number; 9]>) -> Self {
        Self {
            contacted: rolling.then(|| EffectField::Typed(Vec::new())),
            basis: basis.map(EffectField::Typed),
            ..Self::default()
        }
    }

    pub(super) fn follow(target: String) -> Self {
        Self {
            follow_target: Some(EffectField::Typed(target)),
            ..Self::default()
        }
    }

    pub(super) fn contacts(targets: Vec<String>) -> Self {
        Self {
            contact_targets: Some(EffectField::Typed(targets)),
            ..Self::default()
        }
    }

    pub(super) fn follow_target(&self) -> Option<&str> {
        self.follow_target
            .as_ref()
            .and_then(EffectField::typed)
            .map(String::as_str)
    }

    pub(super) fn has_follow_target(&self) -> bool {
        match &self.follow_target {
            Some(EffectField::Typed(_)) => true,
            Some(EffectField::Opaque(value)) => value.get() != "null",
            None => false,
        }
    }

    pub(super) fn is_contacted(&self, player: &str) -> bool {
        self.contacted
            .as_ref()
            .and_then(EffectField::typed)
            .is_some_and(|players| players.iter().any(|id| id == player))
    }

    pub(super) fn can_contact(&self, player: &str) -> bool {
        self.contact_targets.as_ref().is_none_or(|targets| {
            targets
                .typed()
                .is_some_and(|players| players.iter().any(|id| id == player))
        })
    }

    pub(super) fn record_contact(&mut self, player: &str) -> Result<(), &'static str> {
        match &mut self.contacted {
            Some(EffectField::Typed(players)) => players.push(player.into()),
            Some(EffectField::Opaque(_)) => return Err("Invalid native rolling contacts"),
            None => (),
        }
        Ok(())
    }

    pub(super) fn water_exploded(&self) -> bool {
        self.water_exploded
            .as_ref()
            .and_then(EffectField::typed)
            .copied()
            .unwrap_or(false)
    }

    pub(super) fn explode_water(&mut self) {
        self.water_exploded = Some(EffectField::Typed(true));
        self.contacted = Some(EffectField::Typed(Vec::new()));
    }

    pub(super) fn timer_resolved(&self) -> bool {
        self.timer_resolved
            .as_ref()
            .and_then(EffectField::typed)
            .copied()
            .unwrap_or(false)
    }

    pub(super) fn resolve_timer(&mut self) {
        self.timer_resolved = Some(EffectField::Typed(true));
        self.contacted = Some(EffectField::Typed(Vec::new()));
    }

    pub(super) fn placement_up(&self) -> Option<[f64; 3]> {
        let basis = self.basis.as_ref()?.typed()?;
        Some(std::array::from_fn(|i| basis[6 + i].as_f64().unwrap_or(0.)))
    }

    pub(super) fn independent(&self) -> bool {
        self.special_id
            .as_ref()
            .and_then(EffectField::typed)
            .and_then(Number::as_f64)
            .is_some_and(|id| id > 1.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn typed_effect_fields_preserve_exact_wire_numbers_and_extension_shapes() {
        let input = json!({
            "defenses":{"remote":18},
            "defenseInstances":{"remote":9007199254740991_u64},
            "mapItem":0,
            "areaUfo":false,
            "gear":{"remote":{"kind":"balloon","success":true,"popped":true,"lucci":0}},
            "responses":{"remote":{"phase":"Shield","source":"pet"}},
            "bonuses":{"local":-0.0},
            "rollingEnd":[1,0,-0.0,0,1,0,0,0,1],
            "rolling":[0,-0.0,3,1,0,0,0,1,0,0,0,1,0]
        });
        let effects: EventEffects = serde_json::from_value(input.clone()).unwrap();
        assert!(matches!(effects.gear, Some(EffectField::Typed(_))));
        assert!(matches!(effects.responses, Some(EffectField::Typed(_))));
        assert!(matches!(effects.rolling, Some(EffectField::Typed(_))));
        assert_eq!(
            serde_json::to_value(effects).unwrap().to_string(),
            input.to_string()
        );

        let extensions = json!({
            "defenses":{"remote":{"preview":true}},
            "gear":{"local":{"kind":"newGear","success":false}},
            "responses":{"local":{"phase":"Custom","source":"world"}},
            "rollingEnd":[null,"retained",-0.0],
            "bonuses":null
        });
        let effects: EventEffects = serde_json::from_value(extensions.clone()).unwrap();
        assert!(matches!(effects.gear, Some(EffectField::Opaque(_))));
        assert!(matches!(effects.responses, Some(EffectField::Opaque(_))));
        let mut expected = extensions;
        expected.as_object_mut().unwrap().remove("bonuses");
        assert_eq!(
            serde_json::to_value(effects).unwrap().to_string(),
            expected.to_string()
        );
    }
    #[test]
    fn shot_metadata_retains_present_null_and_unknown_extensions() {
        #[derive(Serialize, Deserialize)]
        struct Shot {
            item: i32,
            #[serde(flatten)]
            effects: ShotEffects,
        }
        let wire = json!({
            "item":13,"contacted":null,"followTarget":"local",
            "timerResolved":false,"custom":{"position":[0, -0.0]}
        });
        let shot: Shot = serde_json::from_value(wire.clone()).unwrap();
        assert!(matches!(
            shot.effects.follow_target,
            Some(EffectField::Typed(_))
        ));
        assert!(matches!(
            shot.effects.contacted,
            Some(EffectField::Opaque(_))
        ));
        assert!(!shot.effects.independent());
        assert_eq!(
            serde_json::to_value(shot).unwrap().to_string(),
            wire.to_string()
        );
        for (special, independent) in [
            (json!(-0.0), false),
            (json!(1), false),
            (json!(1.25), true),
            (json!(2), true),
            (json!(u64::MAX), true),
            (json!("2"), false),
            (Value::Null, false),
        ] {
            let wire = json!({"item":13,"specialId":special});
            let shot: Shot = serde_json::from_value(wire.clone()).unwrap();
            assert_eq!(shot.effects.independent(), independent);
            assert_eq!(
                serde_json::to_value(shot).unwrap().to_string(),
                wire.to_string()
            );
        }
    }
}
