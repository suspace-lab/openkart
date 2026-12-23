use super::*;
use openkart_rules::item_presentation::{
    identity_mat4, place_world_matrix,
    projectile::{item_cube_anchor, mat4_set_position},
    FlightKind, ItemFlightState,
};

pub(crate) fn anchor([x, y, z]: Point, now: u32) -> [f64; 16] {
    place_world_matrix(item_cube_anchor([x, -z, y], now.into()))
}
fn matrix([x, y, z]: Point) -> [f64; 16] {
    let mut m = identity_mat4();
    mat4_set_position(&mut m, [x, -z, y]);
    m
}
fn variant(name: &str) -> (&str, usize) {
    match name {
        "bigBanana" => ("banana", 3),
        "duckMine" => ("mine", 2),
        "eggMine" => ("mine", 3),
        "goldEggMine" => ("mine", 4),
        "springMine" => ("mine", 7),
        "cogWheelMine" => ("mine", 8),
        "darkCloud2" => ("cloud2", 1),
        "rainbowCloud2" => ("cloud2", 2),
        "tigerGhost" => ("ghost", 1),
        "randomRocket" => ("rocket", 2),
        "darkCloud" => ("cloud", 1),
        "rainbowCloud" => ("cloud", 2),
        "guideRocket" => ("rocket", 1),
        "superMagnet" => ("superMag", 0),
        "blockRocket" => ("rocket", 3),
        "protectShield" => ("goldShield", 1),
        "superShield" => ("shield", 1),
        "candyRocket" => ("goldRocket", 1),
        "dinoEggRocket" => ("goldRocket", 2),
        "foxTailRocket" => ("goldRocket", 3),
        "cokeRocketWorldCup" => ("cokeRocket", 1),
        "prisonBomb" => ("waterBomb", 2),
        "pumpkinBomb" => ("infectedBomb", 1),
        _ => (name, 0),
    }
}
mod audio;
mod draw;
mod gear;
#[cfg(test)]
mod icons;
mod opening;
pub use game::ItemView;
use game::{diff, slot_icon, validation, Bonus, Cast, Definition, Draws, ItemRules};
pub(crate) use gear::Rider;
pub(crate) use openkart_rules::race_items as game;
pub(crate) mod motion;
mod visuals;
use game::{Action, Item, ItemState, Racer};
use visuals::Visual;

use std::collections::{BTreeMap, BTreeSet};

type Point = [f64; 3];
#[derive(Default, Clone, Debug, Serialize)]
pub struct Stats {
    pub cubes: usize,
    pub targets: usize,
    pub destroyed: usize,
    pub ammo: u32,
    pub collected: u32,
    pub used: u32,
    pub blocked: u32,
    pub ai_used: u32,
    pub inventory: Vec<String>,
    pub conversions: usize,
    pub extra_shots: u32,
    pub balloon_pops: u32,
    pub reduced_hits: u32,
    pub hits: u32,
    pub warnings: u32,
    pub rewards: u32,
    pub model_count: usize,
    pub sound_count: usize,
}
fn probability(raw: &str) -> Option<u32> {
    raw.split(',')
        .next()?
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|n| *n <= 100)
}
pub(crate) struct Cube {
    pub pos: Point,
    pub ready: u32,
}
// C2BEF9 always loads rockets. Only subsequent cube pickups use +B18.
struct AttackSlot {
    aim: game::Aim,
    id: u32,
    count: u32,
    pickup_id: u32,
}
impl AttackSlot {
    fn new(count: u32, configured: Option<u32>) -> Self {
        Self {
            aim: game::Aim::Idle,
            id: 7,
            count,
            pickup_id: configured.filter(|id| (1..139).contains(id)).unwrap_or(7),
        }
    }
    fn trigger(&mut self, pressed: bool, held: bool, cancel: bool, target: Option<usize>) -> bool {
        let was_aiming = std::mem::take(&mut self.aim) != game::Aim::Idle;
        if cancel || self.count == 0 {
            return false;
        }
        if self.id != 7 {
            return pressed;
        }
        if !pressed && !was_aiming {
            return false;
        }
        if held {
            self.aim = target.map_or(game::Aim::Seeking, game::Aim::Locked);
            false
        } else {
            target.is_some()
        }
    }
    fn pickup(&mut self) {
        self.id = self.pickup_id;
        self.count = self.count.saturating_add(1);
    }
    fn icon(&self) -> f64 {
        if self.count == 0 {
            -1.
        } else {
            f64::from(self.id)
        }
    }
}
#[test]
fn attack_rocket_holds_retargets_and_releases_once() {
    let mut slot = AttackSlot::new(1, Some(6));
    assert!(!slot.trigger(true, true, false, None));
    assert_eq!(slot.aim, game::Aim::Seeking);
    assert!(!slot.trigger(false, true, false, Some(4)));
    assert_eq!(slot.aim, game::Aim::Locked(4));
    assert!(slot.trigger(false, false, false, Some(3)));
    assert!(!slot.trigger(false, false, false, Some(3)));
    assert!(!slot.trigger(true, true, false, Some(2)));
    assert!(!slot.trigger(false, false, true, Some(2)));
    assert!(slot.trigger(true, false, false, Some(1)));
    slot.pickup();
    assert!(slot.trigger(true, true, false, None));
    assert_eq!(slot.aim, game::Aim::Idle);
}
#[test]
fn story_attack_slot() {
    for n in [0, 1, 9, 12] {
        for id in [None, Some(0), Some(6), Some(138), Some(139)] {
            let mut slot = AttackSlot::new(n, id);
            assert_eq!(slot.icon(), if n == 0 { -1. } else { 7. });
            slot.pickup();
            assert_eq!(slot.count, n + 1);
            assert_eq!(
                slot.icon(),
                match id {
                    Some(6) => 6.,
                    Some(138) => 138.,
                    _ => 7.,
                }
            );
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    Story,
    Grid,
    #[cfg(feature = "desktop")]
    Display,
}

/// Pack assembly. A grid takes the rules and motion, a display takes only media.
pub(crate) struct RaceItems {
    purpose: Purpose,
    pub rules: ItemRules,
    pub media: ItemMedia,
    pub motion: motion::MotionBank,
    pool: Vec<String>,
    unresolved_rewards: UnresolvedRewards,
    target_radius: f64,
}

/// Only a mission drives its own local item clock.
pub(crate) struct StoryItems {
    pub bank: RaceItems,
    pub game: ItemState,
    pub attack: bool,
    #[cfg(feature = "capture-fixtures")]
    pub fixture_teams: Option<u8>,
    #[cfg(feature = "capture-fixtures")]
    pub fixture_hold: u8,
    initial_ammo: u32,
    attack_slot: AttackSlot,
    target_points: Vec<Point>,
    live_targets: Vec<bool>,
    pickup_ms: Vec<u32>,
}

#[derive(Default)]
pub(crate) struct ItemMedia {
    cloud_alpha: Option<f32>,
    #[cfg(feature = "desktop")]
    pub animal_icon: Option<u16>,
    #[cfg(feature = "desktop")]
    pub opening_slot: bool,
    #[cfg(any(feature = "desktop", test))]
    repaint_owners: u8,
    #[cfg(feature = "desktop")]
    pub water_textures: BTreeSet<String>,
    pub teams: bool,
    balloon_state: [Option<u32>; 8],
    released: [usize; 8],
    pub cubes: Vec<Cube>,
    pub targets: Vec<bool>,
    pub positions: Vec<Point>,
    pub view: ItemView,
    pub poses: Vec<[f64; 16]>,
    visuals: BTreeMap<String, Visual>,
    pub focus: usize,
    pub spectator: bool,
    last_sound: Option<u64>,
    pub models: BTreeMap<String, String>,
    pub sounds: BTreeMap<String, String>,
    pub cues: Vec<String>,
    cube_ms: u32,
}
fn number(v: &Value, key: &str) -> Option<u32> {
    attr(v, key)?.parse().ok()
}
fn canonical(name: &str) -> String {
    if name == "Shild" {
        return "shield".into();
    }
    let mut s = name.to_owned();
    if let Some(first) = s.get_mut(..1) {
        first.make_ascii_lowercase()
    }
    s
}
fn table(c: &mut Client<'_>, key: &str) -> Result<Value, String> {
    document(c, &format!("item/{}/item.bml", token(key)?))
}
fn model_path(c: &mut Client<'_>, kind: &str, node: &Value, fields: &[&str]) -> Option<String> {
    for key in fields {
        let Some(name) = attr(node, key).filter(|s| !s.contains(['.', '/', '\\'])) else {
            continue;
        };
        for root in [kind, "common"] {
            let path = format!("item/{root}/{name}.1s");
            if c.find_exact(&path).ok().flatten().is_some() {
                return Some(path);
            }
        }
    }
    None
}
fn sound(c: &mut Client<'_>, kind: &str, node: &Value) -> Option<String> {
    ["itemFx", "firedFx", "firingFx"]
        .iter()
        .find_map(|key| crate::host::map_items::sound(c, kind, attr(node, key)?).ok())
}
fn conversions(t: &Value, bonuses: &mut BTreeMap<u16, Bonus>) -> Result<(), String> {
    for r in rows(t, "item") {
        // Missing mode covers all modes, including ordinary races.
        if !matches!(attr(r, "gitType"), None | Some("" | "no_flag")) {
            continue;
        }
        let kart = required(r, "kartId")?
            .parse()
            .map_err(|_| "invalid kart identity")?;
        let p = required(r, "probability")?
            .parse()
            .map_err(|_| "invalid probability")?;
        if p > 100 {
            return Err("invalid conversion probability".into());
        }
        let m = &mut bonuses.entry(kart).or_default().transforms;
        let key = required(r, "srcIdx")?;
        if p == 0 {
            m.remove(key);
        } else {
            m.insert(key.into(), (token(required(r, "dstIdx")?)?.into(), p));
        }
    }
    Ok(())
}
impl StoryItems {
    pub(crate) fn load(
        c: &mut Client<'_>,
        level: &Value,
        track: &str,
        attack: bool,
    ) -> Result<Self, String> {
        let mut karts = vec![0];
        for actor in rows(level, "AiKart") {
            karts.push(
                required(actor, "kartId")?
                    .parse()
                    .map_err(|_| "invalid AI kart")?,
            );
        }
        let bank =
            RaceItems::from_pack(c, Some(level), track, attack, karts, false, Purpose::Story)?;
        let mut story = Self::new(bank);
        story.attack = attack;
        story.initial_ammo = number(level, "RocketCount").unwrap_or_default();
        story.attack_slot = AttackSlot::new(story.initial_ammo, number(level, "useItemId"));
        Ok(story)
    }
    pub(crate) fn new(bank: RaceItems) -> Self {
        Self {
            game: ItemState::new(bank.rules.karts.len(), bank.rules.cubes.len(), 1),
            bank,
            attack: false,
            #[cfg(feature = "capture-fixtures")]
            fixture_teams: None,
            #[cfg(feature = "capture-fixtures")]
            fixture_hold: 0,
            initial_ammo: 0,
            attack_slot: AttackSlot::new(0, None),
            target_points: vec![],
            live_targets: vec![],
            pickup_ms: vec![],
        }
    }
    pub fn prepare(&mut self, g: &openkart_resources::AssetGraph) -> Result<(), String> {
        self.bank.prepare(g)?;
        if self.attack {
            self.pickup_ms = vec![0; self.bank.rules.cubes.len()];
        }
        if self.bank.target_radius > 0. {
            let points = openkart_resources::track_admission::story_targets(g)?;
            if points.is_empty() {
                return Err("missing authored target markers".into());
            }
            self.live_targets = vec![true; points.len()];
            self.bank.media.targets.clone_from(&self.live_targets);
            self.bank.media.positions.truncate(1);
            self.bank.media.positions.extend_from_slice(&points);
            self.target_points = points;
            self.bank.media.poses = self
                .bank
                .media
                .positions
                .iter()
                .copied()
                .map(matrix)
                .collect();
        }

        self.game = ItemState::new(self.bank.rules.karts.len(), self.bank.rules.cubes.len(), 1);
        Ok(())
    }
}
impl RaceItems {
    #[cfg(test)]
    pub(crate) fn field(
        c: &mut Client<'_>,
        track: &str,
        kart: &str,
        n: usize,
        boxes: &[Point],
        teams: bool,
    ) -> Result<Self, String> {
        let id = crate::host::bootstrap::kart_item_identity(c, kart)?
            .ok_or("missing kart item identity")?
            .0;
        Self::field_for_kart(c, track, id, n, boxes, teams, Purpose::Story)
    }
    #[cfg(test)]
    pub(crate) fn field_for_kart(
        c: &mut Client<'_>,
        track: &str,
        id: u16,
        n: usize,
        boxes: &[Point],
        teams: bool,
        purpose: Purpose,
    ) -> Result<Self, String> {
        Self::field_for_grid(c, track, vec![id; n], boxes, teams, purpose)
    }
    pub(crate) fn field_for_grid(
        c: &mut Client<'_>,
        track: &str,
        karts: Vec<u16>,
        boxes: &[Point],
        teams: bool,
        purpose: Purpose,
    ) -> Result<Self, String> {
        let mut bank = Self::from_pack(c, None, track, false, karts, teams, purpose)?;
        if boxes.is_empty() {
            let asset = c.read_track(track)?;
            bank.prepare(&openkart_resources::parse_track(&asset.bytes)?)?;
        } else {
            bank.place(boxes.to_vec());
        }
        Ok(bank)
    }

    fn from_pack(
        c: &mut Client<'_>,
        level: Option<&Value>,
        track: &str,
        attack: bool,
        karts: Vec<u16>,
        teams: bool,
        purpose: Purpose,
    ) -> Result<Self, String> {
        let pool_source = level.map(|l| attr(l, "item"));
        let level = level.unwrap_or(&Value::Null);
        let mut bonuses = BTreeMap::new();
        let region = c.region().to_ascii_lowercase();
        let game_type =
            attr(level, "gameType").unwrap_or(if teams { "ItemTeam" } else { "ItemIndi" });
        let mut rewards = vec![];
        for suffix in [String::new(), format!("@{region}")] {
            for kind in ["firing", "fired"] {
                if let Some(f) = c.find_exact(&format!("item/slot/{kind}2Gain{suffix}.bml"))? {
                    rewards.push((kind, read_pack_document(&f.bytes)?));
                }
            }
            let path = format!("item/slot/transformByKart{suffix}.bml");
            if let Some(f) = c.find_exact(&path)? {
                conversions(&read_pack_document(&f.bytes)?, &mut bonuses)?;
            }
        }
        let unresolved_rewards = gains(&rewards, game_type, &mut bonuses)?;
        let mut accessories = gear::Tables::default();
        for local in [false, true] {
            if let Some(t) = crate::host::race_equipment::item_table(c, local)? {
                accessories.merge(&t);
                for r in rows(&t, "kart") {
                    if let Some(id) = number(r, "id").and_then(|n| u16::try_from(n).ok()) {
                        let b = bonuses.entry(id).or_default();
                        if let Some(alpha) = attr(r, "trans").and_then(gear::fraction) {
                            b.cloud_alpha = Some(alpha);
                        }
                        for key in [
                            "siren",
                            "mineWithEggMine",
                            "mineWithKindOfEgg",
                            "rocket",
                            "banana",
                            "iceBanana",
                            "waterMine",
                            "mine",
                            "devil",
                            "useTwoRocket",
                            "useTwoGoldRocket",
                            "waterAngel",
                            "eatMine",
                            "eatForceZone",
                            "forceZone",
                            "waterflyToWaterBomb",
                            "waterfly",
                            "onlyWaterBomb",
                            "allflyToAllBomb",
                        ] {
                            if let Some(raw) = attr(r, key) {
                                b.chance.remove(key);
                                if let Some(p) = probability(raw) {
                                    b.chance.insert(key.into(), p);
                                }
                            }
                        }
                    }
                }
            }
        }
        // Both banana checks compare the same roll. Resolve the effective
        // threshold after regional overrides so the room digest and every
        // seat use one ordinary banana check, with no extra random draw.
        let ice = track
            .split_once('_')
            .is_some_and(|(theme, _)| theme.eq_ignore_ascii_case("ice"));
        for bonus in bonuses.values_mut() {
            if let Some(chance) = bonus.chance.remove("iceBanana").filter(|_| ice) {
                let normal = bonus.chance.entry("banana".into()).or_default();
                *normal = (*normal).max(chance);
            }
        }
        // Only the item room stages own the countdown grant. A scripted
        // mission can have its own ammo or a restricted draw list.
        if pool_source.is_none() && purpose != Purpose::Story {
            for (id, opening) in opening::load(c, &karts)? {
                bonuses.entry(id).or_default().opening = opening;
            }
        }
        let ammo = number(level, "RocketCount").unwrap_or_default();
        let attack_slot = AttackSlot::new(ammo, number(level, "useItemId"));
        let (pool, draws) = if let Some(config) = pool_source {
            let pool: Vec<_> = if attack {
                if attack_slot.pickup_id == 7 || ammo > 0 {
                    "Rocket"
                } else {
                    "Booster"
                }
            } else {
                config.ok_or("missing item pool")?
            }
            .split(';')
            .filter(|s| !s.is_empty())
            .map(canonical)
            .collect();
            let d = Draws::list(&pool);
            (pool, d)
        } else {
            let draws = Draws::for_field(teams, |name| draw::read(c, name))?;
            let pool = draws
                .names()
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            (pool, draws)
        };
        if pool.is_empty() {
            return Err("empty story item pool".into());
        }
        let defs = BTreeMap::new();
        let mut models = BTreeMap::new();
        let mut sounds = BTreeMap::new();
        #[cfg(feature = "desktop")]
        let opening_slot = purpose == Purpose::Display
            && karts
                .first()
                .and_then(|id| bonuses.get(id))
                .is_some_and(|b| !b.opening.is_empty());
        #[cfg(feature = "desktop")]
        if opening_slot {
            // The middle of the numbered cue name is localized.
            let mut clips = c
                .entries_with_prefix("sound_/fx/charger")?
                .into_iter()
                .filter(|p| p.starts_with("sound_/fx/charger/05_") && p.ends_with("_Large.ogg"));
            if let (Some(path), None) = (clips.next(), clips.next()) {
                sounds.insert("opening-slot".into(), path);
            }
        }
        let cube = table(c, "itemCube")?;
        let stay = rows(&cube, "state")
            .find(|x| attr(x, "name") == Some("Stay"))
            .ok_or("invalid cube")?;
        let eaten = rows(&cube, "state")
            .find(|x| attr(x, "name") == Some("Eaten"))
            .ok_or("invalid cube")?;
        let radius = required(stay, "size")?
            .parse::<f64>()
            .map_err(|_| "invalid cube radius")?;
        validation::radius("itemCube", radius)?;
        let cube_ms = number(eaten, "life").ok_or("missing cube recovery")?;
        if purpose != Purpose::Grid {
            let theme = track.split('_').next().unwrap_or_default();
            for locale in [&region, "zz"] {
                let path = format!("item/itemCube/{theme}/{locale}/itemCube.1s");
                if c.find_exact(&path)?.is_some() {
                    models.insert("cube".into(), path);
                    break;
                }
            }
            if let Some(p) = model_path(c, "itemCube", eaten, &["fired"]) {
                models.insert("eaten".into(), p);
            }
            if let Some(p) = sound(c, "itemCube", eaten) {
                sounds.insert("eaten".into(), p);
            }
        }
        let mut balloon_lives = [0; 2];
        if let Ok(t) = table(c, "balloon") {
            for (i, state) in ["Affect", "Reborn"].into_iter().enumerate() {
                if let Some(r) = rows(&t, "state").find(|r| attr(r, "name") == Some(state)) {
                    balloon_lives[i] = number(r, "life").unwrap_or_default();
                    if purpose == Purpose::Grid {
                        continue;
                    }
                    if let Some(p) = sound(c, "balloon", r) {
                        sounds.insert(format!("balloon-{i}"), p);
                    }
                }
            }
        }
        let n = karts.len();
        let mut target_radius = 0.;
        if attack {
            if let Some(key) = attr(level, "targetBlockName") {
                let doc = table(c, key)?;
                let stay = rows(&doc, "state")
                    .find(|x| attr(x, "name") == Some("Stay"))
                    .ok_or("missing target state")?;
                target_radius = required(stay, "size")?
                    .parse::<f64>()
                    .map_err(|_| "invalid target radius")?;
                validation::radius(key, target_radius)?;
                let path = format!(
                    "item/{key}/{}.1s",
                    if key.starts_with("targetBlock") {
                        "targetBlock"
                    } else {
                        key
                    }
                );
                c.find_exact(&path)?.ok_or("target model missing")?;
                models.insert("target".into(), path);
            }
        }
        let mut result = Self {
            purpose,
            pool,
            unresolved_rewards,
            target_radius,
            motion: Default::default(),
            rules: ItemRules {
                mode: match game_type {
                    "CrossoverIndi" | "72" | "0x48" => game::ItemMode::CrossoverIndi,
                    "DeathMatchTeam" => game::ItemMode::DeathMatchTeam,
                    _ => game::ItemMode::Ordinary,
                },
                balloon: None,
                balloon_lives,
                // Resistance is a table capability, even if no kart in
                // this particular race has a nonzero chance.
                siren_resistance: bonuses.values().any(|b| b.chance.contains_key("siren")),
                bonuses,
                karts,
                gear: vec![Default::default(); n],
                draws,
                defs,
                cube_ms,
                radius,
                cubes: vec![],
            },
            media: ItemMedia {
                #[cfg(feature = "desktop")]
                opening_slot,
                teams,
                models,
                sounds,
                cube_ms,
                poses: vec![identity_mat4(); n],
                positions: vec![[0.; 3]; n],
                ..Default::default()
            },
        };
        for (i, actor) in rows(level, "AiKart").enumerate() {
            result.rules.gear[i + 1] = accessories.opponent(actor);
        }
        result.load_gear(c)?;

        Ok(result)
    }
    fn reachable<'a>(
        pool: impl IntoIterator<Item = &'a String>,
        bonuses: impl Iterator<Item = &'a Bonus> + Clone,
    ) -> BTreeSet<String> {
        let pool = pool.into_iter().cloned().collect::<BTreeSet<_>>();
        let mut needed: BTreeSet<_> = pool.iter().cloned().collect();
        for b in bonuses.clone() {
            needed.extend(b.opening.iter().map(|item| item.name().to_owned()));
            for src in &pool {
                if let Some((dst, _)) = b.transforms.get(src) {
                    needed.insert(dst.clone());
                }
            }
        }
        loop {
            let before = needed.len();
            let incoming = needed
                .iter()
                .filter_map(|name| Item::parse(name))
                .map(Item::recipient_key)
                .collect::<BTreeSet<_>>();
            for b in bonuses.clone() {
                // A transformed or awarded fly can arm another rider's timer.
                for fly in [
                    Item::WaterFly,
                    Item::WaterbombFly,
                    Item::InfectedWaterFly,
                    Item::SnowWaterFly,
                ] {
                    if needed.contains(fly.name()) {
                        if let Some((timer, _)) = b.fly_timer(fly) {
                            needed.insert(timer.name().into());
                        }
                    }
                }
                for (src, (dst, _)) in &b.fired {
                    if incoming.contains(src.as_str()) {
                        needed.insert(dst.clone());
                    }
                }
                for (src, (dst, _)) in &b.firing {
                    if needed.contains(src) {
                        needed.insert(dst.clone());
                    }
                }
            }
            if needed.len() == before {
                break;
            }
        }
        needed
    }
    fn load_gear(&mut self, c: &mut Client<'_>) -> Result<(), String> {
        #[cfg(feature = "desktop")]
        if let Some(&kart) = self
            .rules
            .karts
            .first()
            .filter(|_| self.purpose != Purpose::Grid)
        {
            self.media.animal_icon = gear::animal_icon(c, kart)?;
        }
        let needed = Self::reachable(
            &self.pool,
            self.rules
                .karts
                .iter()
                .filter_map(|id| self.rules.bonuses.get(id)),
        );
        #[cfg(feature = "capture-fixtures")]
        let needed = {
            // Inventory grants can name an item outside this mission's draw pool.
            let mut needed = needed;
            if let Ok(script) = std::env::var("OPENKART_CAPTURE_ITEMS") {
                for row in script.split(',') {
                    if let Some(name) = row.split(':').nth(2) {
                        if let Ok(item) = serde_json::from_value::<Item>(serde_json::json!(name)) {
                            needed.insert(item.name().into());
                            for kart in &self.rules.karts {
                                if let Some((timer, _)) =
                                    self.rules.bonuses.get(kart).and_then(|b| b.fly_timer(item))
                                {
                                    needed.insert(timer.name().into());
                                }
                            }
                        }
                    }
                }
            }
            needed
        };
        self.unresolved_rewards.check(&self.rules.karts, &needed)?;
        self.load_items(c, needed.into_iter().collect())
    }
    pub fn select_kart(&mut self, c: &mut Client<'_>, id: u16) -> Result<(), String> {
        self.rules.karts[0] = id;
        self.load_gear(c)
    }
    pub fn prepare(&mut self, g: &openkart_resources::AssetGraph) -> Result<(), String> {
        self.place(openkart_resources::track_admission::story_cubes(g).map_err(|e| e.to_string())?);
        Ok(())
    }
    fn place(&mut self, points: Vec<Point>) {
        if self.purpose != Purpose::Grid {
            self.media.cubes = points.iter().map(|&pos| Cube { pos, ready: 0 }).collect();
        }
        self.rules.cubes = points;
    }
}
impl StoryItems {
    pub fn reset(&mut self) {
        for c in &mut self.bank.media.cubes {
            c.ready = 0
        }

        self.bank.media.balloon_state = [Some(0); 8];
        self.bank.media.released = [0; 8];
        self.bank.media.positions[0] = [0.; 3];
        self.live_targets.fill(true);
        self.pickup_ms.fill(0);
        self.bank.media.targets.fill(true);
        self.attack_slot = AttackSlot::new(self.initial_ammo, Some(self.attack_slot.pickup_id));
        self.game = ItemState::new(self.bank.rules.karts.len(), self.bank.rules.cubes.len(), 1);
        self.bank.media.last_sound = None;
        self.bank.media.view = ItemView::default();
        self.bank.media.cues.clear();
    }
}

// A mission selects its driver after loading the opponents. Retain ambiguous
// legacy rows until a regional or mode override replaces them, then validate
// every selected vehicle, including a subsequently bound driver.
#[derive(Default)]
struct UnresolvedRewards(BTreeMap<(u16, String), String>);

impl UnresolvedRewards {
    fn check(&self, karts: &[u16], needed: &BTreeSet<String>) -> Result<(), String> {
        for ((id, src), value) in &self.0 {
            if karts.contains(id)
                && needed
                    .iter()
                    .filter_map(|s| Item::parse(s))
                    .any(|item| item.recipient_key() == src)
            {
                return Err(format!(
                    "fired2Gain: kart {id} hit by {src} has no probability (ambiguous probabiliity={value:?})"
                ));
            }
        }
        Ok(())
    }
}

fn gains(
    docs: &[(&str, Value)],
    game_type: &str,
    bonuses: &mut BTreeMap<u16, Bonus>,
) -> Result<UnresolvedRewards, String> {
    let mut unresolved = UnresolvedRewards::default();
    // Overlay regional rows within each scope. An explicit mode override
    // wins even when a regional default or a later row names the same kart.
    for scope in [None, Some(game_type)] {
        for &(kind, ref doc) in docs {
            for row in rows(doc, "item").filter(|r| attr(r, "gameType") == scope) {
                let id = required(row, "kartId")?
                    .parse()
                    .map_err(|_| "invalid reward kart id")?;
                let b = bonuses.entry(id).or_default();
                let m = if kind == "firing" {
                    &mut b.firing
                } else {
                    &mut b.fired
                };
                let src = required(row, &format!("{kind}ItemIdx"))?;
                let dst = token(required(row, "gainItemIdx")?)?;
                let mut raw = attr(row, "probability");
                if kind == "fired" {
                    let key = (id, src.to_owned());
                    unresolved.0.remove(&key);
                    if let (None, Some(legacy)) = (raw, attr(row, "probabiliity")) {
                        // Only accept the legacy spelling where the stored
                        // value and the original missing-key default agree.
                        // Other interpretations can change an actual roll.
                        if legacy != "100" {
                            unresolved.0.insert(key, legacy.to_owned());
                            m.remove(src);
                            continue;
                        }
                        raw = Some(legacy);
                    }
                }
                let raw = raw.ok_or_else(|| {
                    format!("{kind}2Gain: kart {id} missing probability for {src}")
                })?;
                match probability(raw) {
                    Some(p @ 1..=100) => {
                        m.insert(src.into(), (dst.into(), p));
                    }
                    _ => {
                        m.remove(src);
                    }
                }
            }
        }
    }
    Ok(unresolved)
}

#[test]
fn effective_reward_rows_preserve_regional_zero_and_reject_ambiguous_rolls() {
    let row = |id: &str, key: &str, value: &str, mode: Option<&str>| {
        let mut attrs = vec![
            ("kartId", id),
            ("firedItemIdx", "banana"),
            ("gainItemIdx", "booster"),
            (key, value),
        ];
        if let Some(mode) = mode {
            attrs.push(("gameType", mode));
        }
        json!({"name":"item", "attributes": attrs.into_iter().map(|(name,value)|
            json!({"name":name, "value":value})).collect::<Vec<_>>()})
    };
    let base = json!({"children":[
        row("1", "probabiliity", "100", None),
        row("2", "probabiliity", "50", None),
        row("3", "probability", "33", None),
        row("4", "probabiliity", "50", None),
        row("2", "probability", "25", Some("ItemTeam"))
    ]});
    let region = json!({"children":[
        row("3", "probability", "0", None),
        row("4", "probability", "0", None)
    ]});
    let docs = [("fired", base), ("fired", region)];
    let mut table = BTreeMap::new();
    let needed = BTreeSet::from(["banana".to_string()]);
    let issues = gains(&docs, "ItemIndi", &mut table).unwrap();
    issues.check(&[1, 3, 4], &needed).unwrap();
    issues
        .check(&[2], &BTreeSet::from(["rocket".to_string()]))
        .unwrap();
    assert!(issues
        .check(&[1, 2], &needed)
        .unwrap_err()
        .contains("kart 2"));
    assert_eq!(table[&1].fired["banana"], ("booster".into(), 100));
    for id in 2..=4 {
        assert!(table[&id].fired.is_empty());
    }
    let issues = gains(&docs, "ItemTeam", &mut table).unwrap();
    issues.check(&[2], &needed).unwrap();
    assert_eq!(table[&2].fired["banana"], ("booster".into(), 25));
    let mut wrong = row("1", "probabiliity", "100", None);
    wrong["attributes"][1]["name"] = json!("firingItemIdx");
    assert!(gains(
        &[("firing", json!({"children":[wrong]}))],
        "ItemIndi",
        &mut table
    )
    .is_err());
    let missing = row("1", "unrelated", "100", None);
    assert!(gains(
        &[("fired", json!({"children":[missing]}))],
        "ItemIndi",
        &mut table
    )
    .is_err());
}

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA, OPENKART_TEST_P1141_DATA, OPENKART_TEST_P1243_DATA and OPENKART_TEST_P1616_DATA"]
fn story_item_identity_does_not_require_an_engine_grade() -> Result<(), String> {
    for (v, level) in [
        (872, "Castle_Episode1:5:0"),
        (1141, "chapter4:3:0"),
        (1243, "chapter4:3:0"),
        (1616, "chapter_flowerBazzi:6:0"),
    ] {
        let dir = std::env::var_os(format!("OPENKART_TEST_P{v}_DATA")).ok_or("missing fixture")?;
        let (mut pack, catalog) = RacePack::discover(Path::new(&dir), Region::Cn, &mut |_| {})?;
        let mut mission = pack.story_mission(level)?;
        let id = mission.kart.ok_or("expected fixed kart")?;
        let model = catalog.resolve_item(crate::AssetKind::Kart, &crate::EquipmentItem::Id(id))?;
        assert_eq!(pack.registered_kart(&model)?, None);
        pack.prepare_story_kart(&mut mission, &model)?;
        let bank = &mission.items.as_ref().ok_or("expected item mission")?.bank;
        assert_eq!(bank.rules.karts[0], id);
        assert_eq!(
            bank.rules.bonuses[&388].fired["banana"],
            ("booster".into(), 100)
        );
        assert!(!bank.rules.bonuses[&113].fired.contains_key("banana"));
        assert!(pack
            .prepare_story_kart(&mut mission, "missing-story-model")
            .is_err());
    }
    Ok(())
}

#[test]
fn kart_conversion_rolls_and_region_override() {
    let mut b = Bonus::default();
    b.transforms
        .insert("rocket".into(), ("goldRocket".into(), 50));
    b.chance.insert("useTwoRocket".into(), 100);
    assert!(b.applies("useTwoRocket", 99));
    assert!(!b.applies("useTwoGoldRocket", 0));
    assert_eq!(b.convert("rocket", 49), "goldRocket");
    assert_eq!(b.convert("rocket", 50), "rocket");
    assert_eq!(canonical("Shild"), "shield");
    let mut table = BTreeMap::from([(1, b)]);
    let doc = json!({"children":[{"name":"item","attributes":[{"name":"kartId","value":"1"},{"name":"srcIdx","value":"rocket"},{"name":"probability","value":"0"},{"name":"gitType","value":"no_flag"}]}]});
    conversions(&doc, &mut table).unwrap();
    assert_eq!(table[&1].convert("rocket", 0), "rocket");
}

#[test]
fn ordinary_kart_conversions_include_unrestricted_rows() {
    let row = |kart: &str, src: &str, dst: &str, probability: &str, mode: Option<&str>| {
        let mut attrs = vec![
            ("kartId", kart),
            ("srcIdx", src),
            ("dstIdx", dst),
            ("probability", probability),
        ];
        if let Some(mode) = mode {
            attrs.push(("gitType", mode));
        }
        json!({"name":"item", "attributes":attrs.into_iter()
            .map(|(name,value)| json!({"name":name,"value":value})).collect::<Vec<_>>()})
    };
    let doc = json!({"children":[
        row("1", "waterBomb", "infectedBomb", "20", None),
        row("1", "banana", "waterMine", "100", Some("no_flag")),
        row("2", "banana", "mine", "100", None),
        row("2", "banana", "waterMine", "100", Some("bossOnly"))
    ]});
    let mut table = BTreeMap::new();
    conversions(&doc, &mut table).unwrap();
    assert_eq!(table[&1].convert("waterBomb", 19), "infectedBomb");
    assert_eq!(table[&1].convert("waterBomb", 20), "waterBomb");
    assert_eq!(table[&1].convert("banana", 99), "waterMine");
    assert_eq!(table[&2].convert("banana", 99), "mine");
}

#[test]
fn special_kart_water_conversion_and_resistance() {
    let mut bonus = Bonus::default();
    bonus.chance.insert("waterflyToWaterBomb".into(), 100);
    bonus
        .chance
        .insert("waterfly".into(), probability("20,80").unwrap());
    assert_eq!(bonus.convert("waterFly", 99), "waterFly");
    assert_eq!(bonus.fly_timer(Item::WaterFly), Some((Item::TimeBomb, 100)));
    assert!(bonus.resists("waterFly", 19));
    assert!(!bonus.resists("waterFly", 20));
    assert!(!bonus.resists("waterBomb", 0));
    assert_eq!(probability("-1,80"), None);
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA pointing at the CN client"]
fn story_p3563_pack() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, _) = RacePack::discover(Path::new(&path), Region::Cn, &mut |_| {})?;
    let no_bonus = pack.story_mission("chapter_fengshen2:12")?;
    assert!(no_bonus.checkpoint.is_none());
    let slot = &no_bonus.items.as_ref().unwrap().attack_slot;
    assert_eq!((slot.count, slot.pickup_id), (0, 6));
    let mut m = pack.story_mission("Castle_Episode1:5")?;
    assert_eq!(m.report.opponents, 1);
    pack.prepare_story_kart(&mut m, "DolphintubeXUN")?;
    let bank = &m.items.as_ref().unwrap().bank;
    assert_eq!(bank.rules.karts[0], 1555);
    assert!(bank.rules.bonuses.values().all(|b| b.opening.is_empty()));
    pack.prepare_story_kart(&mut m, "solid4")?;
    let story = m.items.as_mut().unwrap();
    let items = &mut story.bank;
    assert_eq!(items.rules.karts, [19, 24]);
    assert_eq!(
        items
            .rules
            .bonuses
            .values()
            .filter(|b| !b.transforms.is_empty())
            .count(),
        246
    );
    assert_eq!(
        items
            .rules
            .bonuses
            .values()
            .map(|b| b.transforms.len())
            .sum::<usize>(),
        609
    );
    let kart = &items.rules.bonuses[&773];
    assert_eq!(kart.convert("waterBomb", 19), "infectedBomb");
    assert_eq!(kart.convert("waterBomb", 20), "waterBomb");
    assert_eq!(kart.convert("banana", 99), "waterMine");
    assert_eq!(items.rules.bonuses[&1030].convert("banana", 99), "mine");
    assert_eq!(
        items.rules.bonuses[&1410].convert("rocket", 99),
        "tigerRocket"
    );
    assert_eq!(
        items.rules.bonuses[&1453].convert("magnet", 99),
        "superMagnet"
    );
    assert!(items.rules.bonuses[&1380].applies("useTwoRocket", 99));
    assert_eq!(
        items.rules.bonuses[&1380].convert("waterFly", 99),
        "snowWaterFly"
    );
    let names: std::collections::BTreeSet<_> = items
        .rules
        .bonuses
        .values()
        .flat_map(|b| b.transforms.iter())
        .filter(|(src, _)| {
            matches!(
                src.as_str(),
                "booster"
                    | "shield"
                    | "rocket"
                    | "ufo"
                    | "waterFly"
                    | "waterBomb"
                    | "magnet"
                    | "angel"
            )
        })
        .map(|(_, v)| v.0.clone())
        .collect();
    items.load_items(
        pack.prepared.as_mut().unwrap(),
        names.iter().cloned().collect(),
    )?;
    let missing = names
        .iter()
        .filter(|n| n.as_str() != "booster" && !items.rules.defs.contains_key(*n))
        .collect::<Vec<_>>();
    assert!(missing.is_empty(), "{missing:?}");
    assert_eq!(items.rules.defs["protectShield"].affect_ms, 4000);
    assert_eq!(items.rules.defs["superShield"].use_ms, 3000);
    assert_eq!(items.rules.balloon_lives, [1000, 1000]);
    assert_eq!(items.rules.defs["rocket"].small_ms, Some(1000));
    assert!(items.media.models.contains_key("cube") && items.media.models.contains_key("eaten"));
    assert!(items.media.sounds.contains_key("eaten"));
    assert!(items
        .pool
        .iter()
        .all(|s| s == "booster" || items.rules.defs.contains_key(s)));
    story.game.cars[0].slot = Some(Item::Rocket);
    story.reset();
    assert!(story.game.cars[0].slot.is_none());
    assert_eq!(pack.story_mission("chapter_olympos:5")?.report.opponents, 5);
    assert_eq!(
        pack.story_mission("chapter_northeu:1")?.opponent_delay_ms,
        1500
    );
    assert_eq!(
        pack.story_mission("Castle_Episode1:1")?.opponent_delay_ms,
        0
    );
    assert_eq!(
        pack.story_mission("Castle_Episode1:2")?.report.limit_ms,
        Some(112000)
    );
    Ok(())
}

impl StoryItems {
    pub fn attack_step<E: RaceEngine>(
        &mut self,
        s: &mut NativeSession<E>,
        stats: &mut Stats,
    ) -> Result<(), String> {
        let now = s.last.elapsed_ms as u32;
        let p = s.last.position;
        self.bank.media.positions[0] = p;
        self.bank.media.cues.clear();

        for (index, &pos) in self.bank.rules.cubes.iter().enumerate() {
            if self.pickup_ms[index] <= now && diff(p, pos) <= self.bank.rules.radius.powi(2) {
                self.pickup_ms[index] = now + self.bank.rules.cube_ms;
                self.bank.media.cubes[index].ready = self.pickup_ms[index];
                self.attack_slot.pickup();
                stats.collected += 1;
                self.bank.media.cues.push("eaten".into());
            }
        }
        for shot in &mut self.game.casts {
            if shot.hit {
                continue;
            }
            if let Some(f) = &mut shot.flight {
                f.update(
                    now.into(),
                    &matrix(p),
                    Some(&matrix(self.target_points[shot.target - 1])),
                );
            }
            if now >= shot.impact {
                shot.hit = true;
                self.live_targets[shot.target - 1] = false;
                self.bank.media.cues.push("rocket-hit".into());
            }
        }
        self.game.casts.retain(|c| c.end > now);
        let pressed = std::mem::take(&mut s.story_use);
        let mut body = [0.; 15];
        body[..3].copy_from_slice(&p);
        body[9..12].copy_from_slice(&s.last.right);
        body[12..].copy_from_slice(&s.last.forward);
        let aim = openkart_rules::magnet::MagnetBody::from_words(&body);
        let target = self
            .target_points
            .iter()
            .enumerate()
            .map(|(i, q)| (i + 1, q))
            .filter(|(i, q)| {
                self.live_targets[*i - 1]
                    && !self.game.casts.iter().any(|c| c.target == *i)
                    && aim.aim(**q) < 1.
            })
            .min_by(|a, b| {
                aim.aim(*a.1)
                    .total_cmp(&aim.aim(*b.1))
                    .then_with(|| diff(p, *a.1).total_cmp(&diff(p, *b.1)))
            });
        if self.attack_slot.trigger(
            pressed,
            s.story_held != 0,
            s.story_cancel || s.last.reset_kart_action || s.last.finished,
            target.map(|(i, _)| i),
        ) {
            if let Some((i, &q)) = target.filter(|_| self.attack_slot.id == 7) {
                let d = self
                    .bank
                    .rules
                    .defs
                    .get("rocket")
                    .ok_or("missing rocket definition")?;
                let flight = ItemFlightState::new(
                    FlightKind::parse("rocket")?,
                    now.into(),
                    d.use_ms.into(),
                    matrix(p),
                    Some([q[0], -q[2], q[1]]),
                )?;
                self.game.casts.push(Cast {
                    id: now as u64,
                    warned: false,
                    headband_pending: false,
                    launched: true,
                    impact_anchor: None,
                    owner_trigger_at: None,
                    mine_up: None,
                    mine_launch: None,
                    banana_pose: None,
                    cloud: None,
                    contacts: 0,
                    siren_guarded: 0,
                    phase: "hit",
                    flight: Some(flight),
                    owner: 0,
                    name: "rocket".into(),
                    start: now,
                    from: p,
                    target: i,
                    impact: now + d.use_ms,
                    end: now + d.use_ms + d.affect_ms,
                    hit: false,
                });
                self.attack_slot.count -= 1;
                stats.used += 1;
                self.bank.media.cues.push("rocket".into());
                self.bank.media.released[0] += 1;
            } else if self.attack_slot.id == 6 {
                s.engine
                    .story_local_item(
                        s.session,
                        s.race,
                        "booster",
                        [0.; 3],
                        f64::from(s.item_parameters?.boost_ms),
                    )
                    .map_err(|e| e.to_string())?;
                self.attack_slot.count -= 1;
                stats.used += 1;
            }
        }
        if self
            .live_targets
            .iter()
            .zip(&self.target_points)
            .any(|(&live, &q)| live && diff(p, q) < self.bank.target_radius.powi(2))
        {
            s.engine
                .story_local_item(s.session, s.race, "stop", [0.; 3], 0.)
                .map_err(|e| e.to_string())?;
        }
        self.bank.media.targets.clone_from(&self.live_targets);
        stats.targets = self.live_targets.len();
        stats.destroyed = self.live_targets.iter().filter(|&&live| !live).count();

        stats.model_count = self.bank.media.models.len();
        stats.sound_count = self.bank.media.sounds.len();
        stats.cubes = self.bank.rules.cubes.len();
        self.game.now = now;
        self.bank.media.view = self.game.presentation();
        self.bank.media.view.aims[self.bank.media.focus] = self.attack_slot.aim;
        self.bank.media.poses = self
            .bank
            .media
            .positions
            .iter()
            .copied()
            .map(matrix)
            .collect();
        self.publish_slot(s, stats);
        Ok(())
    }

    pub(super) fn publish_slot<E: RaceEngine>(&self, s: &mut NativeSession<E>, stats: &mut Stats) {
        let slot = &self.attack_slot;
        s.last.slot_count = 1;
        s.last.slots = [slot.icon(), -1., -1.];
        stats.ammo = slot.count;
        stats.inventory.clear();
        if slot.count > 0 {
            stats.inventory.push(match slot.id {
                6 => "booster".into(),
                7 => "rocket".into(),
                id => id.to_string(),
            });
        }
    }
}

pub(crate) fn kart_pose(
    [x, y, z]: Point,
    [rx, ry, rz]: Point,
    [fx, fy, fz]: Point,
    [ux, uy, uz]: Point,
) -> [f64; 16] {
    openkart_simulation::race_driver::Driver::kart_anchor_from_client(
        [x, -z, y],
        [[rx, -rz, ry], [-fx, fz, -fy], [ux, -uz, uy]],
        false,
    )
}
impl StoryItems {
    pub fn step<E: RaceEngine>(
        &mut self,
        s: &mut NativeSession<E>,
        id: u32,
        others: &[Value],
        stats: &mut Stats,
    ) -> Result<(), String> {
        let now = s.last.elapsed_ms as u32;
        let parameters = s.item_parameters?;
        self.bank.media.cues.clear();
        motion::update(s, &mut self.game.casts, now)?;
        if others.len() + 1 != self.bank.rules.karts.len() {
            return Err("story opponent count changed".into());
        }
        let mut field = Vec::with_capacity(self.bank.rules.karts.len());
        let mut routes = [0; 8];
        let eligible = !s.last.finished
            && !s.last.reset_kart_action
            && s.engine
                .story_item_eligible(s.session, s.race)
                .map_err(|e| e.to_string())?;
        for i in 0..self.bank.rules.karts.len() {
            let (pos, anchor, distance, pressed, route) = if i == 0 {
                let f = &s.last;
                (
                    f.position,
                    kart_pose(f.position, f.right, f.forward, f.up),
                    f.continuous_distance,
                    std::mem::take(&mut s.story_use),
                    0,
                )
            } else {
                let o = &others[i - 1];
                let [x, y, z] = vec3(&o["position"]);
                let pose = openkart_simulation::race_driver::Driver::kart_anchor_from_client(
                    [x, y, z],
                    std::array::from_fn(|a| vec3(&o["rotation"][a])),
                    false,
                );
                (
                    [x, z, -y],
                    pose,
                    o["route"]["distance"].as_f64().unwrap_or(0.),
                    o["itemActive"] != false,
                    o["routeActor"].as_u64().ok_or("missing AI route")? as u32,
                )
            };
            routes[i] = route;
            self.bank.media.positions[i] = pos;
            self.bank.media.poses[i] = anchor;
            field.push(Racer {
                pos,
                anchor,
                distance,
                pressed,
                held: i == 0 && s.story_held != 0,
                cancel: i == 0 && s.story_cancel,
                slot: i as u8,
                active: now > 0 && (i != 0 || eligible),
                team: None,
                parameters,
                balloon: if i == 0 {
                    self.bank.rules.balloon
                } else {
                    None
                },
            });
        }
        // Fixtures can supply the other players' button state and teams.
        // Target selection, launches and effects still belong to the solver.
        #[cfg(feature = "capture-fixtures")]
        for (i, car) in field.iter_mut().enumerate() {
            car.team = self.fixture_teams.map(|mask| (mask >> i) & 1);
            if i > 0 && self.fixture_hold & (1 << i) != 0 {
                car.held = true;
                car.pressed = true;
            }
        }
        for key in s.story_directions.drain(..) {
            self.game.talisman_press(0, key, now);
        }
        self.game.release_finished(now);
        let actions = self.game.tick(
            &self.bank.rules,
            &field,
            now,
            u64::from(now / crate::TICK_MS),
            0,
            |owner, ahead| {
                s.engine
                    .story_item_destination(s.session, s.race, routes[owner], ahead)
                    .map_err(|_| "Missing story item route sample")
            },
        )?;
        for action in actions {
            match action {
                Action::Boost(0, life_ms) => {
                    s.engine
                        .story_item_reaction(
                            s.session,
                            s.race,
                            openkart_simulation::race_driver::ItemReaction::Boost { life_ms },
                        )
                        .map_err(|e| e.to_string())?;
                }
                Action::Pull(0, force) => {
                    s.engine
                        .story_item_reaction(
                            s.session,
                            s.race,
                            openkart_simulation::race_driver::ItemReaction::Pull { force },
                        )
                        .map_err(|e| e.to_string())?;
                }
                Action::Pull(i, [x, y, z]) => {
                    s.engine
                        .story_fleet_command(
                            id,
                            &json!({"op":"pull","index":i-1,"force":{"x":x,"y":y,"z":z}})
                                .to_string(),
                        )
                        .map_err(|e| e.to_string())?;
                }
                Action::Boost(i, life) => {
                    s.engine
                        .story_fleet_command(
                            id,
                            &json!({"op":"boost","index":i-1,"time":now,"life":life}).to_string(),
                        )
                        .map_err(|e| e.to_string())?;
                }
                Action::Impact(index) => {
                    let c = &mut self.game.casts[index];
                    self.bank
                        .motion
                        .0
                        .get_mut(&c.name)
                        .ok_or("Missing item impact definition")?
                        .hit(s, id, c, now, others)?;
                }
                Action::Balloon(0, reduced) => {
                    stats.balloon_pops += 1;
                    stats.reduced_hits += u32::from(reduced);
                }
                Action::Balloon(..) => (),
            }
        }
        stats.model_count = self.bank.media.models.len();
        stats.sound_count = self.bank.media.sounds.len();
        stats.cubes = self.bank.rules.cubes.len();
        stats.extra_shots = self.game.doubles;
        stats.rewards = self.game.awards;
        stats.conversions = self
            .bank
            .rules
            .bonuses
            .get(&self.bank.rules.karts[0])
            .map_or(0, |v| v.transforms.len());
        let mut used = BTreeSet::new();
        for e in &self.game.events {
            match e.outcome {
                game::Outcome::Pickup(_) if e.owner == 0 => stats.collected += 1,
                game::Outcome::Cast if used.insert(e.owner) => {
                    if e.owner == 0 {
                        stats.used += 1;
                    } else {
                        stats.ai_used += 1;
                    }
                }
                game::Outcome::Blocked => stats.blocked += 1,
                game::Outcome::Hit => stats.hits += 1,
                _ => (),
            }
        }
        self.bank.media.accept_view(self.game.presentation(), now);
        stats.warnings += self
            .bank
            .media
            .cues
            .iter()
            .filter(|k| k.contains("-warn"))
            .count() as u32;
        s.last.slot_count = parameters.capacity as u32;
        (s.last.slots, s.last.slot_disabled) = self.bank.media.view.slots[0];
        stats.inventory = self.game.cars[0].names().map(str::to_owned).collect();
        Ok(())
    }
}

impl RaceItems {
    pub(crate) fn rules_fingerprint(&self) -> Result<Vec<u8>, String> {
        let timings = self
            .rules
            .defs
            .iter()
            .map(|(name, d)| {
                (
                    name,
                    &d.duration,
                    d.radius,
                    d.blast,
                    self.motion.0[name].fingerprint(),
                )
            })
            .collect::<Vec<_>>();
        let gear = self
            .rules
            .karts
            .iter()
            .map(|k| (k, self.rules.bonuses.get(k)))
            .collect::<Vec<_>>();
        serde_json::to_vec(&(
            self.rules.mode,
            self.rules.siren_resistance,
            &self.rules.draws,
            timings,
            gear,
            &self.rules.gear,
            self.rules.balloon,
            self.rules.balloon_lives,
            self.rules.radius,
            self.rules.cube_ms,
        ))
        .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod sweep;
