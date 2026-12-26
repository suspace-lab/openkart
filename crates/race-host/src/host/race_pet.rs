//! Desktop resource and countdown inputs for the shared resident pet rigs.
use super::{
    race_equipment::RacePetModel,
    textures::{pack_rgba_texture, TextureSampler},
};
use crate::assets::{table_attr, Client};
use openkart_race_engine::{
    resources::{ResourceAsset, ResourcePetAnimation},
    BevyRenderer, DriverPetModel, DriverPets, RuntimeError,
};
use openkart_resources::{
    image_codecs::decode_png,
    parameters::{RacePetClock, RacePetCommand, RacePetCountdown},
    textures::compose_character,
};
use std::collections::BTreeSet;

// Both lockdown variants switch the primary rider's follower on a
// balloon-reduced hit or the main pulse, never on a secondary shock.
pub(super) fn flying_hit(row: &openkart_rules::race_items::Visible, focus: usize) -> bool {
    use openkart_rules::race_items::Item::*;
    row.target == focus
        && match row.item {
            WaterBomb | PrisonBomb | WaterMine => row.phase == "hit",
            item if item.placed_mine() => row.phase == "hit",
            item if item.lockdown() || matches!(item, Rocket | GuideRocket | RandomRocket) => {
                matches!(row.phase.as_str(), "hit" | "small")
            }
            _ => false,
        }
}

fn flying_pet_switch(root: &serde_json::Value) -> Option<bool> {
    root["children"].as_array()?.iter().rev().find_map(|row| {
        (row["name"] == "content" && table_attr(row, "name") == Some("inGameFlyingPetVisible"))
            .then(|| matches!(table_attr(row, "enable"), Some("true" | "1")))
    })
}

fn visibility(enabled: Option<bool>, preference: Option<&str>) -> bool {
    enabled.unwrap_or(preference == Some("1"))
}

pub(super) fn flying_pet_visible(client: &mut Client<'_>) -> Result<bool, String> {
    Ok(visibility(
        pack_switch(client)?,
        std::env::var("OPENKART_SHOW_FLYING_PET").ok().as_deref(),
    ))
}

fn pack_switch(client: &mut Client<'_>) -> Result<Option<bool>, String> {
    // Later content entries replace earlier ones. Local preferences only fill a missing key.
    let directory = format!("zeta_/{}/content", client.pack_region());
    for stem in ["content", "config"] {
        let paths = ["bml", "xml"].map(|ext| format!("{directory}/{stem}.{ext}"));
        if let Some((path, bytes)) = client.find_first(&paths)? {
            let root = super::bootstrap::parse_pack_table_root(&path, &bytes)?;
            if let Some(enabled) = flying_pet_switch(&root) {
                return Ok(Some(enabled));
            }
        }
    }
    Ok(None)
}

fn find(
    client: &mut Client<'_>,
    pet: &RacePetModel,
    name: &str,
) -> Result<Option<Vec<u8>>, String> {
    for root in &pet.folders {
        if let Some(bytes) = client.find(&format!("{root}/{name}"))? {
            return Ok(Some(bytes));
        }
    }
    Ok(None)
}

fn required(client: &mut Client<'_>, pet: &RacePetModel, name: &str) -> Result<Vec<u8>, String> {
    find(client, pet, name)?.ok_or_else(|| format!("pet {} is missing {name}", pet.id))
}

fn texture(
    upload: &mut impl FnMut(&[u32], &[u8]) -> Result<u32, String>,
    client: &mut Client<'_>,
    pet: &RacePetModel,
    mask: Option<&str>,
    detail: &str,
) -> Result<Option<u32>, String> {
    let Some(bytes) = find(client, pet, detail)? else {
        return Ok(None);
    };
    let (width, height, mut pixels) = decode_png(&bytes)?;
    if let Some(mask) = mask {
        match find(client, pet, mask)? {
            Some(mask)
                if mask.get(24..26) == Some(&[8, 6]) && bytes.get(24..26) == Some(&[8, 6]) =>
            {
                let (w, h, base) = decode_png(&mask)?;
                if (w, h) == (width, height) {
                    pixels = compose_character(&base, &pixels, 0, 0)?;
                } else if detail != "1.png" {
                    return Ok(None);
                }
            }
            _ if detail != "1.png" => return Ok(None),
            _ => {}
        }
    }
    let sampler = TextureSampler {
        min_filter: 1003,
        mag_filter: 1003,
        ..TextureSampler::repeat_linear()
    };
    let layout = pack_rgba_texture([width, height], &pixels, sampler);
    upload(&layout, &pixels).map(Some)
}

fn textures(
    upload: &mut impl FnMut(&[u32], &[u8]) -> Result<u32, String>,
    client: &mut Client<'_>,
    pet: &RacePetModel,
    face_ids: impl IntoIterator<Item = u32>,
) -> Result<(u32, Vec<[u32; 2]>), String> {
    let body = texture(upload, client, pet, Some("0.png"), "1.png")?
        .ok_or_else(|| format!("pet {} is missing body texture", pet.id))?;
    let split_faces = find(client, pet, "f00_0.png")?.is_some();
    let mut faces = Vec::new();
    for id in face_ids {
        let mask = format!("f{id:02}_0.png");
        let detail = if split_faces {
            format!("f{id:02}_1.png")
        } else {
            format!("f{id:02}.png")
        };
        if let Some(tex) = texture(
            upload,
            client,
            pet,
            split_faces.then_some(mask.as_str()),
            &detail,
        )? {
            faces.push([id, tex]);
        }
    }
    Ok((body, faces))
}

pub(super) struct FlyingPetAssets {
    model: ResourceAsset,
    idle: ResourcePetAnimation,
    follower: ResourceAsset,
    flight: ResourcePetAnimation,
    body: u32,
    faces: Vec<[u32; 2]>,
}

impl FlyingPetAssets {
    pub fn load(
        renderer: &mut BevyRenderer,
        view: u32,
        client: &mut Client<'_>,
        pet: &RacePetModel,
    ) -> Result<Self, String> {
        Self::prepare(client, pet, &mut |layout, pixels| {
            renderer
                .map_texture(view, layout, pixels)
                .map_err(|error| error.to_string())
        })
    }

    pub(super) fn prepare(
        client: &mut Client<'_>,
        pet: &RacePetModel,
        upload: &mut impl FnMut(&[u32], &[u8]) -> Result<u32, String>,
    ) -> Result<Self, String> {
        let model = ResourceAsset::new("model", &required(client, pet, "model.1s")?)
            .map_err(|err| err.to_string())?;
        let follower = ResourceAsset::new("model", &required(client, pet, "model2.1s")?)
            .map_err(|err| err.to_string())?;
        let mut faces = BTreeSet::new();
        let mut animation = |path| {
            let sequence = ResourceAsset::new("petSequence", &required(client, pet, path)?)
                .map_err(|err| err.to_string())?;
            faces.extend(sequence.pet_faces().map_err(|err| err.to_string())?);
            ResourcePetAnimation::new(sequence.handle()).map_err(|err| err.to_string())
        };
        let idle = animation("unequipped/f00.1s")?;
        let flight = animation("equipped/f40.1s")?;
        let (body, faces) = textures(upload, client, pet, faces)?;
        Ok(Self {
            model,
            idle,
            follower,
            flight,
            body,
            faces,
        })
    }

    pub fn models(&self) -> [DriverPetModel<'_>; 2] {
        let part = |model, animation| DriverPetModel {
            model,
            animation,
            body_texture: self.body,
            faces: &self.faces,
        };
        [
            part(&self.model, self.idle.handle()),
            part(&self.follower, self.flight.handle()),
        ]
    }
}

pub(super) struct OrdinaryPetAssets {
    pub presentation: OrdinaryPet,
    ground: ResourceAsset,
    head: ResourceAsset,
    head_animation: ResourcePetAnimation,
    body: u32,
    faces: Vec<[u32; 2]>,
}

impl OrdinaryPetAssets {
    pub fn load(
        renderer: &mut BevyRenderer,
        view: u32,
        client: &mut Client<'_>,
        pet: &RacePetModel,
    ) -> Result<Self, String> {
        Self::prepare(client, pet, &mut |layout, pixels| {
            renderer
                .map_texture(view, layout, pixels)
                .map_err(|error| error.to_string())
        })
    }

    pub(super) fn prepare(
        client: &mut Client<'_>,
        pet: &RacePetModel,
        upload: &mut impl FnMut(&[u32], &[u8]) -> Result<u32, String>,
    ) -> Result<Self, String> {
        let ground = ResourceAsset::new("model", &required(client, pet, "model.1s")?)
            .map_err(|err| err.to_string())?;
        let head = ResourceAsset::new("model", &required(client, pet, "model2.1s")?)
            .map_err(|err| err.to_string())?;
        let mut face_ids = BTreeSet::new();
        let mut animation = |directory: &str,
                             motions: &[u32],
                             required_motions: &[u32]|
         -> Result<ResourcePetAnimation, String> {
            let path = |motion| format!("{directory}/f{motion:02}.1s");
            let sequence =
                ResourceAsset::new("petSequence", &required(client, pet, &path(motions[0]))?)
                    .map_err(|err| err.to_string())?;
            let owner =
                ResourcePetAnimation::new(sequence.handle()).map_err(|err| err.to_string())?;
            for &motion in motions {
                let other;
                let sequence = if motion == motions[0] {
                    &sequence
                } else if let Some(bytes) = find(client, pet, &path(motion))? {
                    other =
                        ResourceAsset::new("petSequence", &bytes).map_err(|err| err.to_string())?;
                    &other
                } else if required_motions.contains(&motion) {
                    return Err(format!("pet {} is missing {}", pet.id, path(motion)));
                } else {
                    continue;
                };
                face_ids.extend(sequence.pet_faces().map_err(|err| err.to_string())?);
                owner
                    .register_motion(motion, sequence.handle())
                    .map_err(|err| err.to_string())?;
            }
            Ok(owner)
        };
        let ground_animation = animation(
            "unequipped",
            &[0, 10, 1, 11, 21, 20, 8, 6, 5, 7, 12, 13, 30],
            &[30],
        )?;
        let head_animation = animation(
            "equipped",
            &[40, 41, 42, 45, 46, 47, 48, 49, 50, 51, 52, 53],
            &[],
        )?;
        let (body, faces) = textures(upload, client, pet, face_ids)?;
        ground_animation
            .race_begin(1, u32::from(pet.id))
            .map_err(|err| err.to_string())?;
        Ok(Self {
            presentation: OrdinaryPet {
                ground_animation,
                peers: Vec::new(),
                id: pet.id,
                countdown: RacePetCountdown::default(),
            },
            ground,
            head,
            head_animation,
            body,
            faces,
        })
    }

    pub fn models(&self) -> DriverPets<'_> {
        let model = |model, animation| DriverPetModel {
            model,
            animation,
            body_texture: self.body,
            faces: &self.faces,
        };
        DriverPets {
            ground: model(&self.ground, self.presentation.ground_animation.handle()),
            head: model(&self.head, self.head_animation.handle()),
        }
    }
}

pub(super) struct OrdinaryPet {
    ground_animation: ResourcePetAnimation,
    peers: Vec<ResourcePetAnimation>,
    id: u16,
    countdown: RacePetCountdown,
}

impl OrdinaryPet {
    pub fn add_peer(&mut self, animation: ResourcePetAnimation) -> Result<(), RuntimeError> {
        animation.race_begin(1, u32::from(self.id))?;
        self.peers.push(animation);
        Ok(())
    }

    pub fn take_cues(&self) -> Result<Vec<u32>, RuntimeError> {
        let mut cues = self.ground_animation.race_cues()?;
        for peer in &self.peers {
            cues.extend(peer.race_cues()?);
        }
        Ok(cues)
    }

    pub fn prepare(&mut self, clock: RacePetClock) -> Result<(), RuntimeError> {
        for command in self.countdown.step(self.id, clock)? {
            // One countdown for the grid, independent rider motion and sockets.
            for animation in std::iter::once(&self.ground_animation).chain(&self.peers) {
                match command {
                    RacePetCommand::Begin { generation, seed } => {
                        animation.race_begin(generation, seed)?
                    }
                    RacePetCommand::Jump { generation, at } => {
                        animation.race_event(generation, 1, 1, at)?
                    }
                    RacePetCommand::Land { generation } => {
                        animation.race_event(generation, 2, 2, 0)?
                    }
                };
            }
        }
        Ok(())
    }
}

#[test]
fn flying_pet_visibility_requires_pack_enable_or_missing_key_opt_in() {
    for preference in [None, Some("0"), Some("1"), Some("true"), Some("")] {
        assert!(!visibility(Some(false), preference));
        assert!(visibility(Some(true), preference));
        assert_eq!(visibility(None, preference), preference == Some("1"));
    }
}

#[test]
fn flying_pet_switch_uses_last_enable_and_preserves_absence() {
    let switch = |rows: &str| {
        let xml =
            format!("<?xml version='1.0' encoding='UTF-16'?><contentList>{rows}</contentList>");
        flying_pet_switch(&crate::assets::read_pack_document(xml.as_bytes()).unwrap())
    };
    assert_eq!(
        switch("<content name='itemCatFlyingPet' enable='true'/>"),
        None
    );
    assert_eq!(
        switch("<content name='inGameFlyingPetVisible' enable='true'/>"),
        Some(true)
    );
    assert_eq!(
        switch("<content name='inGameFlyingPetVisible' enable='0'/><content name='inGameFlyingPetVisible' enable='1'/>"),
        Some(true)
    );
    assert_eq!(
        switch("<content name='inGameFlyingPetVisible' visible='true'/>"),
        Some(false)
    );
    assert_eq!(
        switch("<content name='inGameFlyingPetVisible' enable='true'/><content name='inGameFlyingPetVisible' enable='false'/>"),
        Some(false)
    );
}

#[test]
fn flying_hit_only_switches_the_affected_rider() {
    use openkart_rules::race_items::{Item::*, Visible};
    let mut row: Visible = serde_json::from_value(serde_json::json!({
        "cast":7,"item":"Rocket","phase":"hit","owner":1,"target":0,
        "at":100,"until":1600,"from":[0,0,0]
    }))
    .unwrap();
    for item in [
        Mine,
        DuckMine,
        EggMine,
        GoldEggMine,
        SpringMine,
        CogWheelMine,
        WaterMine,
    ] {
        row.item = item;
        for phase in [
            "use", "set", "explode", "eat", "eatBonus", "guard", "special", "escape", "hit",
        ] {
            row.phase = phase.into();
            assert_eq!(flying_hit(&row, 0), phase == "hit", "{item:?} {phase}");
            assert!(!flying_hit(&row, 1));
        }
    }
    for (item, phase, want) in [
        (Rocket, "use", false),
        (Rocket, "hit", true),
        (Rocket, "small", true),
        (Rocket, "shield", false),
        (GuideRocket, "hit", true),
        (RandomRocket, "hit", true),
        (LockdownRocket, "small", true),
        (BlockRocket, "small", true),
        (LockdownRocket, "guard", false),
        (LockdownRocket, "empShield", false),
        (LockdownRocket, "empIgnore", false),
        (PrisonBomb, "hit", true),
        (WaterBomb, "set", false),
        (WaterBomb, "hit", true),
        (WaterBomb, "escape", false),
        (Shield, "hit", false),
    ] {
        row.item = item;
        row.phase = phase.into();
        assert_eq!(flying_hit(&row, 0), want, "{item:?} {phase}");
        assert!(!flying_hit(&row, 1));
        // Spectators follow slot zero. A hit on another seat must not
        // switch the follower even when the camera rider fired it.
        row.owner = 0;
        row.target = 1;
        assert!(!flying_hit(&row, 0));
        assert_eq!(flying_hit(&row, 1), want);
        row.owner = 1;
        row.target = 0;
    }
}

#[test]
fn lockdown_only_switches_the_primary_riders_flying_pet_during_the_hit() -> Result<(), String> {
    use openkart_rules::race_items::{
        test_fixtures::{field, fixed_destination, test_rules},
        Item, ItemState,
    };
    for item in [Item::LockdownRocket, Item::BlockRocket] {
        let rules = test_rules(item);
        let mut state = ItemState::new(3, 0, 42);
        state.cars[1].slot = Some(item);
        let mut cars = field();
        for (now, primary) in [
            (0, false),
            (1504, false),
            (2016, true),
            (3504, true),
            (3520, false),
        ] {
            cars[1].pressed = now == 0;
            state.tick(&rules, &cars, now, (now / 16).into(), 0, fixed_destination)?;
            let view = state.presentation();
            // The field and the longer secondary hit outlive the primary hit.
            if now >= 2016 {
                assert!(view
                    .active
                    .iter()
                    .any(|r| r.target == 2 && r.phase == "sub"));
            }
            let switched = [0, 1, 2].map(|slot| view.active.iter().any(|r| flying_hit(r, slot)));
            assert_eq!(switched, [primary, false, false], "{item:?} {now}");
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn missing_ordinary_pet_model_stops_before_upload() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_race(data.into(), crate::Region::Cn)?;
    let pet = RacePetModel {
        id: 87,
        folders: vec!["pet_/missingRoomPet".into()],
        sound_folder: None,
    };
    let result =
        OrdinaryPetAssets::prepare(&mut client, &pet, &mut |_, _| panic!("unexpected upload"));
    assert_eq!(result.err().as_deref(), Some("pet 87 is missing model.1s"));
    Ok(())
}
