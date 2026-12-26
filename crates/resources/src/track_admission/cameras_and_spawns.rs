use super::record::{
    occurrence_base, record, AdmissionBase, AdmissionRecord, Decision, OccurrenceInput, Provenance,
    Rule,
};
use super::sections::{ObstacleAdmission, ObstaclePress};
use super::{blocked, omits, omitted, shared};
use crate::Result;

#[allow(clippy::too_many_arguments)]
pub(super) fn admit_object<'a>(
    occurrence: &OccurrenceInput<'_>,
    index: usize,
    mode: &'a str,
    source: &'a Provenance,
    lens: usize,
    sound: bool,
    coins: bool,
    map_item: bool,
    training: bool,
) -> Result<AdmissionRecord<'a>> {
    let base = occurrence_base(occurrence, index, mode, source);
    let kind = occurrence.kind();
    let shared = shared(mode);
    Ok(match kind {
        "TrackObject" => {
            let track = occurrence.name() == "track";
            record(
                base,
                Rule {
                    producer: "TRACKDATA TrackObject record",
                    consumer: (if track {
                        "course property"
                    } else {
                        "not implemented"
                    }).into(),
                    owner: if track { "course setup" } else { "not implemented"
                },
                    lifecycle: if track {
                        "track setup, update, destruction"
                    } else {
                        "not implemented"
                    },
                    order: if track {
                        "course update after vehicle update"
                    } else {
                        "not implemented"
                    },
                    decision: if track { Decision::Admit } else { Decision::Block },
                    reason: if track {
                        "course-owner"
                    } else {
                        "track-object-consumer-unclosed"
                    },
                },
            )
        }
        "ToRoad" => road(base),
        "ToDummy" => {
            let shared = shared || training && mode == "training";
            let authored_sound = sound
                && shared
                && occurrence.name().starts_with("sound")
                && occurrence.has_sound();
            if authored_sound {
                record(
                    base,
                    Rule {
                        producer: "TRACKDATA ToDummy transform and sound property",
                        consumer: "surround audio source".into(),
                        owner: "stage audio manager",
                        lifecycle: "common stage enter, camera listener update, common stage exit",
                        order: "course/world assembly after track objects, then sound enable",
                        decision: Decision::Admit,
                        reason: "track-dummy-sound-admitted",
                    },
                )
            } else if !shared || occurrence.name() != "lensflare" {
                omitted(base, "structural-dummy")
            } else {
                record(
                    base,
                    Rule {
                        producer: "TRACKDATA exact ToDummy lensflare transform",
                        consumer: "stage lens flare".into(),
                        owner: "stage lens flare controller",
                        lifecycle: if lens == 1 {
                            "stage setup, route toggle, destruction"
                        } else {
                            "multiple exact owners are not ordered"
                    },
                        order: "after stage weather construction, before route listeners",
                        decision: if lens == 1 { Decision::Admit } else { Decision::Block },
                        reason: if lens == 1 {
                            "track-lensflare-admitted"
                        } else {
                            "track-lensflare-owner-ambiguous"
                        },
                    },
                )
            }
        }
        "ToBlackPlane" => record(
            base,
            Rule {
                producer: "TRACKDATA ToBlackPlane quad, normal and edge flags",
                consumer: "full AABB occlusion".into(),
                owner: "render scene",
                lifecycle: "track setup, per-frame suppress before collect, restore after draw, destruction",
                order: "camera matrix, black-plane volumes, scene collection, draw, restore",
                decision: Decision::Admit,
                reason: "render-black-plane-admitted",
            },
        ),
        "ToMinimap" => {
            if mode == "training" && training {
                record(
                    base,
                    Rule {
                        producer: "TRACKDATA ToMinimap record and training minimap visibility",
                        consumer: "gameplay minimap".into(),
                        owner: "training minimap",
                        lifecycle: "course setup, gameplay frames, course destruction",
                        order: "course presentation after normal manager update",
                        decision: Decision::Admit,
                        reason: "training-minimap-admitted",
                    },
                )
            } else if ["time-attack", "challenger"].contains(&mode) {
                record(
                    base,
                    Rule {
                        producer: "TRACKDATA ToMinimap record",
                        consumer: "normal time-attack minimap".into(),
                        owner: "TimeAttack gameplay UI Minimap",
                        lifecycle: "stage setup, gameplay frames, destruction",
                        order: "manager-0 gameplay HUD pass",
                        decision: Decision::Admit,
                        reason: "timeattack-minimap-admitted",
                    },
                )
            } else {
                omitted(base, "presentation-minimap")
            }
        }
        "ToItemCube" | "ToMovableObject" if training && mode == "training" => record(
            base,
            Rule {
                producer: "TrackContainer authored item occurrence",
                consumer: "item factory lookup returns empty".into(),
                owner: "training stage",
                lifecycle: "item factory is never invoked",
                order: "common stage initialization",
                decision: Decision::Omit,
                reason: "training-item-factory-omission",
            },
        ),
        // Only actual course markers are consumed by the room pickup loader.
        // A movable with a similar name still needs its own admission rule.
        "ToItemCube" if super::item_grid(mode) => record(
            base,
            Rule {
                producer: "TrackContainer ToItemCube placement",
                consumer: "RaceItems grid layout or explicit room layout override".into(),
                owner: "race item field",
                lifecycle: "setup, pickup, respawn, teardown",
                order: "after vehicle movement and contacts",
                decision: Decision::Admit,
                reason: "room-item-cube",
            },
        ),
        "ToItemCube" => cube(base, mode),
        "ToLucci" => {
            if mode == "speed-individual" && coins {
                record(
                    base,
                    Rule {
                        producer: "base-0 lucci coin item occurrence",
                        consumer: "coin runtime coordinator; coin model and audio assets".into(),
                        owner: "local race coordinator runtime; race assets GPU/audio",
                        lifecycle: "map setup, pickup once, eaten deadline, remove, race teardown",
                        order: "vehicle update, category-2 pair, next frame state update; no account currency",
                        decision: Decision::Admit,
                        reason: "lte-coin-runtime-admitted",
                    },
                )
            } else if super::item_grid(mode) {
                omitted(base, "room-coin-omission")
            } else if mode == "time-attack" {
                omitted(base, "time-attack-coin-omission")
            } else {
                blocked(base, "lucci-lifecycle-unclosed")
            }
        }
        "ToMesh" | "ToEventMesh" => blocked(base, "mesh-occurrence-drift"),
        "ToMovableObject" => {
            let shared = super::shared_course(mode);
            let kind = occurrence.movable_type();
            if omits(mode) && occurrence.only_item() && !(kind == "mineHidden" && map_item) {
                return Ok(omitted(base, "only-item-game-loader-omission"));
            }
            match kind {
                "<missing>" | "dummy" => {
                    if !shared {
                        omitted(base, "movable-dummy-noop")
                    } else {
                        record(
                            base,
                            Rule {
                                producer: "ToMovableObject dummy fallback",
                                consumer: "nested scene attachment; item and collision callbacks are no-ops".into(),
                                owner: "nested item render root under the track object manager",
                                lifecycle: "stage setup, scene traversal, stage teardown",
                                order: "item factory registration before scene traversal; no collision registration",
                                decision: Decision::Admit,
                                reason: "movable-dummy-visual-admitted",
                            },
                        )
                    }
                }
                "itemCube" => cube(base, mode),
                // A force-zone map item is admitted while the map-item runtime and shared stage mode are active.
                "forceZone" => {
                    if map_item && shared {
                        record(
                            base,
                            Rule {
                                producer: "TRACKDATA ToMovableObject forceZone record",
                                consumer: "map item runtime, authoritative contact and force zone".into(),
                                owner: "track map items",
                                lifecycle: "Set, Affect500ms, Disappear3000ms, Set; Eat, Set; dispose clears force",
                                order: "vehicle update, map item contact, force cache 500ms",
                                decision: Decision::Admit,
                                reason: "map-force-zone-admitted",
                            },
                        )
                    } else if omits(mode) {
                        // Speed/time-attack omit item-only force zones when the item-mode map-item set is not active.
                        omitted(base, "excluded-nonboost-item-runtime")
                    } else {
                        blocked(base, "movable-consumer-unclosed")
                    }
                }
                "mineHidden" if map_item && (omits(mode) || mode == "item" || super::item_grid(mode)) => record(
                    base,
                    Rule {
                        producer: "TRACKDATA ToMovableObject mineHidden record and authored hidden-mine profile",
                        consumer: "resident map-item phase and kart effect owner".into(),
                        owner: "Track MapItems / native race driver",
                        lifecycle: "Set, Affect, AfterBoost, Set; Shield, Set",
                        order: "vehicle update, item update, item/vehicle pair, render",
                        decision: Decision::Admit,
                        reason: "map-item-runtime-admitted",
                    },
                ),
                "mineHidden" => blocked(base, "hidden-mine-owner-required"),
                "banana" | "ltejump" | "mine" | "waterMine" => {
                    if ["banana", "mine", "waterMine"].contains(&kind)
                        && map_item
                        && shared
                    {
                        record(
                            base,
                            Rule {
                                producer: "map-placed base-0 item occurrence",
                                consumer: "map item runtime, vehicle physics and fired kart animation".into(),
                                owner: "Track MapItems resources / local normal coordinator",
                                lifecycle: "load, set, collision, affect deadline, rearm, teardown",
                                order: "vehicle update, item update, item/vehicle pair, render",
                                decision: Decision::Admit,
                                reason: "map-item-runtime-admitted",
                            },
                        )
                    } else if omits(mode) {
                        omitted(base, "excluded-nonboost-item-runtime")
                    } else {
                        blocked(base, "excluded-nonboost-item-runtime")
                    }
                }
                "obstacle" => {
                    let admission = occurrence.obstacle()?;
                    let mut base = base;
                    if let (true, ObstacleAdmission::Admit(plan)) = (shared, &admission) {
                        let markers = plan.marker_profile
                            .iter()
                            .copied()
                            .collect::<Vec<_>>()
                            .join(",");
                        base.occurrence.detail = Some(format!(
                            "obstacle;prs={};press={};triangles={};markers={}",
                            plan.has_prs,
                            plan.press_mode.as_ref().map_or("none", ObstaclePress::as_str),
                            plan.collision_triangle_count,
                            if markers.is_empty() { "none" } else { &markers }
                        ));
                        record(
                            base,
                            Rule {
                                producer: "TRACKDATA ToMovableObject obstacle record and live PRS matrices",
                                consumer: "vehicle secondary obstacle collision".into(),
                                owner: "obstacle runtime snapshot",
                                lifecycle: "track setup, pre-step motion, pair registration, destruction",
                                order: "pre-step pending; pair capacity 8; commit N, vehicle consumption N+1",
                                decision: Decision::Admit,
                                reason: "obstacle-runtime-admitted",
                            },
                        )
                    } else {
                        if let ObstacleAdmission::Block { reason } = admission {
                            base.occurrence.detail = Some(format!("obstacle;{reason}"));
                        }
                        blocked(base, "obstacle-lifecycle-unclosed")
                    }
                }
                "event" => {
                    let (admitted, detail) = occurrence.event_detail(shared)?;
                    let mut base = base;
                    base.occurrence.detail = Some(detail);
                    record(
                        base,
                        Rule {
                            producer: "event branch record",
                            consumer: "overlap callback and standalone track sound".into(),
                            owner: if admitted {
                                "event object runtime, local vehicle effect presentation and standalone track sound"
                            } else {
                                "event object runtime is incomplete"
                        },
                            lifecycle: if admitted {
                                "countdown residue clear, overlap/effect cooldown, 3000ms rearm; stage audio setup and teardown"
                            } else {
                                "blocked"
                            },
                            order: "countdown pre-step; event pair snapshot N, vehicle callback N+1 after obstacle response",
                            decision: if admitted { Decision::Admit } else { Decision::Block },
                            reason: if admitted {
                                "event-runtime-admitted"
                            } else {
                                "event-runtime-unclosed"
                            },
                        },
                    )
                }
                _ => blocked(base, "movable-consumer-unclosed"),
            }
        }
        _ => blocked(base, "track-object-consumer-unclosed"),
    })
}

fn road(base: AdmissionBase<'_>) -> AdmissionRecord<'_> {
    record(
        base,
        Rule {
            producer: "TRACKDATA ToRoad record",
            consumer: "course route builder".into(),
            owner: "course",
            lifecycle: "track setup, update, destruction",
            order: "route pair after vehicle update",
            decision: Decision::Admit,
            reason: "course-road",
        },
    )
}

fn cube<'a>(base: AdmissionBase<'a>, mode: &str) -> AdmissionRecord<'a> {
    if omits(mode) {
        omitted(base, "cube-loader-omission")
    } else {
        blocked(
            base,
            if mode == "item" {
                "cube-grant-unclosed"
            } else {
                "cube-mode-unclosed"
            },
        )
    }
}
