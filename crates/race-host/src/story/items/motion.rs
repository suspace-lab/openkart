//! A hit binds the target's firedkart controller, independent of the projectile
//! or blast model. The same motion can be sampled by several cars at different ages.
use super::*;
use openkart_race_engine::{resources::ResourceAsset, StaticGrid};
use openkart_simulation::race_driver::{Driver, ItemReaction, WaterEscape};
use std::sync::Arc;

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Impact {
    Other,
    Drag,
    Shrink,
    Stun,
    Spin,
    Reverse(bool),
    Push,
    ClearUfo,
}

// Keep this exhaustive. Adding an item to the pool requires choosing its
// on-contact behaviour even when its only effect is handled by the item clock.
fn impact(name: &str) -> Impact {
    use Item::*;
    let Some(item) = Item::parse(name) else {
        return Impact::Other;
    };
    match item {
        Shield | Magnet | Angel | Booster | GoldShield | ProtectShield | SuperShield
        | AnimalBooster | Oil | DarkCloud | Cloud2 | DarkCloud2 | TigerGhost | Scanning
        | SlotLock => Impact::Other,
        Emp => Impact::ClearUfo,
        ForceZone => Impact::Push,
        Devil | NewDevil => Impact::Reverse(item == NewDevil),
        Ufo | TigerRocket | DeliveryRocket | DinoClawRocket | PantherRocket | HoneyBee
        | BlockRocket => Impact::Drag,
        Snowman => Impact::Shrink,
        Siren | SirenShield | LionMaskRocket | Banana | BigBanana => Impact::Spin,
        Rocket | WaterFly | WaterBomb | CandyRocket | CokeBomb | CokeRocket
        | CokeRocketWorldCup | DinoEggRocket | FoxTailRocket | GoldRocket | InfectedBomb
        | InfectedWaterFly | LockdownRocket | PrisonBomb | PumpkinBomb | SnowBomb
        | SnowWaterFly | SuperMagnet | Talisman | Thunderbolt | WaterbombFly | GuideRocket
        | Mine | WaterMine | DuckMine | GoldEggMine | EggMine | SpringMine | CogWheelMine
        | Barricade | AbyssBarricade | TimeBomb | TimeCokeBomb | TimeInfectedBomb
        | TimeSnowBomb | RandomRocket => Impact::Stun,
    }
}

pub(super) fn stuns(name: &str) -> bool {
    matches!(impact(name), Impact::Stun | Impact::Spin)
}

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
        let spin = match impact(name) {
            Impact::Other => return ItemReaction::Observe,
            Impact::Drag => {
                return ItemReaction::Drag {
                    until,
                    ufo: name == "ufo",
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
        let id = slot_icon(name) as u32;
        let escape = WaterEscape::for_item(id).filter(|_| phase != "escape");
        let recovery = phase == "hit" && openkart_rules::item_authority::allows_landing_boost(id);
        ItemReaction::Hit {
            at,
            life_ms,
            motion,
            spin,
            escape,
            after_boost_ms: if recovery { self.after_boost_ms } else { None },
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
        let life = c.end.saturating_sub(c.impact);
        if life == 0 {
            return Ok(());
        }
        let key = if self.tracks.contains_key(c.phase) {
            c.phase
        } else {
            "hit"
        };
        if stuns(&c.name) && c.phase != "sub" {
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
                ItemReaction::ClearUfo => json!({"op":"clear-item","index":index,"item":3}),
                ItemReaction::ForceZone { life_ms, .. } => {
                    json!({"op":"force-zone","index":index,"life":life_ms,"at":now})
                }
                ItemReaction::Drag { .. }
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
            && WaterEscape::for_item(slot_icon(&c.name) as u32).is_some()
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
pub(crate) struct MotionBank(BTreeMap<String, Reactions>);

impl MotionBank {
    pub(crate) fn from_items(bank: &RaceItems) -> Self {
        Self(
            bank.defs
                .iter()
                .map(|(name, d)| (name.clone(), d.motion.clone()))
                .collect(),
        )
    }

    pub(crate) fn install(&mut self, grid: &mut StaticGrid) -> Result<(), String> {
        let mut scenes = BTreeMap::new();
        for (name, reactions) in &mut self.0 {
            if !stuns(name) {
                continue;
            }
            for (phase, track) in &mut reactions.tracks {
                if *phase == "sub" {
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
        let parameters = prepared.session()?.item_parameters.unwrap();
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
        let mut peer = authority.manifest().clone();
        authority.enable_items(7, vec![[1e5; 3]])?;
        peer.seeds.clone_from(&authority.manifest().seeds);
        let check = |bank: &RaceItems| -> Result<(), String> {
            let mut candidate = peer.clone();
            candidate
                .simulation
                .push_str(&bank.simulation_suffix(parameters)?);
            authority.manifest().validate(&candidate)
        };
        let original = bank.defs["rocket"].motion.clone();
        check(&bank)?;
        for change in 0..4 {
            let motion = &mut bank.defs.get_mut("rocket").unwrap().motion;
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
                assert!(check(&bank).unwrap_err().contains("simulation"));
            }
        }
        Ok(())
    }

    #[test]
    fn special_impact_profiles_do_not_inherit_their_base_models_abilities() {
        let bank = Reactions::default();
        let hit = |name, phase| bank.command(name, phase, 100, 400);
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
            ItemReaction::Drag { ufo: false, .. }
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
            .extend(Draws::read(&mut client, "team2")?.names().cloned());
        bank.karts = bank.bonuses.keys().copied().collect();
        bank.load_gear(&mut client)?;
        let mut checked = BTreeSet::new();
        for (name, d) in &bank.defs {
            if !stuns(name) || matches!(name.as_str(), "barricade" | "talisman" | "thunderbolt") {
                continue;
            }
            assert!(
                d.motion.tracks.contains_key("hit"),
                "missing firedkart for {name}"
            );
            checked.insert(name.as_str());
        }
        for name in ["rocket", "banana", "mine", "waterBomb", "waterFly"] {
            assert!(checked.contains(name), "{name} was never covered");
        }
        for name in ["rocket", "guideRocket"] {
            assert!(
                bank.defs[name].motion.tracks.contains_key("small"),
                "{name} missing balloon reaction"
            );
        }
        Ok(())
    }
}
