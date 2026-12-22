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
fn slot_icon(name: &str) -> f64 {
    match name {
        "ufo" => 3.,
        "waterFly" => 4.,
        "magnet" => 5.,
        "booster" => 6.,
        "rocket" => 7.,
        "waterBomb" => 9.,
        "shield" => 10.,
        "angel" => 11.,
        "goldRocket" => 32.,
        "guideRocket" => 33.,
        "waterMine" => 37.,
        "superMagnet" => 5.,
        "cokeRocketWorldCup" => 7.,
        s if s.ends_with("Shield") => 10.,
        s if s.ends_with("Rocket") => 7.,
        s if s.ends_with("WaterFly") => 4.,
        s if s.ends_with("Bomb") => 9.,
        _ => -1.,
    }
}

use std::collections::{BTreeMap, VecDeque};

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
    pub model_count: usize,
    pub sound_count: usize,
}
#[derive(Clone, Default)]
struct Definition {
    use_ms: u32,
    affect_ms: u32,
    small_ms: Option<u32>,
    model: Option<String>,
    hit: Option<String>,
    sound: Option<String>,
    hit_sound: Option<String>,
}
#[derive(Default)]
struct Bonus {
    transforms: BTreeMap<String, (String, u32)>,
    chance: BTreeMap<String, u32>,
}
fn probability(raw: &str) -> Option<u32> {
    raw.split(',')
        .next()?
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|n| *n <= 100)
}
impl Bonus {
    fn resists(&self, name: &str, roll: u32) -> bool {
        self.applies(
            match name {
                "waterFly" => "waterfly",
                "waterBomb" => "onlyWaterBomb",
                _ => name,
            },
            roll,
        )
    }
    fn applies(&self, key: &str, roll: u32) -> bool {
        self.chance.get(key).is_some_and(|p| roll < *p)
    }
    fn convert(&self, item: &str, roll: u32) -> String {
        if item == "waterFly"
            && (self.applies("waterflyToWaterBomb", roll) || self.applies("allflyToAllBomb", roll))
        {
            return "waterBomb".into();
        }
        self.transforms
            .get(item)
            .filter(|(_, p)| roll < *p)
            .map_or_else(|| item.to_owned(), |(v, _)| v.clone())
    }
}
pub(crate) struct Cube {
    pub pos: Point,
    pub ready: u32,
}
pub(crate) struct Cast {
    pub phase: &'static str,
    pub flight: Option<ItemFlightState>,
    pub owner: usize,
    pub name: String,
    pub start: u32,
    pub from: Point,
    pub target: usize,
    pub impact: u32,
    pub end: u32,
    pub hit: bool,
}
// C2BEF9 always loads rockets. Only subsequent cube pickups use +B18.
struct AttackSlot {
    id: u32,
    count: u32,
    pickup_id: u32,
}
impl AttackSlot {
    fn new(count: u32, configured: Option<u32>) -> Self {
        Self {
            id: 7,
            count,
            pickup_id: configured.filter(|id| (1..139).contains(id)).unwrap_or(7),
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
pub(crate) struct RaceItems {
    pub balloon: Option<(u32, u32)>,
    pub balloon_state: Option<u32>,
    pop_until: u32,
    reborn_until: u32,
    balloon_lives: [u32; 2],
    pub released: bool,
    pub cubes: Vec<Cube>,
    pub targets: Vec<bool>,
    pub attack: bool,
    initial_ammo: u32,
    attack_slot: AttackSlot,
    target_radius: f64,
    pub positions: Vec<Point>,
    pub casts: Vec<Cast>,
    pub models: BTreeMap<String, String>,
    pub sounds: BTreeMap<String, String>,
    pub cues: Vec<String>,
    pub cube_ms: u32,
    radius: f64,
    defs: BTreeMap<String, Definition>,
    bonuses: BTreeMap<u16, Bonus>,
    pub karts: Vec<u16>,
    pool: Vec<String>,
    slots: Vec<VecDeque<(String, u32)>>,
    shields: Vec<u32>,
    seed: u32,
    capacity: usize,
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
        if attr(r, "gitType") != Some("no_flag") {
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
pub(crate) fn diff(a: Point, b: Point) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f64>()
}
// Shared draw order, including gear rolls on karts without bonuses.
pub(crate) fn roll(seed: &mut u32, n: u32) -> u32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    ((*seed as u64 * n as u64) >> 32) as u32
}
pub(crate) fn draw(seed: &mut u32, n: u32) -> (usize, u32) {
    (roll(seed, n) as usize, roll(seed, 100))
}
pub(crate) fn impact_rolls(seed: &mut u32) -> (u32, u32) {
    (roll(seed, 100), roll(seed, 100))
}
pub(crate) fn shield_blocks(until: u64, now: u64) -> bool {
    until > now
}
impl RaceItems {
    pub fn load(
        c: &mut Client<'_>,
        level: &Value,
        track: &str,
        attack: bool,
    ) -> Result<Self, String> {
        let mut bonuses = BTreeMap::new();
        let region = c.region().to_ascii_lowercase();
        for suffix in [String::new(), format!("@{region}")] {
            let path = format!("item/slot/transformByKart{suffix}.bml");
            if let Some(f) = c.find_exact(&path)? {
                conversions(&read_pack_document(&f.bytes)?, &mut bonuses)?;
            }
        }
        for local in [false, true] {
            if let Some(t) = crate::host::race_equipment::item_table(c, local)? {
                for r in rows(&t, "kart") {
                    if let Some(id) = number(r, "id").and_then(|n| u16::try_from(n).ok()) {
                        let b = bonuses.entry(id).or_default();
                        for key in [
                            "rocket",
                            "banana",
                            "waterMine",
                            "mine",
                            "devil",
                            "useTwoRocket",
                            "useTwoGoldRocket",
                            "waterAngel",
                            "eatMine",
                            "eatForceZone",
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
        let mut karts = vec![0];
        for actor in rows(level, "AiKart") {
            karts.push(
                required(actor, "kartId")?
                    .parse()
                    .map_err(|_| "invalid AI kart")?,
            );
        }
        let ammo = number(level, "RocketCount").unwrap_or_default();
        let attack_slot = AttackSlot::new(ammo, number(level, "useItemId"));
        let pool: Vec<_> = if attack {
            if attack_slot.pickup_id == 7 || ammo > 0 {
                "Rocket"
            } else {
                "Booster"
            }
        } else {
            required(level, "item")?
        }
        .split(';')
        .filter(|s| !s.is_empty())
        .map(canonical)
        .collect();
        if pool.is_empty() {
            return Err("empty story item pool".into());
        }
        let defs = BTreeMap::new();
        let mut models = BTreeMap::new();
        let mut sounds = BTreeMap::new();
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
        let cube_ms = number(eaten, "life").ok_or("missing cube recovery")?;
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
        let mut balloon_lives = [0; 2];
        if let Ok(t) = table(c, "balloon") {
            for (i, state) in ["Affect", "Reborn"].into_iter().enumerate() {
                if let Some(r) = rows(&t, "state").find(|r| attr(r, "name") == Some(state)) {
                    balloon_lives[i] = number(r, "life").unwrap_or_default();
                    if let Some(p) = sound(c, "balloon", r) {
                        sounds.insert(format!("balloon-{i}"), p);
                    }
                }
            }
        }
        let mut required_items = pool.clone();
        if pool.iter().any(|s| s == "waterFly") {
            required_items.push("waterBomb".into());
        }
        for k in &karts[1..] {
            if let Some(b) = bonuses.get(k) {
                required_items.extend(b.transforms.values().map(|x| x.0.clone()));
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
            attack,
            initial_ammo: ammo,
            attack_slot,
            targets: vec![],
            target_radius,
            balloon: None,
            balloon_state: None,
            pop_until: 0,
            reborn_until: 0,
            balloon_lives,
            released: false,
            bonuses,
            karts,
            pool,
            defs,
            cube_ms,
            radius,
            models,
            sounds,
            cubes: vec![],
            casts: vec![],
            positions: vec![[0.; 3]; n],
            slots: vec![VecDeque::new(); n],
            shields: vec![0; n],
            cues: vec![],
            seed: 1,
            capacity: 2,
        };
        result.load_items(c, required_items);
        Ok(result)
    }
    fn load_items(&mut self, c: &mut Client<'_>, required_items: Vec<String>) {
        let Self {
            models,
            sounds,
            defs,
            ..
        } = self;
        for name in required_items {
            if defs.contains_key(&name) || name == "booster" {
                continue;
            }
            let (root, index) = variant(&name);
            let Ok(t) = table(c, root) else { continue };
            let state_row = |state: &str| {
                rows(&t, "state")
                    .filter(|r| attr(r, "name") == Some(state))
                    .nth(index)
            };
            let Some(use_row) = state_row("Use") else {
                continue;
            };
            let mut d = Definition {
                use_ms: number(use_row, "life").unwrap_or_default(),
                model: model_path(c, root, use_row, &["item", "firing", "fired"]),
                sound: sound(c, root, use_row),
                ..Default::default()
            };
            if let Some(hit) = state_row("Affect") {
                d.affect_ms = number(hit, "life").unwrap_or_default();
                d.hit = model_path(c, root, hit, &["item", "fired"]);
                d.hit_sound = sound(c, root, hit);
            }
            if name == "blockRocket" {
                let block = table(c, "block").ok();
                if let Some(hit) = block
                    .as_ref()
                    .and_then(|t| rows(t, "state").find(|r| attr(r, "name") == Some("Affect")))
                {
                    d.hit = model_path(c, "block", hit, &["item", "fired"]);
                    d.hit_sound = sound(c, "block", hit);
                    d.affect_ms += number(hit, "life").unwrap_or_default();
                }
            }
            for (key, m, s) in [
                (name.clone(), &d.model, &d.sound),
                (format!("{name}-hit"), &d.hit, &d.hit_sound),
            ] {
                if let Some(path) = m {
                    models.insert(key.clone(), path.clone());
                }
                if let Some(path) = s {
                    sounds.insert(key, path.clone());
                }
            }
            for (state, suffix) in [
                ("AffectSmall", "small"),
                ("EscapeAffect", "escape"),
                ("Shield", "guard"),
            ] {
                if let Some(row) = state_row(state).or_else(|| {
                    if state == "Shield" {
                        state_row("Defend")
                    } else {
                        None
                    }
                }) {
                    if suffix == "small" {
                        d.small_ms = number(row, "life");
                    }
                    let key = format!("{name}-{suffix}");
                    if let Some(path) = model_path(c, root, row, &["item", "fired", "firing"]) {
                        models.insert(key.clone(), path);
                    }
                    if let Some(path) = sound(c, root, row) {
                        sounds.insert(key, path);
                    }
                }
            }
            defs.insert(name, d);
        }
    }
    pub fn select_kart(&mut self, c: &mut Client<'_>, id: u16) -> Result<(), String> {
        self.karts[0] = id;
        if let Some(b) = self.bonuses.get(&id) {
            self.load_items(c, b.transforms.values().map(|x| x.0.clone()).collect());
        }
        Ok(())
    }
    pub fn prepare(&mut self, g: &openkart_resources::AssetGraph) -> Result<(), String> {
        if self.attack && self.models.contains_key("target") {
            let points = openkart_resources::track_admission::story_targets(g)?;
            if points.is_empty() {
                return Err("missing authored target markers".into());
            }
            self.targets = vec![true; points.len()];
            self.positions.truncate(1);
            self.positions.extend(points);
        }
        self.cubes = openkart_resources::track_admission::story_cubes(g)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|pos| Cube { pos, ready: 0 })
            .collect();
        Ok(())
    }
    pub fn reset(&mut self) {
        for c in &mut self.cubes {
            c.ready = 0
        }
        for s in &mut self.slots {
            s.clear()
        }
        self.pop_until = 0;
        self.reborn_until = 0;
        self.balloon_state = Some(0);
        self.released = false;
        self.positions[0] = [0.; 3];
        self.targets.fill(true);
        self.attack_slot = AttackSlot::new(self.initial_ammo, Some(self.attack_slot.pickup_id));
        self.shields.fill(0);
        self.casts.clear();
        self.cues.clear();
        self.seed = 1;
    }
    fn roll(&mut self, n: u32) -> u32 {
        roll(&mut self.seed, n)
    }
    fn pickup(&mut self, i: usize, now: u32) {
        let (idx, roll) = draw(&mut self.seed, self.pool.len() as u32);
        let mut name = self.pool[idx].clone();
        if let Some(b) = self.bonuses.get(&self.karts[i]) {
            name = b.convert(&name, roll)
        }
        self.slots[i].push_back((name, now + 1));
    }
    pub fn step<E: RaceEngine>(
        &mut self,
        s: &mut NativeSession<E>,
        id: u32,
        others: &[Value],
        stats: &mut Stats,
    ) -> Result<(), String> {
        let now = s.last.elapsed_ms as u32;
        self.capacity = s.scenario_config["itemSlots"]
            .as_u64()
            .unwrap_or(2)
            .clamp(1, 3) as usize;
        self.cues.clear();
        if self.pop_until > 0 && now >= self.pop_until {
            self.pop_until = 0;
            self.balloon_state = Some(2);
            self.cues.push("balloon-1".into());
        }
        self.positions[0] = s.last.position;
        if others.len() + 1 != self.positions.len() {
            return Err("story opponent count changed".into());
        }
        for (i, o) in others.iter().enumerate() {
            let [x, y, z] = vec3(&o["position"]);
            self.positions[i + 1] = [x, z, -y];
        }
        stats.model_count = self.models.len();
        stats.sound_count = self.sounds.len();
        stats.cubes = self.cubes.len();
        stats.conversions = self
            .bonuses
            .get(&self.karts[0])
            .map_or(0, |x| x.transforms.len());
        for j in 0..self.cubes.len() {
            let cube = &self.cubes[j];
            if now < cube.ready {
                continue;
            }
            if let Some(i) = self.positions.iter().enumerate().position(|(i, p)| {
                self.slots[i].len() < self.capacity
                    && diff(*p, cube.pos) <= self.radius * self.radius
            }) {
                self.cubes[j].ready = now + self.cube_ms;
                self.pickup(i, now);
                if i == 0 {
                    stats.collected += 1;
                    self.cues.push("eaten".into())
                }
            }
        }
        let pressed = std::mem::take(&mut s.story_use);
        for i in 0..self.slots.len() {
            if i == 0 && !pressed {
                continue;
            }
            if self.slots[i].front().is_none_or(|(_, at)| *at > now) {
                continue;
            }
            let (name, _) = self.slots[i].pop_front().unwrap();
            if i == 0 {
                self.released = true;
                stats.used += 1
            } else {
                stats.ai_used += 1
            }
            if name == "booster" {
                if i == 0 {
                    s.engine
                        .story_local_item(
                            s.session,
                            s.race,
                            "booster",
                            [0.; 3],
                            s.scenario_config["itemBoostMs"].as_f64().unwrap_or(3000.),
                        )
                        .map_err(|e| e.to_string())?;
                } else {
                    s.engine
                        .story_fleet_command(
                            id,
                            &json!({"op":"boost","index":i-1,"time":now}).to_string(),
                        )
                        .map_err(|e| e.to_string())?;
                }
                continue;
            }
            let d = self
                .defs
                .get(&name)
                .cloned()
                .ok_or_else(|| format!("missing story item definition: {name}"))?;
            let extra = match name.as_str() {
                "rocket" => Some("useTwoRocket"),
                "goldRocket" => Some("useTwoGoldRocket"),
                _ => None,
            };
            let defense = name.to_lowercase().contains("shield") || name == "angel";
            let target = if defense {
                i
            } else if i != 0 {
                0
            } else {
                others
                    .iter()
                    .enumerate()
                    .max_by(|(_, a), (_, b)| {
                        a["route"]["distance"]
                            .as_f64()
                            .partial_cmp(&b["route"]["distance"].as_f64())
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map_or(1, |(j, _)| j + 1)
            };
            if defense {
                self.shields[i] = now + d.use_ms + d.affect_ms;
            }
            self.cues.push(name.clone());
            let roll = self.roll(100);
            let double = extra.is_some_and(|k| {
                self.bonuses
                    .get(&self.karts[i])
                    .is_some_and(|b| b.applies(k, roll))
            });
            if double {
                stats.extra_shots += 1;
            }
            for _ in 0..=usize::from(double) {
                let flight = FlightKind::parse(if name.ends_with("Rocket") {
                    "rocket"
                } else {
                    &name
                })
                .ok()
                .and_then(|kind| {
                    let [x, y, z] = self.positions[target];
                    ItemFlightState::new(
                        kind,
                        now.into(),
                        d.use_ms.into(),
                        matrix(self.positions[i]),
                        Some([x, -z, y]),
                    )
                    .ok()
                });
                self.casts.push(Cast {
                    phase: "hit",
                    flight,
                    owner: i,
                    name: name.clone(),
                    start: now,
                    from: self.positions[i],
                    target,
                    impact: now + d.use_ms,
                    end: now + d.use_ms + d.affect_ms,
                    hit: false,
                });
            }
        }
        for j in 0..self.casts.len() {
            let cast = &mut self.casts[j];
            if let Some(flight) = &mut cast.flight {
                if !cast.hit {
                    flight.update(
                        now.into(),
                        &matrix(self.positions[cast.owner]),
                        Some(&matrix(self.positions[cast.target])),
                    );
                }
            }
            if cast.name.to_lowercase().contains("magnet") && now < cast.impact {
                if cast.owner == 0 {
                    let p = self.positions[cast.target];
                    let len = diff(p, self.positions[0]).sqrt();
                    if len > 1. {
                        let velocity = std::array::from_fn(|a| {
                            (p[a] - self.positions[0][a]) / len * len.min(65.)
                        });
                        s.engine
                            .story_local_item(s.session, s.race, "pull", velocity, 0.)
                            .map_err(|e| e.to_string())?;
                    }
                } else if !cast.hit {
                    s.engine
                        .story_fleet_command(
                            id,
                            &json!({"op":"boost","index":cast.owner-1,"time":now}).to_string(),
                        )
                        .map_err(|e| e.to_string())?;
                    self.casts[j].hit = true;
                }
                continue;
            }
            if cast.hit || now < cast.impact {
                continue;
            }
            let (roll, gear_roll) = impact_rolls(&mut self.seed);
            let c = &mut self.casts[j];
            c.hit = true;
            let target = c.target;
            if c.name.contains("hield") || c.name == "angel" {
                self.cues.push(format!("{}-hit", c.name));
                continue;
            }
            let bonus = self.bonuses.get(&self.karts[target]);
            let guard = shield_blocks(self.shields[target].into(), now.into())
                || bonus.is_some_and(|b| b.resists(&c.name, roll));
            let escape = matches!(c.name.as_str(), "waterFly" | "waterBomb" | "waterMine")
                && bonus.is_some_and(|b| b.applies("waterAngel", gear_roll));
            if guard || escape {
                if guard {
                    self.shields[target] = 0;
                }
                c.phase = if guard { "guard" } else { "escape" };
                self.cues.push(format!("{}-{}", c.name, c.phase));
                stats.blocked += 1;
                continue;
            }
            if target == 0
                && matches!(c.name.as_str(), "rocket" | "guideRocket")
                && now >= self.reborn_until
            {
                if let Some((prob, effect)) = self.balloon.filter(|(p, _)| *p > 0) {
                    let success = gear_roll < prob;
                    if success || effect == 1 {
                        self.pop_until = now + self.balloon_lives[0];
                        self.reborn_until = self.pop_until + self.balloon_lives[1];
                        self.balloon_state = Some(1);
                        stats.balloon_pops += 1;
                        self.cues.push("balloon-0".into());
                    }
                    if success {
                        c.phase = "small";
                        stats.reduced_hits += 1;
                        if let Some(life) = self.defs.get(&c.name).and_then(|d| d.small_ms) {
                            c.end = now + life;
                        }
                    }
                }
            }
            self.cues.push(format!("{}-{}", c.name, c.phase));
            if c.end <= c.impact {
                continue;
            }
            if target == 0 {
                let velocity = if c.name == "ufo" {
                    s.last.velocity.map(|v| v * 0.5)
                } else {
                    [0.; 3]
                };
                s.engine
                    .story_local_item(s.session, s.race, "stop", velocity, 0.)
                    .map_err(|e| e.to_string())?;
            } else if c.name == "ufo" {
                s.engine
                    .story_fleet_command(
                        id,
                        &json!({"op":"item","item":3,"index":target-1,"until":c.end,"at":now})
                            .to_string(),
                    )
                    .map_err(|e| e.to_string())?;
            } else {
                s.engine
                    .story_fleet_command(
                        id,
                        &json!({"op":"slow","index":target-1,"until":c.end}).to_string(),
                    )
                    .map_err(|e| e.to_string())?;
            }
        }
        if self.casts.iter().any(|c| {
            c.hit
                && matches!(c.phase, "hit" | "small")
                && c.target == 0
                && c.end > now
                && c.name != "angel"
                && !c.name.contains("hield")
                && c.name != "ufo"
                && c.impact < now
        }) {
            s.engine
                .story_local_item(s.session, s.race, "stop", [0.; 3], 0.)
                .map_err(|e| e.to_string())?;
        }
        self.casts.retain(|c| c.end > now);
        s.last.slot_count = self.capacity as u32;
        s.last.slots =
            std::array::from_fn(|i| self.slots[0].get(i).map_or(-1., |v| slot_icon(&v.0)));
        stats.inventory = self.slots[0].iter().map(|x| x.0.clone()).collect();
        Ok(())
    }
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
fn special_kart_water_conversion_and_resistance() {
    let mut bonus = Bonus::default();
    bonus.chance.insert("waterflyToWaterBomb".into(), 100);
    bonus
        .chance
        .insert("waterfly".into(), probability("20,80").unwrap());
    assert_eq!(bonus.convert("waterFly", 99), "waterBomb");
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
    pack.prepare_story_kart(&mut m, "solid4")?;
    let items = m.items.as_mut().unwrap();
    assert_eq!(items.karts, [19, 24]);
    assert_eq!(
        items
            .bonuses
            .values()
            .filter(|b| !b.transforms.is_empty())
            .count(),
        245
    );
    assert_eq!(
        items
            .bonuses
            .values()
            .map(|b| b.transforms.len())
            .sum::<usize>(),
        607
    );
    assert_eq!(items.bonuses[&1410].convert("rocket", 99), "tigerRocket");
    assert_eq!(items.bonuses[&1453].convert("magnet", 99), "superMagnet");
    assert!(items.bonuses[&1380].applies("useTwoRocket", 99));
    assert_eq!(items.bonuses[&1380].convert("waterFly", 99), "snowWaterFly");
    let names: std::collections::BTreeSet<_> = items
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
    );
    let missing = names
        .iter()
        .filter(|n| n.as_str() != "booster" && !items.defs.contains_key(*n))
        .collect::<Vec<_>>();
    assert!(missing.is_empty(), "{missing:?}");
    assert_eq!(items.defs["protectShield"].affect_ms, 4000);
    assert_eq!(items.defs["superShield"].use_ms, 3000);
    assert_eq!(items.balloon_lives, [1000, 1000]);
    assert_eq!(items.defs["rocket"].small_ms, Some(1000));
    assert!(items.models.contains_key("cube") && items.models.contains_key("eaten"));
    assert!(items.sounds.contains_key("eaten"));
    assert!(items
        .pool
        .iter()
        .all(|s| s == "booster" || items.defs.contains_key(s)));
    items.pickup(0, 10);
    assert_eq!(items.slots[0].len(), 1);
    items.reset();
    assert!(items.slots[0].is_empty());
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

impl RaceItems {
    pub fn attack_step<E: RaceEngine>(
        &mut self,
        s: &mut NativeSession<E>,
        stats: &mut Stats,
    ) -> Result<(), String> {
        let now = s.last.elapsed_ms as u32;
        let p = s.last.position;
        self.positions[0] = p;
        self.cues.clear();

        for cube in &mut self.cubes {
            if cube.ready <= now && diff(p, cube.pos) <= self.radius * self.radius {
                cube.ready = now + self.cube_ms;
                self.attack_slot.pickup();
                stats.collected += 1;
                self.cues.push("eaten".into());
            }
        }
        for shot in &mut self.casts {
            if shot.hit {
                continue;
            }
            if let Some(f) = &mut shot.flight {
                f.update(
                    now.into(),
                    &matrix(p),
                    Some(&matrix(self.positions[shot.target])),
                );
            }
            if now >= shot.impact {
                shot.hit = true;
                self.targets[shot.target - 1] = false;
                self.cues.push("rocket-hit".into());
            }
        }
        self.casts.retain(|c| c.end > now);
        let pressed = std::mem::take(&mut s.story_use);
        if self.attack_slot.count > 0 && pressed {
            let target = self
                .positions
                .iter()
                .enumerate()
                .skip(1)
                .filter(|(i, q)| {
                    self.targets[*i - 1]
                        && !self.casts.iter().any(|c| c.target == *i)
                        && diff(p, **q) < 150. * 150.
                        && (0..3)
                            .map(|a| (q[a] - p[a]) * s.last.forward[a])
                            .sum::<f64>()
                            > 0.
                })
                .min_by(|a, b| diff(p, *a.1).total_cmp(&diff(p, *b.1)));
            if let Some((i, &q)) = target.filter(|_| self.attack_slot.id == 7) {
                let d = self.defs.get("rocket").ok_or("missing rocket definition")?;
                let flight = ItemFlightState::new(
                    FlightKind::parse("rocket")?,
                    now.into(),
                    d.use_ms.into(),
                    matrix(p),
                    Some([q[0], -q[2], q[1]]),
                )?;
                self.casts.push(Cast {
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
                self.cues.push("rocket".into());
                self.released = true;
            } else if self.attack_slot.id == 6 {
                s.engine
                    .story_local_item(
                        s.session,
                        s.race,
                        "booster",
                        [0.; 3],
                        s.scenario_config["itemBoostMs"].as_f64().unwrap_or(3000.),
                    )
                    .map_err(|e| e.to_string())?;
                self.attack_slot.count -= 1;
                stats.used += 1;
            }
        }
        if self
            .targets
            .iter()
            .zip(&self.positions[1..])
            .any(|(&live, &q)| live && diff(p, q) < self.target_radius.powi(2))
        {
            s.engine
                .story_local_item(s.session, s.race, "stop", [0.; 3], 0.)
                .map_err(|e| e.to_string())?;
        }
        stats.targets = self.targets.len();
        stats.destroyed = self.targets.iter().filter(|&&live| !live).count();

        stats.model_count = self.models.len();
        stats.sound_count = self.sounds.len();
        stats.cubes = self.cubes.len();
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
