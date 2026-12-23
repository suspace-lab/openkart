//! Bind all three authored model columns. An emitter, a projectile and its
//! recipient can be visible concurrently and have different transforms.
use super::*;
#[cfg(any(feature = "desktop", test))]
use openkart_rules::item_presentation::Mat4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Attach {
    Owner,
    Target,
    Ground,
    Projectile,
    Screen,
    Beam,
    Alert,
    Lucci,
}
#[derive(Clone)]
pub(super) struct Visual {
    pub(super) name: String,
    pub(super) phase: &'static str,
    attach: Attach,
    #[cfg(any(feature = "desktop", test))]
    repaint: Option<bool>,
}

pub(super) fn phase(name: &str, state: &str) -> Option<&'static str> {
    Some(match state.strip_prefix("State").unwrap_or(state) {
        "EatBonus" => "eatBonus",
        "HeadBandAffect" => "headband",
        "BonusAffect" => "bonus",
        "BobusAffect" if name == "areaUfo" => "bonus",
        "AreaAffect" if name == "areaUfo" => "area",
        "RocketSpecialShield" => "rocketSpecial",
        "EmpSpecialShield" => "empSpecial",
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
impl ItemMedia {
    // The common coin scene also serves other items with different amounts.
    // P3563 accepts an amount at runtime. Use 10 for local presentation
    // only. The character's lucciUfo value is the chance, not the amount.
    #[cfg(feature = "desktop")]
    pub(crate) fn lucci_amount(&self, key: &str) -> Option<u16> {
        (self.visuals.get(key)?.attach == Attach::Lucci).then_some(10)
    }
    #[cfg(test)]
    pub(super) fn has_screen(&self, name: &str) -> bool {
        self.visuals
            .values()
            .any(|v| v.name == name && v.attach == Attach::Screen)
    }
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn texture_alpha(&self, key: &str) -> Option<f32> {
        let visual = self.visuals.get(key)?;
        if visual.name == "cloud" && matches!(visual.phase, "use" | "set" | "disappear") {
            if self.spectator {
                Some(0.5)
            } else {
                self.cloud_alpha
            }
        } else {
            None
        }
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
                #[cfg(any(feature = "desktop", test))]
                repaint: None,
            },
        );
        self.models.insert(key, path);
    }
}
impl RaceItems {
    pub(super) fn load_items(
        &mut self,
        c: &mut Client<'_>,
        required: Vec<String>,
    ) -> Result<(), String> {
        let media = self.purpose != Purpose::Grid;
        let guard = media
            .then(|| table(c, "shield").ok())
            .flatten()
            .and_then(|doc| {
                let row = rows(&doc, "state").find(|r| attr(r, "name") == Some("Shield"))?;
                model_path(c, "shield", row, &["item", "firing", "fired"])
            });
        for name in required {
            if self.rules.defs.contains_key(&name)
                || matches!(name.as_str(), "booster" | "animalBooster")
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
                if media {
                    audio::bind(c, &mut self.media.sounds, &name, r, *profile, t);
                }
                if *r != "block" && matches!(self.purpose, Purpose::Story | Purpose::Grid) {
                    self.motion.0.insert(
                        name.clone(),
                        crate::item_motion::Reactions::load(c, r, *profile, t),
                    );
                }
                #[cfg(feature = "desktop")]
                if self.purpose == Purpose::Display && self.media.teams && name == "waterBomb" {
                    // Only declared team textures bound by the scene can be repainted.
                    self.media.water_textures.extend(
                        rows(t, "repaint")
                            .filter(|row| attr(row, "color").is_none())
                            .filter_map(|row| attr(row, "texture"))
                            .filter(|name| !name.is_empty())
                            .map(str::to_owned),
                    );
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
                    // On contact the receiver starts a separate bomb. Its Use
                    // times the fuse, while the fly's Use times the flight.
                    if *r == "timeFlyBomb" && ph == "use" {
                        d.duration
                            .insert("countdown", number(row, "life").unwrap_or_default());
                        continue;
                    }
                    if *r == "waterbombFly" && ph == "countdown"
                        || *r == "timeFlyBomb" && !matches!(ph, "set" | "hit")
                        || *r == "block" && ph != "hit"
                    {
                        continue;
                    }
                    let life = number(row, "life").unwrap_or_default();
                    d.duration.insert(ph, life);
                    if ph == "explode" || ph == "active" || (name == "areaUfo" && ph == "bonus") {
                        d.blast = attr(row, "size")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or_default();
                    }
                    if ph == "set" || (name == "areaUfo" && ph == "hit") {
                        d.radius = attr(row, "size")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or_default();
                    }
                    if !media {
                        continue;
                    }
                    for col in ["item", "firing", "fired"] {
                        let Some(path) = model_path(c, r, row, &[col]) else {
                            continue;
                        };
                        let a = match (col, ph) {
                            ("item", "bonus") if matches!(name.as_str(), "ufo" | "areaUfo") => {
                                Attach::Lucci
                            }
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
                        self.media.add_model(&name, ph, a, path);
                    }
                }
            }
            if media {
                if matches!(root, "waterFly" | "infectedWaterFly" | "snowWaterFly") {
                    let path = format!("item/{root}/alert.1s");
                    if c.find_exact(&path).ok().flatten().is_some() {
                        self.media.add_model(&name, "use", Attach::Alert, path);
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
                        self.media
                            .add_model(&name, "hit", Attach::Screen, path.clone());
                        if d.life("small") != 0 {
                            self.media.add_model(&name, "small", Attach::Screen, path);
                        }
                    }
                }
                // Some attack rows specify a defense duration but no asset.
                // Use the pack's own shield contact effect on the protected car.
                if let Some(path) = guard.as_ref() {
                    for stage in ["guard", "special"] {
                        if !self
                            .media
                            .visuals
                            .values()
                            .any(|v| v.name == name && v.phase == stage)
                        {
                            self.media
                                .add_model(&name, stage, Attach::Target, path.clone());
                        }
                    }
                }
            }
            #[cfg(feature = "desktop")]
            if name == "waterBomb" && !self.media.water_textures.is_empty() {
                self.media.add_water_variants();
            }
            d.use_ms = d.life("use");
            d.affect_ms = d.life("hit");
            d.small_ms = d.duration.get("small").copied();
            let item = Item::parse(&name).ok_or_else(|| format!("unknown item: {name}"))?;
            d.validate(item)?;
            self.rules.defs.insert(name, d);
        }
        Ok(())
    }
}
impl ItemMedia {
    #[cfg(feature = "desktop")]
    fn add_water_variants(&mut self) {
        // The thrown balloon and the deployed dome follow the caster.
        // A trapped driver's attachment has separate ownership rules.
        for key in ["waterBomb", "waterBomb-set"] {
            let Some(visual) = self.visuals.get_mut(key) else {
                continue;
            };
            visual.repaint = Some(false);
            let mut red = visual.clone();
            red.repaint = Some(true);
            let variant = format!("{key}:red");
            self.models
                .insert(variant.clone(), self.models[key].clone());
            self.visuals.insert(variant, red);
        }
    }
    #[cfg(feature = "desktop")]
    pub(crate) fn red_water(&self, key: &str) -> bool {
        self.visuals
            .get(key)
            .is_some_and(|v| v.repaint == Some(true))
    }
    #[cfg(feature = "desktop")]
    pub(crate) fn set_water_teams(&mut self, teams: Option<&[u8]>) {
        self.repaint_owners = 0;
        if let Some(ids) = teams.filter(|ids| {
            ids.contains(&1) && ids.contains(&2) && ids.iter().all(|id| matches!(id, 1 | 2))
        }) {
            for (i, &id) in ids.iter().enumerate().take(8) {
                if id == 1 {
                    self.repaint_owners |= 1 << i;
                }
            }
        }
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
                    && v.repaint.is_none_or(|red|red==(self.repaint_owners & (1<<row.owner)!=0))
                    && row.at <= now
                    && row.until > now
                    // The one-second coin animation belongs to this cast's
                    // original impact, even on repeated or late snapshots.
                    && (v.attach != Attach::Lucci
                        || (!self.spectator && row.target == self.focus && now - row.at < 1000))
                    && (!matches!(v.attach, Attach::Screen | Attach::Alert)
                        || row.target == self.focus)
                    && (v.attach != Attach::Alert || row.until - now <= 1000)
            })
            .nth(index)?;
        let target = || row.ground.unwrap_or(self.poses[row.target]);
        let mut parent = match v.attach {
            Attach::Target | Attach::Screen | Attach::Alert | Attach::Lucci => target(),
            Attach::Owner => self.poses[row.owner],
            Attach::Projectile => row.flight.unwrap_or(self.poses[row.owner]),
            // An impact anchor belongs to the target, not to a settled trap.
            Attach::Ground if row.item.cloud() || matches!(row.phase.as_str(), "use" | "set") => {
                row.ground.unwrap_or_else(|| matrix(row.from))
            }
            Attach::Ground => matrix(row.from),
            Attach::Beam => magnet_pose(self.poses[row.owner], target()),
        };
        // Only the local driver's super magnet impact uses a smaller model.
        // Scale the basis in place, leaving the attachment position unchanged.
        if row.item == Item::SuperMagnet
            && row.phase == "hit"
            && !self.spectator
            && row.target == self.focus
        {
            for axis in &mut parent[..12] {
                *axis *= f64::from(0.65_f32);
            }
        }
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
            let Some(item) = c.item else { continue };
            // These cues each represent a distinct event. In particular a bomb
            // emits one blast per payload, independent of how many karts it hits.
            // Only merge duplicate roles within that event.
            let independent = match c.phase.as_str() {
                "use" => c.cast.is_some(),
                "countdown" => matches!(item, Item::WaterbombFly | Item::LockdownRocket),
                "set" => {
                    item.bomb()
                        || item.timer()
                        || matches!(item, Item::WaterbombFly | Item::LockdownRocket)
                }
                "sub" | "guard" | "empShield" | "empIgnore" => item == Item::LockdownRocket,
                _ => false,
            };
            let mut event = Vec::new();
            audio::emit(
                &self.sounds,
                if independent {
                    &mut event
                } else {
                    &mut self.cues
                },
                item.name(),
                &c.phase,
                owner,
                target,
            );
            self.cues.extend(event);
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

/// P3563 AE39DE normalizes owner minus target before AE3A36 writes column 1.
/// The mesh has its own authored length. Near vertical, retain the kart basis.
#[cfg(any(feature = "desktop", test))]
fn magnet_pose(mut owner: Mat4, target: Mat4) -> Mat4 {
    let delta: [f64; 3] = std::array::from_fn(|a| owner[12 + a] - target[12 + a]);
    let horizontal = delta[0].hypot(delta[1]);
    let distance = horizontal.hypot(delta[2]);
    if distance > 1e-6 && delta[2].abs() <= 0.9 * distance {
        owner[..3].copy_from_slice(&[delta[1] / horizontal, -delta[0] / horizontal, 0.]);
        owner[4..7].copy_from_slice(&delta.map(|v| v / distance));
        owner[8..11].copy_from_slice(&[0., 0., 1.]);
    }
    owner
}

#[test]
fn magnet_beam_keeps_authored_length_when_target_moves_away() {
    let mut owner = identity_mat4();
    owner[12..15].copy_from_slice(&[1., 2., 3.]);
    let mut target = owner;
    assert_eq!(magnet_pose(owner, owner), owner);
    target[14] += 20.;
    assert_eq!(magnet_pose(owner, target), owner);
    for distance in [1., 15.65, 200.] {
        target[12..15].copy_from_slice(&[1. + 3. * distance, 2., 3. + 4. * distance]);
        let beam = magnet_pose(owner, target);
        assert_eq!(&beam[12..], &owner[12..]);
        assert_eq!(&beam[8..11], &[0., 0., 1.]);
        assert_eq!(&beam[..3], &[0., 1., 0.]);
        assert!((beam[4] + 0.6).abs() < 1e-6 && (beam[6] + 0.8).abs() < 1e-6);
    }
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn water_repaint_follows_caster_across_overlapping_throws() -> Result<(), String> {
    let dir = std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let mut c = Client::open_with_region(&dir, Region::Cn)?;
    for teams in [false, true] {
        let mut m = RaceItems::field_for_kart(
            &mut c,
            "desert_I01",
            1555,
            2,
            &[[0.; 3]],
            teams,
            Purpose::Display,
        )?
        .media;
        assert_eq!(m.models.contains_key("waterBomb:red"), teams);
        assert!(!m.models.contains_key("waterBomb-hit:red"));
        if !teams {
            continue;
        }
        assert_eq!(m.water_textures.len(), 10);
        assert!(m.water_textures.contains("w-boom"));
        // The normal trapped bubble and escape shield share no textures
        // with the repaint list. Verify against the actual scene bindings.
        for key in [
            "waterBomb",
            "waterBomb-set",
            "waterBomb-hit",
            "waterBomb-escape",
            "waterBomb-escape:1",
        ] {
            let file = c.find_exact(&m.models[key])?.ok_or("missing water model")?;
            let raw = openkart_race_engine::resources::ResourceAsset::new("track", &file.bytes)
                .and_then(|asset| asset.scene_requirements())
                .map_err(|e| e.to_string())?;
            let scene: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            let names: Vec<_> = scene["textures"]
                .as_array()
                .ok_or("missing textures")?
                .iter()
                .filter_map(|t| t["name"].as_str())
                .collect();
            assert!(!names.is_empty(), "{key}");
            assert_eq!(
                names.iter().any(|n| m.water_textures.contains(*n)),
                matches!(key, "waterBomb" | "waterBomb-set"),
                "{key}"
            );
        }
        for (key, phase) in [("waterBomb", "use"), ("waterBomb-set", "set")] {
            m.view.active = (0..2)
                .map(|owner| game::Visible {
                    cast: 10 + owner as u64,
                    owner,
                    target: 1 - owner,
                    item: Item::WaterBomb,
                    phase: phase.into(),
                    at: 100 + owner as u32,
                    until: 1100,
                    flight: None,
                    ground: None,
                    from: [0.; 3],
                })
                .collect();
            let red = format!("{key}:red");
            for (ids, first) in [([1, 2], 100), ([2, 1], 101)] {
                m.set_water_teams(Some(&ids));
                for focus in [0, 1] {
                    m.focus = focus;
                    assert_eq!(m.placement(&red, 0, 200).unwrap().1, Some(first));
                    assert_eq!(m.placement(key, 0, 200).unwrap().1, Some(201 - first));
                    assert!(m.placement(&red, 1, 200).is_none());
                    assert!(m.placement(key, 1, 200).is_none());
                }
            }
            for ids in [None, Some(&[1, 2, 3][..]), Some(&[1, 3][..])] {
                m.set_water_teams(ids);
                assert!(m.placement(&red, 0, 200).is_none());
                assert!(m.placement(key, 1, 200).is_some());
            }
        }
    }
    Ok(())
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn super_magnet_scales_only_the_local_impact() -> Result<(), String> {
    let dir = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut c = Client::open_with_region(dir.as_ref(), Region::Cn)?;
    let mut m = RaceItems::field_for_grid(
        &mut c,
        "village_R01",
        vec![799, 1432],
        &[[0.; 3]],
        false,
        Purpose::Display,
    )?
    .media;
    let pose = matrix([11., 3., 7.]);
    m.poses = vec![identity_mat4(), pose];
    for phase in ["set", "hit", "disappear"] {
        let key = format!("superMagnet-{phase}");
        assert!(c.find_exact(&m.models[&key])?.is_some());
        m.view.active = vec![game::Visible {
            cast: 1,
            owner: 0,
            target: 1,
            item: Item::SuperMagnet,
            phase: phase.into(),
            at: 100,
            until: 1100,
            flight: None,
            ground: None,
            from: [0.; 3],
        }];
        for (focus, spectator) in [(0, false), (1, false), (1, true), (1, false)] {
            m.focus = focus;
            m.spectator = spectator;
            let scale = if phase == "hit" && focus == 1 && !spectator {
                0.65_f32 as f64
            } else {
                1.
            };
            let (placed, start) = m.placement(&key, 0, 500).unwrap();
            assert_eq!(start, Some(100));
            assert_eq!(&placed[12..15], &[11., 3., 7.]);
            assert_eq!([placed[0], -placed[6], placed[9]], [scale; 3]);
        }
    }
    Ok(())
}
