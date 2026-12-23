//! Bind the sound of the object, its user and its target independently. The
//! desktop drains the keys once per update, after all simultaneous casts.
use super::{attr, rows, BTreeMap, Client, Value};
use crate::host::map_items::sound;

type Sounds = BTreeMap<String, String>;

// Some tables refer to a cue in another item's bank, e.g. the fly's
// EscapeAffect uses the same "trapped" clip as the water bomb.
fn resolve(client: &mut Client<'_>, root: &str, stem: &str) -> Option<String> {
    sound(client, root, stem).ok().or_else(|| {
        let family = match (root, stem) {
            (_, "shield") => "shield",
            ("oil", "eat" | "firing") => "banana",
            (_, "trapped") => "waterBomb",
            _ => return None,
        };
        sound(client, family, stem).ok()
    })
}

fn key(name: &str, phase: &str) -> String {
    match phase {
        "use" => name.to_owned(),
        "eaten" | "balloon-0" | "balloon-1" => phase.to_owned(),
        _ => format!("{name}-{phase}"),
    }
}

pub(super) fn bind(
    client: &mut Client<'_>,
    sounds: &mut Sounds,
    name: &str,
    root: &str,
    index: usize,
    doc: &Value,
) {
    let mut occurrences = BTreeMap::new();
    for row in rows(doc, "state") {
        let Some(state) = attr(row, "name") else {
            continue;
        };
        let n = occurrences.entry(state).or_insert(0);
        *n += 1;
        if *n != index + 1 {
            continue;
        }
        if state == "Aim" {
            for (i, phase) in ["aiming", "inrange", "ontarget", "misfire"]
                .iter()
                .enumerate()
            {
                if let Some(path) =
                    attr(row, &format!("auxFx{i}")).and_then(|stem| resolve(client, root, stem))
                {
                    sounds.insert(key(name, phase), path);
                }
            }
        }
        let phase = match state.strip_prefix("State").unwrap_or(state) {
            "Affect" | "AffectMain" => "hit",
            "AffectSub" => "sub",
            "BonusAffect" => "bonus",
            "BobusAffect" if name == "areaUfo" => "bonus",
            "AreaAffect" if name == "areaUfo" => "area",
            "HeadBandAffect" => "headband",
            "EatBonus" => "eatBonus",
            "RocketSpecialShield" => "rocketSpecial",
            "EmpSpecialShield" => "empSpecial",
            "EmpShield" => "empShield",
            "EmpIgnore" => "empIgnore",
            "SetEmp" => "set",
            "AffectSmall" | "Balloon" => "small",
            "EscapeAffect" | "EscapeTerm" | "Escape" => "escape",
            "Shield" | "Defend" | "RocketShield" => "guard",
            "SpecialShield" => "special",
            "AfterBoost" if root == "infectedWaterFly" => "post",
            "Preaffect" => "pre",
            "PostAffect" | "Postaffect" => "post",
            "Remove" | "End" => "disappear",
            "Warning" | "Alert" => "warn",
            s => &s.to_ascii_lowercase(),
        };
        // The receiving kart carries the payload. Its timer and blast
        // belong to that listener, even though the fly retains its owner.
        let (phase, item_role) = match (root, phase) {
            ("timeFlyBomb", "use") => ("countdown", ":target"),
            ("timeFlyBomb", "set") => ("set", ":target"),
            ("timeFlyBomb", _) if phase != "hit" => continue,
            ("block", _) if phase != "hit" => continue,
            _ => (phase, ""),
        };
        let base = key(name, phase);
        // For Eat, the firing kart is the one consuming the obstacle.
        let firing = if matches!(phase, "eat" | "eatBonus") {
            ":target"
        } else {
            ":owner"
        };
        for (field, role) in [
            ("itemFx", item_role),
            ("firingFx", firing),
            ("firedFx", ":target"),
        ] {
            let Some(stem) = attr(row, field).filter(|s| !s.is_empty()) else {
                continue;
            };
            if let Some(path) = resolve(client, root, stem) {
                sounds.insert(format!("{base}{role}"), path);
            } else {
                eprintln!("item {name} {state}: unresolved {field}={stem}");
            }
        }
    }
    let rocket = root == "rocket" || root.ends_with("Rocket");
    if rocket {
        // Some transformed rockets have empty Affect and AffectSmall rows
        // but still supply their own explosion in the sound bank.
        for phase in ["hit", "small"] {
            if !has_phase(sounds, name, phase) {
                if let Some(path) = resolve(client, root, "exploding") {
                    sounds.insert(key(name, phase), path);
                }
            }
        }
    }
    // Empty states may still have a distinct victim clip in the item bank.
    let hit_stem = match root {
        "ufo" => Some("normalAffecting"),
        "honeyBee" => Some("rocketuse"),
        _ => None,
    };
    if !has_phase(sounds, name, "hit") {
        if let Some(path) = hit_stem.and_then(|stem| resolve(client, root, stem)) {
            sounds.insert(key(name, "hit") + ":target", path);
        }
    }
    if root == "ufo" && !has_phase(sounds, name, "headband") {
        if let Some(path) = resolve(client, root, "headBandAffecting") {
            sounds.insert(key(name, "headband") + ":target", path);
        }
    }
    if !has_phase(sounds, name, "guard") {
        for role in ["", ":owner", ":target"] {
            if let Some(path) = sounds.get(&(key(name, "special") + role)).cloned() {
                sounds.insert(key(name, "guard") + role, path);
            }
        }
    }
    if !has_phase(sounds, name, "guard") {
        if let Some(path) = resolve(client, "shield", "shield") {
            sounds.insert(key(name, "guard") + ":target", path);
        }
    }
    // The fly has no Warning row and the rocket's Alert is silent. On the
    // receiving kart, play their flight clip on approach instead of at launch.
    if (rocket || root.ends_with("Fly") || matches!(root, "honeyBee" | "snowman"))
        && root != "lionMaskRocket"
        && !has_phase(sounds, name, "warn")
    {
        if let Some(path) = sounds.get(name).cloned() {
            sounds.insert(key(name, "warn"), path);
        }
    }
}

fn has_phase(sounds: &Sounds, name: &str, phase: &str) -> bool {
    let base = key(name, phase);
    ["", ":owner", ":target"]
        .iter()
        .any(|role| sounds.contains_key(&format!("{base}{role}")))
}

pub(super) fn emit(
    sounds: &Sounds,
    cues: &mut Vec<String>,
    name: &str,
    phase: &str,
    owner: usize,
    target: usize,
) {
    if owner != 0 && target != 0 || phase == "warn" && (owner == 0 || target != 0) {
        return;
    }
    let phase = if phase == "special" && !has_phase(sounds, name, phase) {
        "guard"
    } else {
        phase
    };
    let base = key(name, phase);
    for (role, audible) in [("", true), (":owner", owner == 0), (":target", target == 0)] {
        if !audible {
            continue;
        }
        let id = format!("{base}{role}");
        let Some(path) = sounds.get(&id) else {
            continue;
        };
        // The live lock snapshot owns this sample. Replaying cue history
        // after a skipped frame must never resurrect an expired cast.
        if path.eq_ignore_ascii_case("sound_/fx/item/magnet/using.ogg") {
            continue;
        }
        if phase == "use"
            && owner != 0
            && (name == "lionMaskRocket"
                || sounds.get(&key(name, "warn")) == Some(path)
                || sounds.get(&(key(name, "warn") + ":target")) == Some(path))
        {
            continue;
        }
        // Multiple roles in one launch may reference the same sample.
        if !cues.iter().any(|queued| sounds.get(queued) == Some(path)) {
            cues.push(id);
        }
    }
}

#[cfg(test)]
use super::game::{should_warn, Cast};
#[cfg(all(test, feature = "desktop"))]
impl super::RaceItems {
    pub(crate) fn all_item_cues(client: &mut Client<'_>) -> Result<Self, String> {
        let mut bank = Self::from_pack(
            client,
            None,
            "desert_I01",
            false,
            vec![0],
            false,
            super::Purpose::Story,
        )?;
        bank.pool
            .extend(super::draw::read(client, "team2")?.names().cloned());
        bank.rules.karts = bank.rules.bonuses.keys().copied().collect();
        bank.load_gear(client)?;
        // Boosters play via the kart's propulsion audio. All other pickups,
        // kart conversions and chained rewards should have their own cue.
        for name in bank.rules.defs.keys() {
            let phase = match name.as_str() {
                "shield" | "superShield" => "guard",
                "sirenShield" => "siren",
                "scanning" => "hit",
                _ => "use",
            };
            assert!(
                has_phase(&bank.media.sounds, name, phase),
                "no {phase} sound for {name}"
            );
        }
        Ok(bank)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magnet_history_preserves_aim_but_cannot_restart_a_lock() {
        let sounds = Sounds::from([
            ("magnet".into(), "sound_/fx/item/magnet/using.ogg".into()),
            (
                "magnet-aiming".into(),
                "sound_/fx/item/magnet/aiming.ogg".into(),
            ),
        ]);
        let mut cues = vec![];
        emit(&sounds, &mut cues, "magnet", "aiming", 0, 1);
        emit(&sounds, &mut cues, "magnet", "use", 0, 1);
        emit(&sounds, &mut cues, "magnet", "use", 1, 0);
        assert_eq!(cues, ["magnet-aiming"]);
    }

    #[test]
    fn incoming_clip_is_timed_once_for_the_victim_and_immediate_for_the_owner() {
        let sounds = Sounds::from([
            ("waterFly".into(), "flight".into()),
            ("waterFly-warn".into(), "flight".into()),
            ("waterFly-hit:target".into(), "bubble".into()),
        ]);
        let mut cues = vec![];
        emit(&sounds, &mut cues, "waterFly", "use", 0, 1);
        emit(&sounds, &mut cues, "waterFly", "warn", 0, 1);
        assert_eq!(cues, ["waterFly"]);
        cues.clear();
        emit(&sounds, &mut cues, "waterFly", "use", 1, 0);
        assert!(cues.is_empty());
        let mut cast = Cast {
            id: 1,
            start: 350,
            impact: 2350,
            end: 3350,
            owner: 1,
            target: 0,
            hit: false,
            warned: false,
            headband_pending: false,
            launched: true,
            contacts: 0,
            siren_guarded: 0,
            impact_anchor: None,
            owner_trigger_at: None,
            mine_up: None,
            mine_launch: None,
            banana_pose: None,
            cloud: None,
            phase: "hit",
            flight: Some(
                super::super::ItemFlightState::new(
                    super::super::FlightKind::WaterFly,
                    350.,
                    2000.,
                    super::super::identity_mat4(),
                    None,
                )
                .unwrap(),
            ),
            name: "waterFly".into(),
            from: [0.; 3],
        };
        assert!(!should_warn(&cast, 1349));
        assert!(!should_warn(&cast, 2350));
        assert!(should_warn(&cast, 1412));
        emit(&sounds, &mut cues, &cast.name, "warn", 1, 0);
        cast.warned = true;
        assert!(!should_warn(&cast, 1800));
        assert_eq!(cues, ["waterFly-warn"]);
        cues.clear();
        emit(&sounds, &mut cues, &cast.name, "hit", 1, 0);
        assert_eq!(cues, ["waterFly-hit:target"]);
    }

    #[test]
    fn immunity_prefers_the_special_clip_but_can_use_regular_defense() {
        let sounds = Sounds::from([
            ("waterBomb-guard:target".into(), "shield".into()),
            ("devil-guard:target".into(), "shield".into()),
            ("devil-special:target".into(), "trapped".into()),
        ]);
        let mut cues = vec![];
        emit(&sounds, &mut cues, "waterBomb", "special", 1, 0);
        emit(&sounds, &mut cues, "devil", "special", 1, 0);
        assert_eq!(cues, ["waterBomb-guard:target", "devil-special:target"]);
    }

    #[test]
    fn caster_and_victim_receive_different_cues_and_double_shots_do_not_clip() {
        let sounds = Sounds::from([
            ("ufo:owner".into(), "using".into()),
            ("ufo:target".into(), "affecting".into()),
            ("rocket-hit".into(), "explosion".into()),
            ("rocket-small".into(), "explosion".into()),
            ("lionMaskRocket".into(), "flight".into()),
        ]);
        let mut cues = vec![];
        emit(&sounds, &mut cues, "ufo", "use", 2, 1);
        emit(&sounds, &mut cues, "lionMaskRocket", "use", 1, 0);
        assert!(cues.is_empty());
        emit(&sounds, &mut cues, "ufo", "use", 0, 1);
        assert_eq!(cues, ["ufo:owner"]);
        cues.clear();
        emit(&sounds, &mut cues, "ufo", "use", 1, 0);
        emit(&sounds, &mut cues, "rocket", "hit", 1, 0);
        emit(&sounds, &mut cues, "rocket", "small", 1, 0);
        assert_eq!(cues, ["ufo:target", "rocket-hit"]);
    }
}
