use super::record::{
    occurrence_base, record, AdmissionBase, AdmissionRecord, Decision, OccurrenceInput,
    OccurrenceKind, Provenance, Rule,
};
use crate::is_unicode_space;

#[derive(Default)]
pub(super) struct RouteOptions {
    pub(super) training_kind: usize,
    pub(super) fairy_warp: bool,
    pub(super) rain_enabled: bool,
    pub(super) snow_enabled: bool,
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
}
fn pattern(s: &str, prefix: &str, count: usize, trim: bool) -> bool {
    let Some(s) = s.strip_prefix(prefix) else {
        return false;
    };
    let s = if trim {
        s.trim_end_matches(is_unicode_space)
    } else {
        s
    };
    let parts: Vec<_> = s.split(',').collect();
    parts.len() == count && parts.into_iter().all(digits)
}
fn zoom(s: &str) -> bool {
    let Some(s) = s
        .strip_prefix("zoomOut")
        .or_else(|| s.strip_prefix("zoomIn"))
    else {
        return false;
    };
    let v: Vec<char> = s.chars().collect();
    v.len() == 6
        && v[..2].iter().all(char::is_ascii_digit)
        && v[3..].iter().all(char::is_ascii_digit)
        && !['\n', '\r', '\u{2028}', '\u{2029}'].contains(&v[2])
}
fn classify(s: &str) -> &'static str {
    match s {
        "" => "empty",
        "rail" => "rail",
        "norain" => "rain",
        "nosnow" => "snow",
        "rail, norain" => "rail-rain",
        "warpnext" => "warpnext",
        "lensflare" => "lensflare",
        "flash" => "flash",
        _ => {
            if pattern(s, "shake", 2, false) {
                "shake"
            } else if pattern(s, "wave", 4, true) {
                "wave"
            } else if zoom(s) || ["zoom20.100", "zoom20.050"].contains(&s) {
                "zoom"
            } else if ["petSuccess", "flyingPetDisable", "flyingPetEnable"].contains(&s)
                || s.starts_with("event")
                || s.starts_with("shake")
                || s.starts_with("wave")
                || s.contains("rail")
            {
                "unclosed"
            } else {
                "noop"
            }
        }
    }
}
fn route_base<'a>(
    occ: &OccurrenceInput<'_>,
    index: usize,
    surface_index: usize,
    surface: &str,
    mode: &'a str,
    source: &'a Provenance,
) -> AdmissionBase<'a> {
    let mut base = occurrence_base(occ, index, mode, source);
    base.occurrence.kind = OccurrenceKind::RouteSurface;
    base.occurrence.detail = Some(format!("{surface_index}:{surface}"));
    base
}
pub(super) fn route_record<'a>(
    occ: &OccurrenceInput<'_>,
    index: usize,
    surface_index: usize,
    surface: &str,
    mode: &'a str,
    source: &'a Provenance,
    options: &RouteOptions,
    lens: usize,
) -> AdmissionRecord<'a> {
    let base = route_base(occ, index, surface_index, surface, mode, source);
    if mode == "training" {
        let kind = options.training_kind;
        let listener = match kind {
            1 | 6 => ["event:turnLeft", "event:turnRight"].contains(&surface),
            2 => [
                "event:turnLeft",
                "event:turnRight",
                "event:short",
                "event:full",
            ]
            .contains(&surface),
            4 => ["event:driftRight", "warpnext"].contains(&surface),
            5 => surface == "noControl",
            _ => false,
        };
        let unclosed = kind == 3 && !surface.is_empty();
        let methods = [
            "course history",
            "turn event",
            "full event set",
            "base listener",
            "drift and warp",
            "no control",
            "turn event",
        ];
        return record(
            base,
            Rule {
                producer: "ToRoadRecord surface history gate next/prev transition",
                consumer: (format!(
                    "{} {}",
                    methods.get(kind).copied().unwrap_or("undefined"),
                    if listener {
                        "training course listener"
                    } else {
                        "finite dispatch miss"
                    }
                ))
                .into(),
                owner: "training course script",
                lifecycle: if unclosed {
                    "base listener consumer unclosed"
                } else if listener {
                    "course enter, route history, ordered script, course exit"
                } else {
                    "no effect"
                },
                order: "vehicle update then course update for old out/new in; progress publication",
                decision: if unclosed {
                    Decision::Block
                } else if listener {
                    Decision::Admit
                } else {
                    Decision::Omit
                },
                reason: if unclosed {
                    "route-event-listener-unclosed"
                } else if surface.is_empty() {
                    "route-event-empty"
                } else if listener {
                    "route-event-training"
                } else {
                    "route-event-noop"
                },
            },
        );
    }
    let speed = mode == "speed-individual"
        && ([
            "start",
            "end",
            "branch",
            "15",
            "raiil",
            "zoom20.100",
            "zoom20.050",
            "lensflare",
            "norain",
            "nosnow",
            "rail, norain",
            "flash",
            "warpnext",
        ]
        .contains(&surface)
            || pattern(surface, "shake", 2, false)
            || pattern(surface, "wave", 4, true)
            || zoom(surface));
    let school = mode == "school-speed"
        && (["rail", "lensflare", "end"].contains(&surface)
            || zoom(surface)
            || surface == "warpnext" && options.fairy_warp);
    let challenger = mode == "challenger"
        && ([
            "rail",
            "lensflare",
            "end",
            "start",
            "branch",
            "15",
            "raiil",
            "norain",
            "nosnow",
            "rail, norain",
            "warpnext",
        ]
        .contains(&surface)
            || zoom(surface));
    let class = if ["time-attack", "speed-team"].contains(&mode) || speed || school || challenger {
        classify(surface)
    } else {
        ""
    };
    if class == "flash" {
        return record(
            base,
            Rule {
                producer: "TRACKDATA#TRK-COURSE ToRoadRecord.surfaceTag",
                consumer: "process factor registry key 5".into(),
                owner: "process FactorRegistry LightFactor singleton",
                lifecycle: "four suffixes activate; one update per race frame including pause; accepted first-process zero fields",
                order: "after vehicle update, before stage publication",
                decision: Decision::Admit,
                reason: "route-event-flash",
            },
        );
    }
    let empty = surface.is_empty();
    let unclosed = mode == "school-speed" && !empty && !school;
    let rail = surface == "rail";
    let rain = class == "rain";
    let snow = class == "snow";
    let both = class == "rail-rain";
    let rain_live = options.rain_enabled;
    let snow_live = options.snow_enabled;
    let noop = class == "noop";
    let warp = class == "warpnext";
    let shake = class == "shake";
    let wave = class == "wave";
    let zoom = class == "zoom";
    let flare = class == "lensflare";
    let singleton = lens == 1;
    let consumer = if empty || noop {
        "no time-attack consumer"
    } else if flare {
        if singleton {
            "stage lens flare toggle"
        } else {
            "lens flare owner guard miss"
        }
    } else if snow {
        if snow_live {
            "snow effect toggle"
        } else {
            "snow owner guard miss"
        }
    } else if both {
        if rain_live {
            "rail consumer then rain effect toggle and surround rain cue"
        } else {
            "rail consumer; rain owner guard miss"
        }
    } else if rain {
        if rain_live {
            "rain effect toggle and surround rain cue"
        } else {
            "rain owner guard miss"
        }
    } else if warp {
        "warpnext state machine"
    } else if shake {
        "camera rig shake"
    } else if wave {
        "camera rig wave"
    } else if zoom {
        "camera rig consumes the current route surface for zoom"
    } else {
        "DRIVING#DRV-RAIL event service"
    };
    let lifecycle = if empty {
        "omitted"
    } else if noop {
        "finite dispatch miss"
    } else if flare {
        if singleton {
            "route in enables and out disables the lens flare lifecycle"
        } else {
            "finite dispatch miss when no exact ToDummy owner exists"
        }
    } else if rail {
        "rail listener active"
    } else if snow && snow_live {
        "route in disables and out restores the snow lifecycle"
    } else if snow {
        "finite dispatch miss when snow handle is -1"
    } else if both && rain_live {
        "rail runs first, then owner-backed norain lifecycle"
    } else if both {
        "rail executed; finite dispatch miss when rain handle is -1"
    } else if rain && rain_live {
        "route in disables and out restores; loop gain 0.2/1.0 and reduced-sound cue"
    } else if rain {
        "finite dispatch miss when rain handle is -1"
    } else if warp && options.fairy_warp {
        "fairy warp, drive reset and outTime/FOV phase; +ED only forces boostBlur eligibility"
    } else if warp {
        "500/2500/3000/4000ms actions; fail-closed when the 500ms camera is missing"
    } else if shake {
        "nested route gate and strict 10ms CRT-random camera offset"
    } else if wave {
        "route D1 toggle and native sine/axis/duration lifecycle"
    } else if zoom {
        "camera rig consumes the current route surface on every local camera update"
    } else {
        "listener not implemented"
    };
    let decision = if unclosed {
        Decision::Block
    } else if empty {
        Decision::Omit
    } else if rail
        || rain
        || snow
        || both
        || noop
        || warp
        || shake
        || wave
        || zoom
        || flare && lens <= 1
    {
        Decision::Admit
    } else {
        Decision::Block
    };
    let reason = if unclosed {
        "route-event-listener-unclosed"
    } else if empty {
        "route-event-empty"
    } else if rail {
        "route-event-rail"
    } else if both && rain_live {
        "route-event-rail-rain"
    } else if both {
        "route-event-rail"
    } else if rain && rain_live {
        "route-event-rain"
    } else if rain {
        "route-event-noop"
    } else if snow && snow_live {
        "route-event-snow"
    } else if snow || noop {
        "route-event-noop"
    } else if warp {
        "route-event-warpnext"
    } else if shake {
        "route-event-shake"
    } else if wave {
        "route-event-wave"
    } else if zoom {
        "route-event-zoom"
    } else if flare && singleton {
        "route-event-lensflare"
    } else if flare && lens == 0 {
        "route-event-noop"
    } else {
        "route-event-listener-unclosed"
    };
    record(
        base,
        Rule {
            producer: "TRACKDATA#TRK-COURSE ToRoadRecord.surfaceTag",
            consumer: (consumer).into(),
            owner: "course route section",
            lifecycle,
            order: "after vehicle update, before stage publication",
            decision,
            reason,
        },
    )
}
