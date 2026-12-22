//! Bind all three authored model columns. An emitter, a projectile and its
//! recipient can be visible concurrently and have different transforms.
use super::*;
use openkart_rules::item_presentation::Mat4;
use serde::Deserialize;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Attach {
    Owner,
    Target,
    Ground,
    Projectile,
    Screen,
    Beam,
    Alert,
}
pub(super) struct Visual {
    pub(super) name: String,
    pub(super) phase: &'static str,
    attach: Attach,
}

pub(super) fn phase(name: &str, state: &str) -> Option<&'static str> {
    Some(match state.strip_prefix("State").unwrap_or(state) {
        "EatBonus" => "eatBonus",
        "HeadBandAffect" => "headband",
        "BonusAffect" => "bonus",
        "EmpShield" => "empShield",
        "EmpIgnore" => "empIgnore",
        "Escape" => "escape",
        "5" if name.starts_with("cokeRocket") => "use",
        "Use" => "use",
        "Set" | "SetEmp" => "set",
        "Affect" | "AffectMain" => "hit",
        "AffectSub" => "sub",
        "Shield" | "Defend" | "RocketShield" => "guard",
        "EscapeAffect" => "escape",
        "AffectSmall" | "Balloon" => "small",
        "PostAffect" | "Postaffect" => "post",
        "AfterBoost" if name == "infectedWaterFly" => "post",
        "Remove" | "Disappear" => "disappear",
        "Warning" => "warn",
        "Preaffect" => "pre",
        "Active" => "active",
        "End" => "disappear",
        "Explode" => "explode",
        "Eat" => "eat",
        "SpecialShield" => "special",
        "CountDown" => "countdown",
        "Siren" => "siren",
        _ => return None,
    })
}

fn overlay_path(c: &mut Client<'_>, root: &str) -> Option<String> {
    let mut paths = c.entries_with_prefix(&format!("item/{root}")).ok()?;
    paths.retain(|p| p.ends_with(".1s"));
    paths.sort_by_key(|p| !p.ends_with("_1600.1s"));
    paths.into_iter().find(|path| {
        let Ok(Some(asset)) = c.find_exact(path) else {
            return false;
        };
        let Ok(graph) = openkart_resources::parse_track(&asset.bytes) else {
            return false;
        };
        graph.object_ids().into_iter().any(|id| {
            graph
                .track_node_view(id)
                .is_some_and(|n| n.class() == "ReCamera")
        })
    })
}
impl RaceItems {
    #[cfg(test)]
    pub(super) fn has_screen(&self, name: &str) -> bool {
        self.visuals
            .values()
            .any(|v| v.name == name && v.attach == Attach::Screen)
    }
    fn add_model(&mut self, name: &str, phase: &'static str, attach: Attach, path: String) {
        let base = if phase == "use" {
            name.to_owned()
        } else {
            format!("{name}-{phase}")
        };
        let mut key = base.clone();
        let mut n = 0;
        while let Some(other) = self.models.get(&key) {
            if other == &path {
                return;
            }
            n += 1;
            key = format!("{base}:{n}");
        }
        self.visuals.insert(
            key.clone(),
            Visual {
                name: name.into(),
                phase,
                attach,
            },
        );
        self.models.insert(key, path);
    }

    pub(super) fn load_items(
        &mut self,
        c: &mut Client<'_>,
        required: Vec<String>,
    ) -> Result<(), String> {
        let guard = table(c, "shield").ok().and_then(|doc| {
            let row = rows(&doc, "state").find(|r| attr(r, "name") == Some("Shield"))?;
            model_path(c, "shield", row, &["item", "firing", "fired"])
        });
        for name in required {
            if self.defs.contains_key(&name) || matches!(name.as_str(), "booster" | "animalBooster")
            {
                continue;
            }
            let (root, index) = variant(&name);
            let doc = table(c, root).map_err(|e| format!("{name}: {e}"))?;
            let mut d = Definition::default();
            let mut docs = vec![(root, index, doc)];
            if name == "waterbombFly" {
                docs.push(("timeFlyBomb", 0, table(c, "timeFlyBomb")?));
            }
            if name == "blockRocket" {
                docs.push(("block", 0, table(c, "block")?));
            }
            for (r, profile, t) in &docs {
                audio::bind(c, &mut self.sounds, &name, r, *profile, t);
                if *r != "block" {
                    d.motion = motion::Reactions::load(c, r, *profile, t);
                }
                let mut seen = BTreeMap::new();
                for row in rows(t, "state") {
                    let Some(state) = attr(row, "name") else {
                        continue;
                    };
                    let n = seen.entry(state).or_insert(0usize);
                    *n += 1;
                    if *n != profile + 1 {
                        continue;
                    }
                    let Some(ph) = phase(&name, state) else {
                        continue;
                    };
                    if *r == "timeFlyBomb" && !matches!(ph, "set" | "hit")
                        || *r == "block" && ph != "hit"
                    {
                        continue;
                    }
                    let life = number(row, "life").unwrap_or_default();
                    d.duration.insert(ph, life);
                    if ph == "explode" || ph == "active" {
                        d.blast = attr(row, "size")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or_default();
                    }
                    if ph == "set" {
                        d.radius = attr(row, "size")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or_default();
                    }
                    for col in ["item", "firing", "fired"] {
                        let Some(path) = model_path(c, r, row, &[col]) else {
                            continue;
                        };
                        let a = match (col, ph) {
                            ("firing", "use" | "siren") => Attach::Owner,
                            ("fired", "use") => Attach::Target,
                            ("item", "use") if name == "magnet" => Attach::Beam,
                            ("item", "use") if Item::parse(&name).is_some_and(|i| i.ground()) => {
                                Attach::Ground
                            }
                            ("item", "use") => Attach::Projectile,
                            (_, "set" | "active" | "explode" | "disappear")
                                if name != "superMagnet" && name != "shield" =>
                            {
                                Attach::Ground
                            }
                            _ => Attach::Target,
                        };
                        self.add_model(&name, ph, a, path);
                    }
                }
            }
            if matches!(root, "waterFly" | "infectedWaterFly" | "snowWaterFly") {
                let path = format!("item/{root}/alert.1s");
                if c.find_exact(&path).ok().flatten().is_some() {
                    self.add_model(&name, "use", Attach::Alert, path);
                }
            }
            // Screen effects are separate scenes with a private camera.
            // Discover their localised filenames from the pack, and prefer
            // the higher-resolution scene when two versions are present.
            if matches!(
                name.as_str(),
                "honeyBee"
                    | "tigerRocket"
                    | "lionMaskRocket"
                    | "dinoClawRocket"
                    | "deliveryRocket"
                    | "pantherRocket"
                    | "oil"
            ) {
                if let Some(path) = overlay_path(c, root) {
                    self.add_model(&name, "hit", Attach::Screen, path.clone());
                    if d.life("small") != 0 {
                        self.add_model(&name, "small", Attach::Screen, path);
                    }
                }
            }
            // Some attack rows specify a defense duration but no asset.
            // Use the pack's own shield contact effect on the protected car.
            if let Some(path) = guard.as_ref() {
                for stage in ["guard", "special"] {
                    if !self
                        .visuals
                        .values()
                        .any(|v| v.name == name && v.phase == stage)
                    {
                        self.add_model(&name, stage, Attach::Target, path.clone());
                    }
                }
            }
            d.use_ms = d.life("use");
            d.affect_ms = d.life("hit");
            d.small_ms = d.duration.get("small").copied();
            let item = Item::parse(&name).ok_or_else(|| format!("unknown item: {name}"))?;
            d.validate(item)?;
            self.defs.insert(name, d);
        }
        Ok(())
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn take_released(&mut self, slot: usize) -> usize {
        std::mem::take(&mut self.released[slot])
    }
    #[cfg(feature = "desktop")]
    pub(crate) fn take_balloon(&mut self, slot: usize) -> Option<u32> {
        self.balloon_state[slot].take()
    }
    #[cfg(feature = "desktop")]
    pub(crate) fn instances(&self, key: &str) -> usize {
        match key {
            "target" => self.targets.len(),
            "cube" | "eaten" => self.cubes.len(),
            _ if self
                .visuals
                .get(key)
                .is_some_and(|v| matches!(v.attach, Attach::Screen | Attach::Alert)) =>
            {
                1
            }
            _ => self.view.active.len(),
        }
    }
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn placement(
        &self,
        key: &str,
        index: usize,
        now: u32,
    ) -> Option<(Mat4, Option<u32>)> {
        match key {
            "target" => {
                return self.targets[index]
                    .then(|| (place_world_matrix(matrix(self.positions[index + 1])), None))
            }
            "cube" => {
                let cube = &self.cubes[index];
                return (now >= cube.ready).then(|| (anchor(cube.pos, now), None));
            }
            "eaten" => {
                let cube = self.cubes.iter().filter(|c| c.ready > now).nth(index)?;
                return Some((
                    place_world_matrix(matrix(cube.pos)),
                    Some(cube.ready.saturating_sub(self.cube_ms)),
                ));
            }
            _ => (),
        }
        let v = self.visuals.get(key)?;
        let row = self
            .view
            .active
            .iter()
            .filter(|row| {
                row.item.name() == v.name
                    && row.phase == v.phase
                    && row.at <= now
                    && row.until > now
                    && (!matches!(v.attach, Attach::Screen | Attach::Alert)
                        || row.target == self.focus)
                    && (v.attach != Attach::Alert || row.until - now <= 1000)
            })
            .nth(index)?;
        let target = || row.ground.unwrap_or(self.poses[row.target]);
        let parent = match v.attach {
            Attach::Target | Attach::Screen | Attach::Alert => target(),
            Attach::Owner => self.poses[row.owner],
            Attach::Projectile => row.flight.unwrap_or(self.poses[row.owner]),
            Attach::Ground => matrix(row.from),
            Attach::Beam => {
                let mut m = self.poses[row.owner];
                let end = target();
                let delta: [f64; 3] = std::array::from_fn(|a| m[12 + a] - end[12 + a]);
                let len = delta[0].hypot(delta[1]);
                if len > 1e-6 {
                    m[0] = delta[1] / len;
                    m[1] = -delta[0] / len;
                    m[2] = 0.;
                    for a in 0..3 {
                        m[4 + a] = delta[a];
                    }
                }
                m
            }
        };
        Some((
            place_world_matrix(parent),
            Some(if v.attach == Attach::Alert {
                row.until.saturating_sub(1000)
            } else {
                row.at
            }),
        ))
    }
    pub(crate) fn accept_view(&mut self, view: ItemView, now: u32) {
        for (idx, cube) in self.cubes.iter_mut().enumerate() {
            cube.ready = view.taken.get(idx).copied().unwrap_or_default();
        }
        for c in &view.cues {
            if self.last_sound.is_some_and(|last| last >= c.serial) {
                continue;
            }
            self.last_sound = Some(c.serial);
            if now.saturating_sub(c.time) > 250 {
                continue;
            }
            let owner = usize::from(c.owner != self.focus);
            let target = usize::from(c.target != self.focus);
            if c.phase == "use" {
                self.released[c.owner] += 1;
            }
            if c.phase == "warn" && target != 0 {
                continue;
            }
            if c.phase == "eaten" {
                if owner == 0 {
                    self.cues.push("eaten".into());
                }
                continue;
            }
            // Deduplicate roles inside one launch, never two different shots
            // received together after a skipped display frame.
            let mut launch = Vec::new();
            audio::emit(
                &self.sounds,
                if c.cast.is_some() {
                    &mut launch
                } else {
                    &mut self.cues
                },
                c.item.name(),
                &c.phase,
                owner,
                target,
            );
            self.cues.extend(launch);
        }
        for (slot, &state) in view.balloons.iter().enumerate() {
            if self.view.balloons[slot] != state {
                self.balloon_state[slot] = Some(u32::from(state));
                if slot == self.focus && state > 0 {
                    self.cues.push(format!("balloon-{}", state - 1));
                }
            }
        }
        self.view = view;
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Visible {
    cast: u64,
    item: Item,
    phase: String,
    owner: usize,
    target: usize,
    at: u32,
    until: u32,
    flight: Option<Mat4>,
    ground: Option<Mat4>,
    from: Point,
}
/// Self-contained live stages and a short sound history survive skipped network
/// frames. The pack, geometry and physics controllers stay local.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ItemView {
    pub(crate) now: u32,
    active: Vec<Visible>,
    cues: Vec<game::Cue>,
    taken: Vec<u32>,
    allies: [u8; 8],
    aims: [game::Aim; 8],
    pub(crate) capacity: [u8; 8],
    scan_mask: u8,
    balloons: [u8; 8],
    scanned: Vec<Vec<f64>>,
    pub(crate) slots: Vec<([f64; 3], [bool; 3])>,
}
impl ItemView {
    pub fn aim(&self, slot: usize) -> Option<Option<usize>> {
        match self.aims.get(slot)? {
            game::Aim::Idle => None,
            game::Aim::Seeking => Some(None),
            game::Aim::Locked(target) => Some(Some(*target)),
        }
    }
    pub fn hidden(&self, focus: usize, other: usize) -> bool {
        other != focus
            && other < 8
            && focus < 8
            && self.allies[focus] & (1 << other) == 0
            && self.active.iter().any(|c| {
                c.item == Item::TigerGhost
                    && c.target == other
                    && c.phase == "hit"
                    && c.until > self.now
            })
    }
    pub fn scanned(&self, focus: usize) -> Option<Vec<Vec<f64>>> {
        (focus < 8 && self.scan_mask & (1 << focus) != 0).then(|| {
            self.scanned
                .iter()
                .enumerate()
                .map(|(i, slots)| {
                    if self.allies[focus] & (1 << i) == 0 {
                        slots.clone()
                    } else {
                        vec![]
                    }
                })
                .collect()
        })
    }
    pub fn validate(&self, count: usize, step: u32, boxes: usize) -> bool {
        self.aims
            .iter()
            .all(|a| !matches!(a,game::Aim::Locked(j) if *j>=count))
            && self.balloons.iter().all(|b| *b <= 2)
            && self.capacity.iter().all(|n| *n <= 3)
            && self.now == step.saturating_sub(1).saturating_mul(crate::TICK_MS)
            && self.slots.len() == count
            && count <= 8
            && self.slots.iter().all(|s| {
                s.0.iter()
                    .all(|x| x.is_finite() && x.fract() == 0. && (-1.0..=255.0).contains(x))
            })
            && (self.scanned.is_empty()
                || self.scanned.len() == count
                    && self
                        .scanned
                        .iter()
                        .all(|s| s.len() <= 3 && s.iter().all(|n| n.is_finite())))
            && self.taken.len() == boxes
            && boxes <= 4096
            && self.cues.len() <= 1024
            && self.active.len() <= 1024
            && self.cues.iter().all(|c| {
                c.owner < count && c.target < count && c.time <= self.now && c.phase.len() <= 32
            })
            && self.active.iter().all(|c| {
                c.owner < count
                    && c.target < count
                    && c.at <= c.until
                    && c.phase.len() <= 32
                    && c.from
                        .iter()
                        .chain(c.flight.iter().flatten())
                        .chain(c.ground.iter().flatten())
                        .all(|v| v.is_finite())
            })
    }
}
impl ItemState {
    pub fn presentation(&self) -> ItemView {
        let scan_mask = self
            .cars
            .iter()
            .enumerate()
            .fold(0, |m, (i, c)| m | (u8::from(c.scan_until > self.step) << i));
        let balloons = std::array::from_fn(|i| match self.cars.get(i) {
            Some(c) if c.pop_until > self.step => 1,
            Some(c) if c.balloon_ready > self.step => 2,
            _ => 0,
        });
        ItemView {
            now: self.now,
            balloons,
            capacity: self.capacity,
            allies: self.allies,
            aims: std::array::from_fn(|i| self.cars.get(i).map_or(game::Aim::Idle, |c| c.aim)),
            scan_mask,
            scanned: if scan_mask == 0 {
                vec![]
            } else {
                self.cars
                    .iter()
                    .map(|c| c.names().map(slot_icon).collect())
                    .collect()
            },
            active: self
                .casts
                .iter()
                .filter_map(|c| {
                    if c.end <= self.now || c.start > self.now {
                        return None;
                    }
                    Some(Visible {
                        cast: c.id,
                        item: Item::parse(&c.name)?,
                        phase: if c.hit { c.phase } else { "use" }.into(),
                        owner: c.owner,
                        target: c.target,
                        at: if c.hit { c.impact } else { c.start },
                        until: if c.hit { c.end } else { c.impact },
                        flight: c.flight.as_ref().map(|f| f.matrix),
                        ground: c.impact_anchor,
                        from: c.from,
                    })
                })
                .collect(),
            cues: self.cues.clone(),
            taken: self
                .ready
                .iter()
                .map(|&t| {
                    if t > self.step {
                        self.now
                            .saturating_add(((t - self.step) as u32).saturating_mul(crate::TICK_MS))
                    } else {
                        0
                    }
                })
                .collect(),
            slots: self.cars.iter().map(|c| c.hud(self.step)).collect(),
        }
    }
}
