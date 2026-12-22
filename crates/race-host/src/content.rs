//! Static content joins the legacy path at the numerical upload boundary.
use super::*;
use host::{
    bootstrap::{upload_collision, upload_driver, upload_route},
    engine::call_sim,
    RaceEngine,
};
use openkart_content::{Collection, RaceIdentity, RaceInputs};
use serde_json::json;

pub(super) struct StaticRace {
    pub(super) inputs: RaceInputs,
    #[cfg(feature = "desktop")]
    pub(super) scene: Option<openkart_content::SceneData>,
    road: [f64; 12],
    pub(super) identity: RaceIdentity,
}

impl PreparedRace {
    /// Verified leaf pins and compiled identity frozen at selection time.
    pub fn content_identity(&self) -> Option<(&[openkart_content::Dependency], RaceIdentity)> {
        let race = self.0.content()?;
        Some((&race.inputs.package_pins, race.identity))
    }

    pub fn load_content(
        root: &Path,
        track: &str,
        kart: &str,
        character: &str,
        laps: Option<u32>,
    ) -> Result<Self, String> {
        Ok(Self(
            Race::load_content(root, track, kart, character, laps)?,
            Default::default(),
        ))
    }
}

impl Race {
    /// Load CPU presentation from the same collection passed to prepare_content.
    /// Headless sessions never call this method.
    pub fn content_scene(
        &self,
        collection: &Collection,
    ) -> Result<openkart_content::SceneData, String> {
        let race = self.content().ok_or("Expected a content race")?;
        collection
            .presentation(&race.inputs)
            .map_err(|e| e.to_string())
    }

    /// Verified leaf pins and compiled identity frozen at selection time.
    pub fn content_identity(&self) -> Option<(&[openkart_content::Dependency], RaceIdentity)> {
        let race = self.content()?;
        Some((&race.inputs.package_pins, race.identity))
    }

    pub fn load_content(
        root: &Path,
        track: &str,
        kart: &str,
        character: &str,
        laps: Option<u32>,
    ) -> Result<Self, String> {
        let collection = Collection::open(root).map_err(|e| e.to_string())?;
        Self::prepare_content(&collection, Some(track), Some(kart), Some(character), laps)
    }

    /// Resolve CLI defaults in the same snapshot used for the numerical inputs.
    pub fn prepare_content(
        collection: &Collection,
        track: Option<&str>,
        kart: Option<&str>,
        character: Option<&str>,
        laps: Option<u32>,
    ) -> Result<Self, String> {
        let inputs = collection
            .prepare(track, kart, character, laps)
            .map_err(|e| e.to_string())?;
        let row = openkart_resources::road::run(
            "encodeRoad",
            &json!({"surface":"","movable":false,"rail":null,"auxiliary":{"x":0.,"y":0.,"z":0.}}),
        )?;
        let mut road = [0.; 12];
        for (dst, word) in road.iter_mut().zip(
            row.as_array()
                .filter(|r| r.len() == 12)
                .ok_or("Invalid ordinary road")?,
        ) {
            *dst = word.as_f64().ok_or("Invalid ordinary road word")?;
        }
        const { assert!(openkart_content::RaceInputs::TICK_MS == crate::TICK_MS) };
        let identity = inputs
            .identity(&road, openkart_race_engine::GRID_COUNTDOWN_MS)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            ids: inputs.ids.clone(),
            laps: inputs.laps,
            source: RaceSource::Content(Box::new(StaticRace {
                inputs,
                #[cfg(feature = "desktop")]
                scene: None,
                road,
                identity,
            })),
            speed: SpeedGrade::Standard,
            era: SpeedGrade::Standard.driving_era(Era::Auto),
            mode: RaceMode::TimeAttack,
            ghost: GhostStatus {
                mode: "off".into(),
                status: "off".into(),
                track: None,
                best_time_ms: None,
                samples: None,
            },
            refresh_best: false,
            previous_best_ms: None,
            current_best_ms: None,
            current_best_metadata: None,
            export_path: None,
            export_status: None,
            new_record: false,
            record_notice: None,
            eligible_by_rules: false,
            recording_allowed: false,
            ghost_playback: None,
            equipment: None,
            story: None,
            ranks: None,
            origin: Default::default(),
            share_command: None,
            p872_stock: None,
            p872_baseline: false,
            cosmetics: Default::default(),
            loadout: ItemLoadout {
                rider: Default::default(),
                kart_item_id: None,
                goggle: None,
                head_band: None,
                balloon: None,
            },
            #[cfg(feature = "capture-fixtures")]
            fixture: false,
            #[cfg(feature = "desktop")]
            local_drivers: vec![],
            #[cfg(feature = "desktop")]
            feed: None,
        })
    }

    /// Bind presentation while the caller still owns the preparation snapshot.
    #[cfg(feature = "desktop")]
    pub fn with_content_scene(mut self, collection: &Collection) -> Result<Self, String> {
        let scene = self.content_scene(collection)?;
        let RaceSource::Content(c) = &mut self.source else {
            return Err("Expected content race".into());
        };
        scene
            .check_generation(&c.inputs)
            .map_err(|e| e.to_string())?;
        c.scene = Some(scene);
        Ok(self)
    }

    pub fn check_content(&self) -> Result<(&[String; 3], u32), String> {
        let c = self.content().ok_or("Expected content race")?;
        c.inputs
            .course
            .grid(&c.inputs.vehicle, &[0])
            .map_err(|e| e.to_string())?;
        Ok((&self.ids, self.laps))
    }
}

impl StaticRace {
    pub(super) fn lines(&self) -> Vec<Vec<[f64; 3]>> {
        let c = &self.inputs.course;
        c.sections
            .iter()
            .map(|row| {
                let start = row[1] as usize;
                c.frames[start..start + row[2] as usize]
                    .iter()
                    .map(|v| [v[0], v[1], v[2]])
                    .collect()
            })
            .collect()
    }

    pub(super) fn start(
        &self,
        slot: u8,
        extra: &mut [(u8, [f64; 3])],
    ) -> Result<HeadlessSession, String> {
        self.start_on(HeadlessRaceHost::new(), slot, extra)
    }

    pub(super) fn start_on<E: RaceEngine>(
        &self,
        mut host: E,
        slot: u8,
        extra: &mut [(u8, [f64; 3])],
    ) -> Result<NativeSession<E>, String> {
        let slots = std::iter::once(slot)
            .chain(extra.iter().map(|x| x.0))
            .collect::<Vec<_>>();
        let positions = self
            .inputs
            .course
            .grid(&self.inputs.vehicle, &slots)
            .map_err(|e| e.to_string())?;

        let session = host.simulation_begin().map_err(|e| e.to_string())?;
        let race = match self.upload(&mut host, session, positions[0]) {
            Ok(race) => race,
            Err(e) => {
                let _ = host.simulation_end(session);
                return Err(e);
            }
        };
        let mut native = NativeSession::new(
            host,
            session,
            race,
            self.inputs.laps,
            positions[0],
            0,
            0,
            false,
            vec![],
        );
        if let Err(e) = native.begin() {
            let _ = native.try_end();
            return Err(e);
        }
        for ((_, p), pos) in extra.iter_mut().zip(&positions[1..]) {
            *p = *pos;
        }
        Ok(native)
    }

    fn upload(
        &self,
        engine: &mut impl RaceEngine,
        session: u32,
        position: [f64; 3],
    ) -> Result<u32, String> {
        let c = &self.inputs.course;
        let v = &self.inputs.vehicle;
        let n = c.triangles.len();
        upload_collision(
            engine,
            session,
            n,
            n,
            1,
            0,
            c.triangles.as_flattened(),
            c.descriptors.as_flattened(),
            &self.road,
        )?;
        upload_route(
            engine,
            session,
            c.sections.len(),
            c.gates.len(),
            0,
            0,
            c.sections.as_flattened(),
            c.frames.as_flattened(),
            c.gates.as_flattened(),
            c.edges.as_flattened(),
        )?;
        let mut route = [0.; 128];
        route[120..125].copy_from_slice(&c.route);
        engine
            .simulation_write(session, 3, 5, 0, 0, &route)
            .map_err(|e| e.to_string())?;
        call_sim(engine, session, "track_prepare_prefixes", &[])?;
        // Query 5 invokes the shared projection and seeds all nine actor words.
        // Roster attachment invokes the same seed_actor for each extra position.
        engine
            .simulation_write(session, 3, 5, 0, 1, &position)
            .map_err(|e| e.to_string())?;
        call_sim(engine, session, "track_query", &[5., 0.])?;
        let mut values = v.values;
        values[..3].copy_from_slice(&position);
        values[9..18].copy_from_slice(&c.basis);
        let restore_opposite = v.profile == openkart_content::DrivingProfile::Standard2;
        let race = upload_driver(
            engine,
            session,
            &values,
            &v.flags,
            &[],
            true,
            restore_opposite,
            true,
        )?;
        engine
            .race_native_configure(session, race, &v.packet)
            .map_err(|e| e.to_string())?;
        let capabilities =
            json!({"surfaces":[""],"movingRoadId":null,"railCaptureDistance":null,"events":[]});
        engine
            .race_capabilities_configure(session, race, &capabilities.to_string())
            .map_err(|e| e.to_string())?;
        let frame = json!({"slotCount":v.slots,"bodyScale":1.,"auxiliaryDirection":{"x":0.,"y":1.,"z":0.},"surfaces":vec!["";c.sections.len()]});
        engine
            .race_frame_configure(session, race, &frame.to_string())
            .map_err(|e| e.to_string())?;
        Ok(race)
    }
}
