//! A hit binds the target's firedkart controller, independent of the projectile
//! or blast model. The same motion can be sampled by several cars at different ages.
use super::*;
use openkart_race_engine::{resources::ResourceAsset, StaticGrid};
use openkart_simulation::race_driver::{Driver, ItemReaction, WaterEscape};
use std::sync::Arc;

// The inventory keeps the carrier icon. Its timed payload supplies the
// actual blast, motion track and escape window for every kart caught in it.
fn hit_item(name: &str) -> u32 {
    match name {
        "waterbombFly" => 121,
        _ => slot_icon(name) as u32,
    }
}

#[derive(Clone)]
struct Track {
    path: String,
    bytes: Arc<[u8]>,
    node: u32,
    scene: Option<u32>,
}

impl Track {
    fn load(c: &mut Client<'_>, root: &str, row: &Value) -> Option<Self> {
        let path = model_path(c, root, row, &["fired"])?;
        let file = c.find_exact(&path).ok()??;
        let asset = ResourceAsset::new("track", &file.bytes).ok()?;
        let requirements: Value = serde_json::from_str(&asset.scene_requirements().ok()?).ok()?;
        let node = requirements["nodes"]
            .as_array()?
            .iter()
            .find(|node| node["name"] == "firedkart")?["node"]
            .as_u64()?;
        Some(Self {
            path,
            bytes: file.bytes.into(),
            node: node.try_into().ok()?,
            scene: None,
        })
    }

    fn install<E: RaceEngine>(&mut self, s: &mut NativeSession<E>) -> Result<(), String> {
        // Different item variants often use the same motion. Only the current
        // simulation may supply its handle, including after a session rebuild.
        self.scene = Some(if let Some(&scene) = s.story_item_scenes.get(&self.path) {
            scene
        } else {
            let asset = ResourceAsset::new("track", &self.bytes).map_err(|e| e.to_string())?;
            let manifest = s
                .engine
                .simulation_raw_scene(s.session, &asset, &[])
                .map_err(|e| format!("{}: {e}", self.path))?;
            let value: Value = serde_json::from_str(&manifest).map_err(|e| e.to_string())?;
            let scene = value["scene"]
                .as_u64()
                .and_then(|n| n.try_into().ok())
                .ok_or("Missing item motion scene")?;
            s.story_item_scenes.insert(self.path.clone(), scene);
            scene
        });
        Ok(())
    }
}

#[derive(Clone, Default)]
pub(crate) struct Reactions {
    tracks: BTreeMap<&'static str, Track>,
    after_boost_ms: Option<u32>,
}

impl Reactions {
    // A scene handle is local to a simulation. Hash its source and selected
    // controller instead, in phase order, before or after installation.
    pub(super) fn fingerprint(&self) -> (Option<u32>, Vec<(&'static str, u32, [u8; 32])>) {
        use sha2::{Digest, Sha256};
        (
            self.after_boost_ms,
            self.tracks
                .iter()
                .map(|(&phase, t)| (phase, t.node, Sha256::digest(&t.bytes).into()))
                .collect(),
        )
    }
}

#[cfg(test)]
use game::stuns;
use game::{phase_impact, Impact};
impl Reactions {
    pub(crate) fn load(c: &mut Client<'_>, root: &str, index: usize, doc: &Value) -> Self {
        let state = |key: &str| {
            rows(doc, "state")
                .filter(|r| attr(r, "name") == Some(key))
                .nth(index)
        };
        let mut tracks = BTreeMap::new();
        for (phase, names) in [
            ("hit", &["Affect", "AffectMain", "StateAffect"][..]),
            ("small", &["AffectSmall", "Balloon"][..]),
            ("sub", &["AffectSub"][..]),
        ] {
            if let Some(track) = names
                .iter()
                .find_map(|name| state(name).and_then(|row| Track::load(c, root, row)))
            {
                tracks.insert(phase, track);
            }
        }
        // Most water variants bind the same firedkart for Affect and EscapeAffect.
        if let Some(row) = state("EscapeAffect") {
            if tracks
                .get("hit")
                .is_none_or(|t| Some(&t.path) != model_path(c, root, row, &["fired"]).as_ref())
            {
                if let Some(track) = Track::load(c, root, row) {
                    tracks.insert("escape", track);
                }
            }
        }
        Self {
            tracks,
            after_boost_ms: state("AfterBoost").and_then(|r| number(r, "life")),
        }
    }

    fn command(&self, name: &str, phase: &str, at: u32, life_ms: u32) -> ItemReaction {
        if matches!(phase, "headband" | "eat" | "eatBonus") {
            return ItemReaction::Observe;
        }
        let until = at.saturating_add(life_ms);
        if name == "areaUfo" && phase == "area" {
            return ItemReaction::AreaUfo { until };
        }
        if name == "lockdownRocket" {
            match phase {
                "sub" => return ItemReaction::LockdownDrag(Some(until)),
                "empSpecial" => return ItemReaction::LockdownDrag(None),
                _ => {}
            }
        }
        if name == "talisman" && phase == "escape" {
            return ItemReaction::EscapeTalisman { until };
        }
        let spin = match phase_impact(name, phase) {
            Impact::Other => return ItemReaction::Observe,
            Impact::Drag => {
                return ItemReaction::Drag {
                    until,
                    ufo: matches!(name, "ufo" | "areaUfo"),
                }
            }
            Impact::Shrink => return ItemReaction::Shrink { until },
            Impact::ClearUfo => return ItemReaction::ClearUfo,
            Impact::Push => return ItemReaction::ForceZone { at, life_ms },
            Impact::Reverse(longitudinal) => {
                return ItemReaction::Reverse {
                    until,
                    longitudinal,
                }
            }
            Impact::Stun if phase == "sub" => return ItemReaction::Drag { until, ufo: false },
            Impact::Stun => false,
            Impact::Spin => true,
        };
        let motion = self
            .tracks
            .get(phase)
            .or_else(|| self.tracks.get("hit"))
            .and_then(|track| Some((track.scene?, track.node)));
        let id = hit_item(name);
        let escape = WaterEscape::for_item(id).filter(|_| phase != "escape");
        let more_only =
            phase == "hit" && openkart_rules::item_authority::requires_more_recovery(id);
        let after_boost_ms = if more_only {
            // Some variants have no separate recovery row. Zero keeps the
            // landing window active without a separate animation deadline.
            Some(self.after_boost_ms.unwrap_or(0))
        } else if phase == "hit" && openkart_rules::item_authority::allows_landing_boost(id) {
            self.after_boost_ms
        } else {
            None
        };
        ItemReaction::Hit {
            at,
            life_ms,
            motion,
            spin,
            escape,
            after_boost_ms,
            more_only,
        }
    }

    pub(crate) fn hit<E: RaceEngine>(
        &mut self,
        s: &mut NativeSession<E>,
        fleet: u32,
        c: &mut Cast,
        now: u32,
        others: &[Value],
    ) -> Result<(), String> {
        let life = c.end.saturating_sub(now);
        if life == 0 {
            return Ok(());
        }
        let key = if self.tracks.contains_key(c.phase) {
            c.phase
        } else {
            "hit"
        };
        if c.impact_anchor.is_some() {
            if let Some(track) = self.tracks.get_mut(key) {
                track.install(s)?;
            }
        }
        let command = self.command(&c.name, c.phase, s.last.time_ms as u32, life);
        if matches!(command, ItemReaction::Observe) {
            return Ok(());
        }
        if c.target == 0 {
            let anchor = s
                .engine
                .story_item_reaction(s.session, s.race, command)
                .map_err(|e| e.to_string())?;
            if matches!(command, ItemReaction::Hit { .. }) {
                // Another hit or an active reset already owns this kart.
                if anchor.is_none() {
                    c.end = now;
                }
                c.impact_anchor = anchor;
            }
        } else {
            let index = c.target - 1;
            let actor = others.get(index).ok_or("Unknown story item recipient")?;
            let op = match command {
                ItemReaction::LockdownDrag(None) => {
                    json!({"op":"clear-item","index":index,"item":slot_icon(&c.name) as u32})
                }
                ItemReaction::ClearUfo => {
                    s.engine
                        .story_fleet_command(
                            fleet,
                            &json!({"op":"clear-item","index":index,"item":26}).to_string(),
                        )
                        .map_err(|e| e.to_string())?;
                    json!({"op":"clear-item","index":index,"item":3})
                }
                ItemReaction::AreaUfo { until } => {
                    json!({"op":"item","index":index,"item":26,"state":"AreaAffect","at":now,"until":until,"eventId":c.id})
                }
                ItemReaction::ForceZone { life_ms, .. } => {
                    json!({"op":"force-zone","index":index,"life":life_ms,"at":now})
                }
                ItemReaction::LockdownDrag(Some(_))
                | ItemReaction::Drag { .. }
                | ItemReaction::Shrink { .. }
                | ItemReaction::Reverse { .. } => {
                    json!({"op":"item","index":index, "item":slot_icon(&c.name) as u32,"at":now,"until":c.end,
                    "eventId": c.id })
                }
                ItemReaction::Hit {
                    motion: Some((scene, node)),
                    spin,
                    ..
                } => {
                    if actor["itemActive"] == false {
                        c.end = now;
                        return Ok(());
                    }
                    let basis = std::array::from_fn(|i| vec3(&actor["rotation"][i]));
                    let anchor =
                        Driver::kart_anchor_from_client(vec3(&actor["position"]), basis, !spin);
                    c.impact_anchor = Some(anchor);
                    json!({"op":"affect","index":index,"effect":{
                        "at":c.impact,"until":c.end,"scene":scene,"node":node,
                        "banana":spin,"anchor":anchor,"fall":true
                    }})
                }
                ItemReaction::Hit { .. }
                    if matches!(c.name.as_str(), "talisman" | "thunderbolt") =>
                {
                    json!({"op":"item","index":index,"item":slot_icon(&c.name) as u32,"until":c.end,"at":now})
                }
                ItemReaction::Hit { .. } => json!({"op":"slow","index":index,"until":c.end}),
                _ => return Err("Invalid story hit reaction".into()),
            };
            s.engine
                .story_fleet_command(fleet, &op.to_string())
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

/// An accepted steering escape can release the physical effect between host
/// ticks. Retire only the local hit; the area blast and remote hits keep running.
pub(crate) fn update<E: RaceEngine>(
    s: &mut NativeSession<E>,
    casts: &mut [Cast],
    now: u32,
) -> Result<(), String> {
    for c in casts.iter_mut().filter(|c| {
        c.target == 0
            && c.hit
            && c.end > now
            && c.impact_anchor.is_some()
            && c.phase == "hit"
            && WaterEscape::for_item(hit_item(&c.name)).is_some()
    }) {
        if s.engine
            .story_item_reaction(s.session, s.race, ItemReaction::Observe)
            .map_err(|e| e.to_string())?
            .is_none()
        {
            c.end = now;
        }
    }
    Ok(())
}

/// Grid motion sources belong to this world for the whole race. Replay snapshots
/// hold only the driver's active hit, its local age and actual accepted inputs.
#[derive(Default)]
pub(crate) struct MotionBank(pub(super) BTreeMap<String, Reactions>);

impl MotionBank {
    pub(crate) fn install(&mut self, grid: &mut StaticGrid) -> Result<(), String> {
        let mut scenes = BTreeMap::new();
        for (name, reactions) in &mut self.0 {
            for (phase, track) in &mut reactions.tracks {
                if *phase == "sub"
                    || !matches!(phase_impact(name, phase), Impact::Spin | Impact::Stun)
                {
                    continue;
                }
                let scene = match scenes.get(&track.path) {
                    Some(scene) => *scene,
                    None => {
                        let asset =
                            ResourceAsset::new("track", &track.bytes).map_err(|e| e.to_string())?;
                        let scene = grid.install_item_motion(&asset)?;
                        scenes.insert(track.path.clone(), scene);
                        scene
                    }
                };
                track.scene = Some(scene);
            }
        }
        Ok(())
    }

    pub(crate) fn command(&self, name: &str, phase: &str, at: u32, life_ms: u32) -> ItemReaction {
        self.0
            .get(name)
            .unwrap_or(&Reactions::default())
            .command(name, phase, at, life_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires P3563 and isolated ghost storage"]
    fn motion_changes_reject_admission_but_scene_ids_do_not() -> Result<(), String> {
        use crate::{
            authority::Limits,
            host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, VehicleId},
            PreparedRace, RaceOptions,
        };
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
        let mut prepared = PreparedRace::load(
            data.as_ref(),
            "village_R01",
            "dragonSaberX",
            "bazzi",
            RaceOptions::new(1),
            Region::Cn,
        )?;
        let session = prepared.session()?;
        let parameters = session.item_parameters.unwrap();
        let roster = Roster::new(
            RaceId(7),
            vec![Entry {
                slot: 0,
                participant: ParticipantId(1),
                vehicle: VehicleId(1),
            }],
        )?;
        let mut authority = prepared.authority(
            roster,
            Policy {
                ahead: 2,
                hold_steps: 1,
            },
            Limits {
                loading_steps: 10,
                grace_steps: 50,
                first_finish_steps: None,
                finish_steps: 250,
            },
        )?;
        let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
        let mut bank = RaceItems::field(
            &mut client,
            "village_R01",
            "dragonSaberX",
            1,
            &[[1e5; 3]],
            false,
        )?;
        authority.enable_items(7, vec![[1e5; 3]])?;

        // Rebuild both digests outside Rust, using only local runtime data.
        // Pass the exact table bytes on stdin to preserve their float encoding.
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let script = r#"
import hashlib, json, struct, sys
def digest(data):
    return hashlib.sha256(data).digest()
def encode(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':')).encode()
rules, expected, boxes, start, params = json.loads(sys.stdin.buffer.readline())
tables = sys.stdin.buffer.read()
layout = digest(b'openkart.layout/1\0' + b''.join(struct.pack('<3d', *xyz) for xyz in boxes))
assert list(layout) == rules['items']['layout']
item = digest(b'openkart.items/1\0' + layout + struct.pack('<2d', *start) + encode(params) + digest(tables))
assert list(item) == rules['items']['digest']
assert list(digest(b'openkart.match/1\0' + encode(rules))) == expected
"#;
        let rules = &authority.manifest().rules;
        let start = session.item_start;
        let mut vector = serde_json::to_vec(&(
            rules,
            rules.digest(),
            &bank.rules.cubes,
            [start.duration_ms, start.forward_accel],
            parameters,
        ))
        .map_err(|e| e.to_string())?;
        vector.push(b'\n');
        vector.extend(bank.rules_fingerprint()?);
        let mut child = Command::new("python3")
            .args(["-c", script])
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&vector)
            .map_err(|e| e.to_string())?;
        assert!(child.wait().map_err(|e| e.to_string())?.success());

        let check = |bank: &RaceItems| -> Result<(), String> {
            let mut candidate = authority.manifest().clone();
            candidate.rules.items.as_mut().unwrap().digest =
                bank.item_digest(parameters, session.item_start)?;
            authority.manifest().validate(&candidate)
        };
        let original = bank.motion.0["rocket"].clone();
        check(&bank)?;
        for change in 0..4 {
            let motion = bank.motion.0.get_mut("rocket").unwrap();
            *motion = original.clone();
            let t = motion.tracks.get_mut("hit").unwrap();
            match change {
                0 => t.scene = Some(91),
                1 => t.node += 1,
                2 => Arc::make_mut(&mut t.bytes)[0] ^= 1,
                _ => motion.after_boost_ms = Some(741),
            }
            if change == 0 {
                check(&bank)?;
            } else {
                assert!(check(&bank).unwrap_err().contains("rules.items.digest"));
            }
        }
        Ok(())
    }

    #[test]
    fn fly_payload_escape_uses_the_attached_bomb_window() {
        let bank = Reactions::default();
        for (name, presses, delay) in [
            ("waterFly", 7, 500),
            ("snowWaterFly", 7, 500),
            ("waterbombFly", 11, 750),
            ("waterBomb", 11, 500),
        ] {
            let ItemReaction::Hit {
                escape: Some(rule), ..
            } = bank.command(name, "hit", 0, 1000)
            else {
                panic!("missing escape for {name}");
            };
            assert_eq!(
                (rule.presses(), rule.delay_ms(1000)),
                (presses, delay),
                "{name}"
            );
        }
        assert!(matches!(
            bank.command("waterbombFly", "escape", 0, 1000),
            ItemReaction::Hit { escape: None, .. }
        ));
    }

    #[test]
    fn special_impact_profiles_do_not_inherit_their_base_models_abilities() {
        let bank = Reactions::default();
        let hit = |name, phase| bank.command(name, phase, 100, 400);
        for name in ["timeBomb", "infectedBomb", "snowBomb"] {
            assert!(matches!(
                hit(name, "hit"),
                ItemReaction::Hit {
                    more_only: true,
                    after_boost_ms: Some(0),
                    ..
                }
            ));
            assert!(matches!(
                hit(name, "escape"),
                ItemReaction::Hit {
                    after_boost_ms: None,
                    ..
                }
            ));
        }
        assert!(matches!(
            hit("areaUfo", "area"),
            ItemReaction::AreaUfo { .. }
        ));
        for phase in ["hit", "bonus"] {
            assert!(matches!(
                hit("areaUfo", phase),
                ItemReaction::Drag { ufo: true, .. }
            ));
        }
        assert!(matches!(hit("ufo", "headband"), ItemReaction::Observe));
        assert!(matches!(
            hit("ufo", "bonus"),
            ItemReaction::Drag { ufo: true, .. }
        ));
        assert!(matches!(hit("mine", "eatBonus"), ItemReaction::Observe));
        assert!(matches!(
            hit("rocket", "hit"),
            ItemReaction::Hit { spin: false, .. }
        ));
        assert!(matches!(
            hit("blockRocket", "hit"),
            ItemReaction::Drag {
                ufo: false,
                until: 500
            }
        ));
        assert!(matches!(
            hit("ufo", "hit"),
            ItemReaction::Drag {
                ufo: true,
                until: 500
            }
        ));
        assert!(matches!(hit("emp", "hit"), ItemReaction::ClearUfo));
        assert!(matches!(
            hit("lockdownRocket", "sub"),
            ItemReaction::LockdownDrag(Some(500))
        ));
        assert!(matches!(
            hit("lionMaskRocket", "hit"),
            ItemReaction::Hit { spin: true, .. }
        ));
        assert!(matches!(
            hit("waterBomb", "hit"),
            ItemReaction::Hit {
                escape: Some(WaterEscape::Bomb),
                ..
            }
        ));
        assert!(matches!(
            hit("waterBomb", "escape"),
            ItemReaction::Hit { escape: None, .. }
        ));
        assert!(matches!(
            hit("devil", "hit"),
            ItemReaction::Reverse {
                longitudinal: false,
                until: 500
            }
        ));
        assert!(matches!(
            hit("newDevil", "hit"),
            ItemReaction::Reverse {
                longitudinal: true,
                until: 500
            }
        ));
        assert!(matches!(
            hit("forceZone", "hit"),
            ItemReaction::ForceZone {
                at: 100,
                life_ms: 400
            }
        ));
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn pack_target_tracks_cover_all_lifting_and_spinning_hits() -> Result<(), String> {
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
        let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
        let mut bank = RaceItems::field(
            &mut client,
            "village_R01",
            "dragonSaberX",
            1,
            &[[1e5; 3]],
            false,
        )?;
        bank.pool
            .extend(draw::read(&mut client, "team2")?.names().cloned());
        bank.rules.karts = bank.rules.bonuses.keys().copied().collect();
        bank.load_gear(&mut client)?;
        let mut checked = BTreeSet::new();
        for name in bank.rules.defs.keys() {
            if !stuns(name) || matches!(name.as_str(), "barricade" | "talisman" | "thunderbolt") {
                continue;
            }
            assert!(
                bank.motion.0[name].tracks.contains_key("hit"),
                "missing firedkart for {name}"
            );
            checked.insert(name.as_str());
        }
        for name in ["rocket", "banana", "mine", "waterBomb", "waterFly"] {
            assert!(checked.contains(name), "{name} was never covered");
        }
        for name in [
            "rocket",
            "guideRocket",
            "cokeRocket",
            "cokeRocketWorldCup",
            "blockRocket",
            "randomRocket",
            "lockdownRocket",
        ] {
            assert!(
                bank.motion.0[name].tracks.contains_key("small"),
                "{name} missing balloon reaction"
            );
        }
        Ok(())
    }
}
