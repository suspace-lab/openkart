//! Item pack assembly and presentation shared by races and missions.
//! Callers supply the draw pool and any mission-specific gear and targets.
#[cfg(any(feature = "desktop", test))]
use crate::assets::read_pack_document;
use crate::assets::{rows, table_attr as attr, Client};
#[cfg(test)]
use crate::item_tables::draw;
use crate::item_tables::{
    self,
    definition::{self, Profile},
    model_path, number, table, ItemTables, RiderTable, UnresolvedRewards,
};
#[cfg(test)]
use crate::{
    assets::{document, required, token},
    RacePack, Region,
};
use openkart_rules::item_presentation::{
    identity_mat4, place_world_matrix,
    projectile::{item_cube_anchor, mat4_set_position},
};
use openkart_rules::race_items::{Draws, Item, ItemRules, ItemView};
#[cfg(test)]
use openkart_rules::{
    item_presentation::{FlightKind, ItemFlightState},
    race_items::{self as game, slot_icon, Action, ItemState, Racer},
};
#[cfg(test)]
use serde_json::json;
use serde_json::Value;
#[cfg(test)]
use std::path::Path;

mod audio;
mod gear;
#[cfg(test)]
mod icons;
#[cfg(test)]
mod sweep;
mod visuals;
use visuals::Visual;

use std::collections::BTreeMap;
#[cfg(any(feature = "desktop", test))]
use std::collections::BTreeSet;

type Point = [f64; 3];
pub(crate) struct Cube {
    pub pos: Point,
    pub ready: u32,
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
    pub motion: crate::item_motion::MotionBank,
    pool: Vec<String>,
    unresolved_rewards: UnresolvedRewards,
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

fn sound(c: &mut Client<'_>, kind: &str, node: &Value) -> Option<String> {
    ["itemFx", "firedFx", "firingFx"]
        .iter()
        .find_map(|key| crate::host::map_items::sound(c, kind, attr(node, key)?).ok())
}

fn anchor([x, y, z]: Point, now: u32) -> [f64; 16] {
    place_world_matrix(item_cube_anchor([x, -z, y], now.into()))
}
pub(crate) fn matrix([x, y, z]: Point) -> [f64; 16] {
    let mut m = identity_mat4();
    mat4_set_position(&mut m, [x, -z, y]);
    m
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

impl ItemMedia {
    pub(crate) fn release(&mut self, slot: usize) {
        self.released[slot] += 1;
    }

    pub(crate) fn reset(&mut self) {
        for c in &mut self.cubes {
            c.ready = 0
        }

        self.balloon_state = [Some(0); 8];
        self.released = [0; 8];
        self.positions[0] = [0.; 3];
        self.targets.fill(true);
        self.last_sound = None;
        self.view = ItemView::default();
        self.cues.clear();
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
        let mut bank = Self::for_field(c, track, karts, teams, purpose)?;
        if boxes.is_empty() {
            let asset = c.read_track(track)?;
            bank.prepare(&openkart_resources::parse_track(&asset.bytes)?)?;
        } else {
            bank.place(boxes.to_vec());
        }
        Ok(bank)
    }

    fn for_field(
        c: &mut Client<'_>,
        track: &str,
        karts: Vec<u16>,
        teams: bool,
        purpose: Purpose,
    ) -> Result<Self, String> {
        let game_type = if teams { "ItemTeam" } else { "ItemIndi" };
        let opening_karts = (purpose != Purpose::Story).then_some(karts.as_slice());
        let tables = ItemTables::load(c, track, game_type, opening_karts)?;
        let pool = item_tables::field_pool(c, teams)?;
        let (mut bank, _) = Self::from_tables(c, track, karts, teams, purpose, tables, pool)?;
        bank.load_gear(c)?;
        Ok(bank)
    }

    pub(crate) fn from_tables(
        c: &mut Client<'_>,
        track: &str,
        karts: Vec<u16>,
        teams: bool,
        purpose: Purpose,
        tables: ItemTables,
        (pool, draws): (Vec<String>, Draws),
    ) -> Result<(Self, RiderTable), String> {
        let ItemTables {
            mode,
            siren_resistance,
            rocket_rules,
            bonuses,
            accessories,
            unresolved_rewards,
        } = tables;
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
        let (radius, cube_ms, eaten) = item_tables::cube_parameters(&cube)?;
        if purpose != Purpose::Grid {
            let theme = track.split('_').next().unwrap_or_default();
            let region = c.region().to_ascii_lowercase();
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
            for (i, state) in item_tables::balloon_states(&t).into_iter().enumerate() {
                if let Some(r) = state {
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
        let result = Self {
            purpose,
            pool,
            unresolved_rewards,
            motion: Default::default(),
            rules: ItemRules {
                mode,
                balloon: None,
                balloon_lives,
                siren_resistance,
                rocket_rules,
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
        Ok((result, accessories))
    }

    #[cfg(test)]
    pub(crate) fn pool(&self) -> &[String] {
        &self.pool
    }

    #[cfg(test)]
    pub(crate) fn load_all_gear(&mut self, c: &mut Client<'_>) -> Result<(), String> {
        self.pool.extend(draw::read(c, "team2")?.names().cloned());
        self.rules.karts = self.rules.bonuses.keys().copied().collect();
        self.load_gear(c)
    }

    pub(crate) fn load_gear(&mut self, c: &mut Client<'_>) -> Result<(), String> {
        #[cfg(feature = "desktop")]
        if let Some(&kart) = self
            .rules
            .karts
            .first()
            .filter(|_| self.purpose != Purpose::Grid)
        {
            self.media.animal_icon = gear::animal_icon(c, kart)?;
        }
        let needed = item_tables::reachable(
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

    pub(crate) fn load_items(
        &mut self,
        c: &mut Client<'_>,
        required: Vec<String>,
    ) -> Result<(), String> {
        let media = self.purpose != Purpose::Grid;
        let guard = media.then(|| visuals::guard_model(c)).flatten();
        for name in required {
            if self.rules.defs.contains_key(&name)
                || matches!(name.as_str(), "booster" | "animalBooster")
            {
                continue;
            }
            let docs = definition::sources(c, &name)?;
            let profiles: Vec<_> = docs
                .iter()
                .map(|(root, index, doc)| Profile::new(root, *index, doc))
                .collect();
            let def = definition::parse(&name, &profiles, c.is_p3563())?;
            if matches!(self.purpose, Purpose::Story | Purpose::Grid) {
                // The attached bomb supplies the reaction. A borrowed block contributes only its hit.
                let source = profiles
                    .iter()
                    .rfind(|p| p.root != "block")
                    .ok_or_else(|| format!("{name}: missing hit profile"))?;
                self.motion
                    .0
                    .insert(name.clone(), crate::item_motion::Reactions::load(c, source));
            }
            if media {
                for profile in &profiles {
                    audio::bind(c, &mut self.media.sounds, &name, profile);
                    self.media.bind_models(c, &name, profile, self.purpose);
                }
                self.media.finish_models(
                    c,
                    &name,
                    profiles[0].root,
                    def.life("small") != 0,
                    guard.as_deref(),
                );
            }
            self.rules.defs.insert(name, def);
        }
        Ok(())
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
