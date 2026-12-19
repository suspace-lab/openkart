use super::{
    number_or_zero, text_or_empty, AuthorityConfig, ItemPose, Participant, ParticipantPose,
    RemoteAffect, Result, RoomMode,
};
use crate::item_presentation::{
    self, AnchorMode, EffectRecord, FlightKind, ItemFlightState, MovingUfoState,
};
use crate::magnet::MagnetState;
use crate::special_slot::SkillEvent;
use crate::wire::boolean_or_false;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ItemAction {
    Cast,
    Reorder,
    Collect,
    Hit,
    Escape,
    Other,
}

#[derive(Clone, Copy)]
pub(super) enum MapSource {
    None,
    Index(u32),
    Other,
}

pub(super) struct Inventory {
    pub(super) count: usize,
    pub(super) slots: Option<Vec<f64>>,
}

pub(super) struct ItemMessage<'a> {
    pub(super) sequence: f64,
    pub(super) time: f64,
    pub(super) item: f64,
    pub(super) action: ItemAction,
    pub(super) inventory: Option<Inventory>,
    pub(super) deadlines: Vec<f64>,
    pub(super) cube: u32,
    pub(super) local_target: bool,
    pub(super) first_target: Option<&'a str>,
    pub(super) source: MapSource,
    pub(super) event_id: u32,
    pub(super) escape_affect: bool,
    pub(super) area_ufo: bool,
    skill: Option<SkillEvent>,
}

impl<'a> ItemMessage<'a> {
    pub(super) fn read(value: &'a Value, local: &str, read_inventory: bool) -> Self {
        let action = match text_or_empty(&value["action"]) {
            "cast" => ItemAction::Cast,
            "reorder" => ItemAction::Reorder,
            "collect" => ItemAction::Collect,
            "hit" => ItemAction::Hit,
            "escape" => ItemAction::Escape,
            _ => ItemAction::Other,
        };
        let inventory = if read_inventory {
            value["slots"].as_array().map(|rows| Inventory {
                count: rows.len(),
                slots: rows
                    .iter()
                    .map(|v| {
                        v.as_i64()
                            .filter(|slot| (-1..=255).contains(slot))
                            .map(|slot| slot as f64)
                    })
                    .collect(),
            })
        } else {
            None
        };
        let inventory_count = inventory.as_ref().map_or(0, |inventory| inventory.count);
        let map = &value["mapItem"];
        let source = if map.is_null() {
            MapSource::None
        } else if value.get("mapKind").is_some() {
            // Placed specializations own their motion and recovery. In
            // particular, placed mines skip the standard hit recovery.
            MapSource::Other
        } else {
            map.as_u64()
                .map_or(MapSource::Other, |index| MapSource::Index(index as u32))
        };
        let targets = value["targets"].as_array();
        Self {
            sequence: number_or_zero(&value["sequence"]),
            time: number_or_zero(&value["atMs"]),
            item: number_or_zero(&value["item"]),
            action,
            inventory,
            deadlines: value["slotReadyAt"]
                .as_array()
                .into_iter()
                .flatten()
                .take(inventory_count)
                .map(|value| value.as_f64().unwrap_or(0.))
                .collect(),
            cube: number_or_zero(&value["cube"]) as u32,
            local_target: targets.is_some_and(|targets| targets.iter().any(|id| id == local)),
            first_target: targets
                .and_then(|rows| rows.first())
                .and_then(Value::as_str),
            source,
            event_id: number_or_zero(&value["eventId"]) as u32,
            escape_affect: text_or_empty(&value["responses"][local]["phase"]) == "EscapeAffect",
            area_ufo: boolean_or_false(&value["areaUfo"]),
            skill: SkillEvent::deserialize(value).ok(),
        }
    }

    pub(super) fn kit_balance(&self, own: bool) -> Option<u8> {
        if own && self.action == ItemAction::Cast && self.item == -1. {
            self.skill.and_then(SkillEvent::kit_balance)
        } else {
            None
        }
    }
}

pub(super) struct AnchorRequest<'a> {
    pub(super) player: &'a str,
    pub(super) upright: bool,
    pub(super) position: Option<Result<[f64; 3]>>,
    pub(super) remote: Option<Option<ItemPose>>,
}

impl<'a> AnchorRequest<'a> {
    fn read(wire: &'a Value, poses: &[ParticipantPose]) -> Self {
        let player = text_or_empty(&wire["player"]);
        let position = wire["position"].as_array().map(|rows| {
            let values = rows
                .iter()
                .map(|value| value.as_f64().ok_or("Invalid item position"))
                .collect::<Result<Vec<_>>>()?;
            values.try_into().map_err(|_| "Invalid item position width")
        });
        let remote = poses
            .iter()
            .find(|row| row.id == player)
            .map(|row| row.pose);
        Self {
            player,
            upright: boolean_or_false(&wire["upright"]),
            position,
            remote,
        }
    }
}

pub(super) struct ItemReceipt<'a> {
    pub(super) event: ItemMessage<'a>,
    pub(super) own: bool,
    pub(super) affect_life: Option<f64>,
}

impl<'a> ItemReceipt<'a> {
    fn read(wire: &'a Value, config: &AuthorityConfig, sequence: f64) -> Option<Self> {
        let event = &wire["event"];
        if text_or_empty(&event["roomId"]) != config.room_id
            || text_or_empty(&event["raceId"]) != config.race_id
            || number_or_zero(&event["sequence"]) <= sequence
        {
            return None;
        }
        let own = text_or_empty(&event["playerId"]) == config.local_id;
        Some(Self {
            event: ItemMessage::read(event, &config.local_id, own && !config.effects_only),
            own,
            affect_life: wire["affectLife"].as_f64(),
        })
    }
}

pub(super) struct StunStart<'a> {
    pub(super) item: u32,
    pub(super) event: u32,
    pub(super) at: f64,
    pub(super) until: f64,
    pub(super) life: f64,
    pub(super) phase: &'a str,
    pub(super) affect: &'a str,
    pub(super) item_class: &'a str,
    pub(super) after_boost_life: Option<f64>,
}

pub(super) struct EffectStart {
    pub(super) record: Result<EffectRecord>,
    pub(super) at: f64,
    pub(super) until: f64,
}

impl EffectStart {
    fn read(wire: &Value) -> Self {
        let event = number_or_zero(&wire["eventId"]) as u32;
        let at = number_or_zero(&wire["at"]);
        let life = number_or_zero(&wire["life"]);
        let until = at + life;
        let record = (|| {
            let anchor = item_presentation::parse_mat4(&wire["anchor"])?
                .unwrap_or_else(item_presentation::identity_mat4);
            let mode = match text_or_empty(&wire["mode"]) {
                "follow" => AnchorMode::FollowPlayer {
                    upright: wire["upright"].as_bool().unwrap_or(true),
                    freeze: boolean_or_false(&wire["freezeAnchor"]),
                    anchored: boolean_or_false(&wire["anchored"]),
                },
                "flight" => {
                    let flight = &wire["flight"];
                    let kind = FlightKind::parse(text_or_empty(&flight["kind"]))?;
                    let source =
                        item_presentation::parse_mat4(&flight["source"])?.unwrap_or(anchor);
                    let destination = item_presentation::parse_vec3(&flight["destination"])?;
                    AnchorMode::Projectile(ItemFlightState::new(
                        kind,
                        at,
                        life,
                        source,
                        destination,
                    )?)
                }
                "movingUfo" => AnchorMode::MovingUfo { event_id: event },
                "stunned" => AnchorMode::StunnedLocal,
                _ => AnchorMode::WorldStatic,
            };
            let initial = match &mode {
                AnchorMode::Projectile(flight) => flight.matrix,
                _ => anchor,
            };
            Ok(EffectRecord {
                handle: 0,
                event_id: event,
                player: text_or_empty(&wire["player"]).to_owned(),
                target_player: wire["targetPlayer"].as_str().map(str::to_owned),
                at,
                until,
                in_world: boolean_or_false(&wire["inWorld"]) || !wire["position"].is_null(),
                rolling_pending: boolean_or_false(&wire["rollingPending"]),
                anchor: initial,
                anchor_mode: mode,
                audio_pending: boolean_or_false(&wire["hasAudio"]),
            })
        })();
        Self { record, at, until }
    }
}

pub(super) struct ReticleRequest<'a> {
    pub(super) world_inverse: [f64; 16],
    pub(super) projection: [f64; 16],
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) phase: i32,
    pub(super) target: Option<&'a str>,
}

impl<'a> ReticleRequest<'a> {
    fn read(wire: &'a Value) -> Result<Self> {
        Ok(Self {
            world_inverse: item_presentation::parse_mat4(&wire["worldInverse"])?
                .ok_or("Missing camera worldInverse")?,
            projection: item_presentation::parse_mat4(&wire["projection"])?
                .ok_or("Missing camera projection")?,
            width: number_or_zero(&wire["width"]),
            height: number_or_zero(&wire["height"]),
            phase: wire["phaseIndex"].as_i64().unwrap_or(-1) as i32,
            target: wire["targetId"].as_str(),
        })
    }
}

pub(super) enum ItemCommand<'a> {
    Input(Result<Vec<(u32, bool)>>),
    EscapeCandidate,
    RecoveryStart {
        at: f64,
        life: f64,
        input_from: Option<f64>,
    },
    StunEnd {
        event: u32,
        recover: bool,
    },
    ReleaseEffect(u32),
    Anchor(AnchorRequest<'a>),
    BindEffect(RemoteAffect),
    RemoteBasis(&'a str),
    Clock(f64),
    Room {
        members: Vec<Participant>,
        mode: RoomMode,
    },
    Receive(Option<ItemReceipt<'a>>),
    Target,
    PrepareUse,
    Use(Option<&'a str>),
    UseDone,
    CollectDone,
    CollectPredict(u32),
    CollectReject(u32),
    ConsumeReorder,
    Reorder,
    AimBegin(f64),
    AimConfirm,
    AimRelease,
    Cancel,
    StunBegin(StunStart<'a>),
    Effect(EffectStart),
    UpdateEffect(EffectPatch),
    MovingUfoSpawn(MovingUfoState),
    MovingUfoRemove(u32),
    PostLockEnter {
        event: u32,
        at: f64,
        life: f64,
    },
    ResetPickup,
    VisibleSlots,
    SlotReady(usize),
    ProjectReticle(ReticleRequest<'a>),
    Render,
    Update {
        steering: Option<bool>,
    },
    PostLock(bool),
    Dispose,
}

impl<'a> ItemCommand<'a> {
    pub(super) fn read(
        wire: &'a Value,
        config: &AuthorityConfig,
        sequence: f64,
        poses: &[ParticipantPose],
    ) -> Result<Self> {
        let event = || number_or_zero(&wire["eventId"]) as u32;
        let handle = || number_or_zero(&wire["handle"]) as u32;
        let cube = || number_or_zero(&wire["cube"]) as u32;
        let at = || number_or_zero(&wire["at"]);
        let life = || number_or_zero(&wire["life"]);
        Ok(match text_or_empty(&wire["action"]) {
            "input" => Self::Input(
                wire["transitions"]
                    .as_array()
                    .map(|rows| {
                        rows.iter()
                            .map(|row| {
                                (
                                    number_or_zero(&row["action"]) as u32,
                                    boolean_or_false(&row["down"]),
                                )
                            })
                            .collect()
                    })
                    .ok_or("Native item input edges missing"),
            ),
            "escape-candidate" => Self::EscapeCandidate,
            "recovery-start" => Self::RecoveryStart {
                at: at(),
                life: life(),
                input_from: wire["inputFrom"].as_f64(),
            },
            "stun-end" => Self::StunEnd {
                event: event(),
                recover: boolean_or_false(&wire["recover"]),
            },
            "release-effect" => Self::ReleaseEffect(handle()),
            "anchor" => Self::Anchor(AnchorRequest::read(wire, poses)),
            "bind-effect" => Self::BindEffect(RemoteAffect {
                player: text_or_empty(&wire["player"]).into(),
                effect: handle(),
                scene: number_or_zero(&wire["scene"]) as u32,
                node: number_or_zero(&wire["node"]) as u32,
            }),
            "remote-basis" => Self::RemoteBasis(text_or_empty(&wire["player"])),
            "clock" => Self::Clock(number_or_zero(&wire["offsetMs"])),
            "room" => Self::Room {
                members: Vec::<Participant>::deserialize(&wire["members"])
                    .map_err(|_| "Invalid room members")?,
                mode: RoomMode::deserialize(&wire["mode"]).map_err(|_| "Invalid room mode")?,
            },
            "receive" => Self::Receive(ItemReceipt::read(wire, config, sequence)),
            "target" => Self::Target,
            "prepare-use" => Self::PrepareUse,
            "use" => Self::Use(wire["targetId"].as_str()),
            "use-done" => Self::UseDone,
            "collect-done" => Self::CollectDone,
            "collect-predict" => Self::CollectPredict(cube()),
            "collect-reject" => Self::CollectReject(cube()),
            "consume-reorder" => Self::ConsumeReorder,
            "reorder" => Self::Reorder,
            "aim-begin" => Self::AimBegin(number_or_zero(&wire["item"])),
            "aim-confirm" => Self::AimConfirm,
            "aim-release" => Self::AimRelease,
            "cancel" => Self::Cancel,
            "stun-begin" => Self::StunBegin(StunStart {
                item: number_or_zero(&wire["item"]) as u32,
                event: event(),
                at: at(),
                until: number_or_zero(&wire["until"]),
                life: life(),
                phase: text_or_empty(&wire["phase"]),
                affect: text_or_empty(&wire["affect"]),
                item_class: text_or_empty(&wire["itemClass"]),
                after_boost_life: wire["afterBoostLife"].as_f64(),
            }),
            "effect" => Self::Effect(EffectStart::read(wire)),
            "update-effect" => Self::UpdateEffect(EffectPatch::read(wire)?),
            "moving-ufo-spawn" => Self::MovingUfoSpawn(MovingUfoState::new(
                event(),
                text_or_empty(&wire["targetPlayer"]).into(),
                item_presentation::parse_vec3(&wire["position"])?
                    .ok_or("Missing moving UFO position")?,
                number_or_zero(&wire["moveAt"]),
                number_or_zero(&wire["until"]),
            )?),
            "moving-ufo-remove" => Self::MovingUfoRemove(event()),
            "post-lock-enter" => Self::PostLockEnter {
                event: event(),
                at: at(),
                life: life(),
            },
            "reset-pickup" => Self::ResetPickup,
            "visible-slots" => Self::VisibleSlots,
            "slot-ready" => Self::SlotReady(number_or_zero(&wire["index"]) as usize),
            "project-reticle" => Self::ProjectReticle(ReticleRequest::read(wire)?),
            "render" => Self::Render,
            "update" => Self::Update {
                steering: wire["steeringOverride"].as_bool(),
            },
            "post-lock" => Self::PostLock(boolean_or_false(&wire["blocked"])),
            "dispose" => Self::Dispose,
            _ => return Err("Unknown native item authority action"),
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AcceptedEvent<'a> {
    pub(super) accepted: bool,
    pub(super) at: f64,
    pub(super) own: bool,
    pub(super) use_life: f64,
    pub(super) affect_life: f64,
    pub(super) magnet: &'a Option<MagnetState>,
    pub(super) ufo_cleared: bool,
    pub(super) steering_inverted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) kit_count: Option<u8>,
}

enum EffectMode {
    Static,
    Follow,
    Stunned,
}

pub(super) struct EffectPatch {
    pub(super) handle: u32,
    anchor: Option<[f64; 16]>,
    position: Option<[f64; 3]>,
    mode: Option<EffectMode>,
    rolling_pending: Option<bool>,
    freeze: Option<bool>,
    anchored: Option<bool>,
    upright: Option<bool>,
    stunned: Option<bool>,
    in_world: Option<bool>,
    target: Option<String>,
    flight: Option<ItemFlightState>,
}

impl EffectPatch {
    pub(super) fn read(value: &Value) -> Result<Self> {
        let handle = number_or_zero(&value["handle"]) as u32;
        let anchor = item_presentation::parse_mat4(&value["anchor"])?;
        let position = item_presentation::parse_vec3(&value["position"])?;
        let mode = match text_or_empty(&value["mode"]) {
            "static" => Some(EffectMode::Static),
            "follow" => Some(EffectMode::Follow),
            "stunned" => Some(EffectMode::Stunned),
            _ => None,
        };
        let flight = &value["flight"];
        let flight = if flight.is_object() {
            let kind = FlightKind::parse(text_or_empty(&flight["kind"]))?;
            let source = item_presentation::parse_mat4(&flight["source"])?
                .ok_or("Missing flight source matrix")?;
            let destination = item_presentation::parse_vec3(&flight["destination"])?;
            Some(ItemFlightState::new(
                kind,
                number_or_zero(&flight["at"]),
                number_or_zero(&flight["life"]),
                source,
                destination,
            )?)
        } else {
            None
        };
        Ok(Self {
            handle,
            anchor,
            position,
            mode,
            flight,
            rolling_pending: value["rollingPending"].as_bool(),
            freeze: value["freezeAnchor"].as_bool(),
            anchored: value["anchored"].as_bool(),
            upright: value["upright"].as_bool(),
            stunned: value["stunned"].as_bool(),
            in_world: value["inWorld"].as_bool(),
            target: value["targetPlayer"].as_str().map(str::to_owned),
        })
    }

    pub(super) fn apply(self, effect: &mut EffectRecord) {
        if let Some(anchor) = self.anchor {
            effect.anchor = anchor;
        }
        if let Some(position) = self.position {
            effect.anchor[12..15].copy_from_slice(&position);
            effect.in_world = true;
            effect.anchor_mode = AnchorMode::WorldStatic;
        }
        if let Some(rolling) = self.rolling_pending {
            effect.rolling_pending = rolling;
        }
        if let Some(in_world) = self.in_world {
            effect.in_world = in_world;
        }
        if let Some(target) = self.target {
            effect.target_player = Some(target);
        }
        if let Some(flight) = self.flight {
            effect.anchor = flight.matrix;
            effect.in_world = true;
            effect.anchor_mode = AnchorMode::Projectile(flight);
        } else if self.stunned == Some(true) || matches!(self.mode, Some(EffectMode::Stunned)) {
            effect.anchor_mode = AnchorMode::StunnedLocal;
        } else if matches!(self.mode, Some(EffectMode::Static)) {
            effect.in_world = true;
            effect.anchor_mode = AnchorMode::WorldStatic;
        } else if matches!(self.mode, Some(EffectMode::Follow)) {
            effect.anchor_mode = AnchorMode::FollowPlayer {
                upright: self.upright.unwrap_or(true),
                freeze: self.freeze.unwrap_or(false),
                anchored: self.anchored.unwrap_or(false),
            };
        } else if self.in_world == Some(true) && self.anchor.is_some() && self.freeze != Some(true)
        {
            effect.anchor_mode = AnchorMode::WorldStatic;
        } else if let AnchorMode::FollowPlayer {
            upright,
            freeze,
            anchored,
        } = &mut effect.anchor_mode
        {
            if let Some(value) = self.upright {
                *upright = value;
            }
            if let Some(value) = self.freeze {
                *freeze = value;
            }
            if let Some(value) = self.anchored {
                *anchored = value;
            }
        }
    }
}
