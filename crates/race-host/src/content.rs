//! Static content joins the legacy path at the numerical upload boundary.
use super::*;
use host::{
    bootstrap::{
        configure_native_race, upload_collision, upload_driver, upload_route, RoadKey,
        TrackCapabilities,
    },
    engine::call_sim,
    RaceEngine,
};
use openkart_content::{Collection, RaceIdentity, RaceInputs};

pub(super) struct StaticRace {
    pub(super) inputs: RaceInputs,
    #[cfg(feature = "desktop")]
    pub(super) scene: Option<openkart_content::SceneData>,
    #[cfg(feature = "desktop")]
    pub(super) ghost_character: Option<(String, openkart_content::ModelData)>,
    #[cfg(feature = "desktop")]
    pub(super) peers: Vec<openkart_content::SceneData>,
    #[cfg(feature = "desktop")]
    pub(super) projected_grid: Option<Vec<[f64; 3]>>,
    road: [f64; 12],
    pub(super) identity: RaceIdentity,
}

impl StaticRace {
    /// Peer rows omit the focus car. Reconstruct starting order before
    /// checking slot availability and clearance for each actual footprint.
    pub(crate) fn grid_positions(
        &self,
        slots: &[u8],
        focus: usize,
        peers: &[openkart_content::VehicleData],
    ) -> Result<Vec<[f64; 3]>, String> {
        if focus > peers.len() || peers.len() + 1 != slots.len() {
            return Err("Incomplete grid vehicles".into());
        }
        let mut rows = peers.iter().collect::<Vec<_>>();
        rows.insert(focus, &self.inputs.vehicle);
        self.inputs
            .course
            .grid_for(slots, &rows)
            .map_err(|e| e.to_string())
    }
}

fn layout(identity: &RaceIdentity) -> String {
    format!(
        "static-{}-{}",
        openkart_content::storage::hex(&identity.resources),
        openkart_content::storage::hex(&identity.room_rules)
    )
}

fn invalid_selection(message: String) -> openkart_content::Error {
    openkart_content::Error {
        code: "invalid_selection",
        field: "--input".into(),
        message,
    }
}

fn compile(
    collection: &Collection,
    track: Option<&str>,
    kart: Option<&str>,
    character: Option<&str>,
    laps: Option<u32>,
    options: &mut RaceOptions,
) -> Result<(RaceInputs, [f64; 12], RaceIdentity), openkart_content::Error> {
    options.era = options.speed.driving_era(options.era);
    if options.speed != SpeedGrade::Standard
        || options.era != SpeedGrade::Standard.driving_era(Era::Auto)
    {
        let field = if options.speed != SpeedGrade::Standard {
            "speed"
        } else {
            "era"
        };
        return Err(openkart_content::Error{
            code:"missing_capability",field:field.into(),
            message:"Missing vehicle parameters for requested speed or driving era (available: standard, modern)".into(),
        });
    }
    let mut inputs = collection.prepare(track, kart, character, laps)?;
    options.laps = inputs.laps;
    if let Some(value) = options.mode.equipment_mode().drift_max_gauge_override() {
        inputs.vehicle.values[292] = value;
    }
    let road = RoadKey::default().encode().map_err(invalid_selection)?;
    const { assert!(openkart_content::RaceInputs::TICK_MS == crate::TICK_MS) };
    let identity = inputs.identity(&road, openkart_race_engine::GRID_COUNTDOWN_MS)?;

    Ok((inputs, road, identity))
}

#[cfg(feature = "desktop")]
pub(crate) fn replay_inputs(
    collection: &Collection,
    path: &Path,
    replay: &host::ghost::GhostPlayback,
) -> Result<RaceInputs, String> {
    // Read-only chase still requires one verified driver and matching rules.
    // Only the viewer may suggest a marker-only alternative to the user.
    let chase_error = |reason: String| {
        format!(
            "{reason}. Chase requires one qualified driver and matching physics. \
             Use --view overview for a track marker"
        )
    };
    let ([track, kart, character], mut options) =
        replay.qualified_selection().map_err(chase_error)?;
    ensure_supported_runtime_mode(options.mode).map_err(chase_error)?;
    let (inputs, _, identity) = compile(
        collection,
        Some(&track),
        Some(&kart),
        Some(&character),
        Some(options.laps),
        &mut options,
    )
    .map_err(|e| chase_error(e.to_string()))?;
    host::ghost::CompetitionIdentity::new(
        &layout(&identity),
        &track,
        options.speed,
        options.laps,
        options.mode,
    )
    .with_driving_rules(options.era)
    .admit(path, replay, false)
    .map_err(chase_error)?;
    Ok(inputs)
}

impl PreparedRace {
    /// Resolve presentation only for a desktop peer, using the same snapshot as its physics.
    pub fn load_static_driver(
        root: &Path,
        track: &str,
        kart: &str,
        character: &str,
        display: bool,
    ) -> Result<Self, String> {
        let collection = Collection::open(root).map_err(|e| e.to_string())?;
        Self::static_driver(
            &collection,
            track,
            kart,
            character,
            display,
            RaceMode::TimeAttack,
        )
    }

    /// Keep all selections in one admission pass on the same catalog.
    pub fn static_driver(
        collection: &Collection,
        track: &str,
        kart: &str,
        character: &str,
        display: bool,
        mode: RaceMode,
    ) -> Result<Self, String> {
        let race = Race::prepare_static(
            collection,
            Some(track),
            Some(kart),
            Some(character),
            None,
            RaceOptions {
                mode,
                ..RaceOptions::new(1)
            },
            Records::Disabled,
        )?;
        #[cfg(feature = "desktop")]
        let race = if display {
            race.with_content_scene(collection)?
        } else {
            race
        };
        #[cfg(not(feature = "desktop"))]
        if display {
            return Err("Desktop scene support required".into());
        }
        Ok(Self(race, Default::default()))
    }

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
        Self::prepare_static(
            collection,
            track,
            kart,
            character,
            laps,
            RaceOptions::new(1),
            Records::Disabled,
        )
    }

    /// A missing lap override uses the selected course default.
    pub fn prepare_static(
        collection: &Collection,
        track: Option<&str>,
        kart: Option<&str>,
        character: Option<&str>,
        laps: Option<u32>,
        options: RaceOptions,
        records: Records,
    ) -> Result<Self, String> {
        Self::prepare_static_checked(collection, track, kart, character, laps, options, records)
            .map_err(|e| e.to_string())
    }

    pub fn prepare_static_checked(
        collection: &Collection,
        track: Option<&str>,
        kart: Option<&str>,
        character: Option<&str>,
        laps: Option<u32>,
        mut options: RaceOptions,
        records: Records,
    ) -> Result<Self, openkart_content::Error> {
        options
            .validate_selection(&records)
            .map_err(invalid_selection)?;
        let (inputs, road, identity) =
            compile(collection, track, kart, character, laps, &mut options)?;
        let race = Self::assemble(RaceBuild {
            explicit_playback: options.explicit_playback().map_err(invalid_selection)?,
            ids: inputs.ids.clone(),
            layout: layout(&identity),
            record_metadata: host::ghost::RecordMetadata {
                kart: inputs.ids[1].clone(),
                character: inputs.ids[2].clone(),
                ..Default::default()
            },
            options,
            records,
            training: false,
            external_route: false,
            legacy_stock: None,
            p872_baseline: false,
            equipment: None,
            cosmetics: Default::default(),
            loadout: Default::default(),
            source: RaceSource::Content(Box::new(StaticRace {
                inputs,
                #[cfg(feature = "desktop")]
                scene: None,
                #[cfg(feature = "desktop")]
                ghost_character: None,
                #[cfg(feature = "desktop")]
                peers: Vec::new(),
                #[cfg(feature = "desktop")]
                projected_grid: None,
                road,
                identity,
            })),
        })
        .map_err(invalid_selection)?;
        if let Some(replay) = &race.ghost_playback {
            let ([_, _, character], _) = replay.qualified_selection().map_err(invalid_selection)?;
            if !collection.catalog().characters.contains_key(&character) {
                return Err(invalid_selection(
                    "Missing recorded character in the local catalog".into(),
                ));
            }
        }
        Ok(race)
    }

    /// Bind presentation while the caller still owns the preparation snapshot.
    #[cfg(feature = "desktop")]
    pub fn with_content_scene(self, collection: &Collection) -> Result<Self, String> {
        self.bind_scene(collection).map_err(|e| e.to_string())
    }

    #[cfg(feature = "desktop")]
    pub fn bind_scene(mut self, collection: &Collection) -> Result<Self, openkart_content::Error> {
        let RaceSource::Content(c) = &mut self.source else {
            return Err(openkart_content::Error {
                code: "invalid_selection",
                field: "--content".into(),
                message: "Expected content race".into(),
            });
        };
        let scene = collection.presentation(&c.inputs)?;
        scene.check_generation(&c.inputs)?;
        if let Some(replay) = &self.ghost_playback {
            let ([_, _, character], _) = replay.qualified_selection().map_err(invalid_selection)?;
            if character != c.inputs.ids[2] {
                let model = collection.model(openkart_content::Kind::Character, &character)?;
                c.ghost_character = Some((character, model));
            }
        }
        c.scene = Some(scene);
        Ok(self)
    }

    pub fn check_content(&self) -> Result<(&[String; 3], u32), String> {
        let c = self.content().ok_or("Expected content race")?;
        c.inputs
            .course
            .grid(&c.inputs.vehicle, &[self.start_slot()])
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

    pub(super) fn start_on<E: RaceEngine>(
        &self,
        mut host: E,
        lifecycle: &Race,
        slot: u8,
        extra: &mut [(u8, [f64; 3])],
    ) -> Result<NativeSession<E>, String> {
        let slots = std::iter::once(slot)
            .chain(extra.iter().map(|x| x.0))
            .collect::<Vec<_>>();
        let grid = || {
            self.inputs
                .course
                .grid(&self.inputs.vehicle, &slots)
                .map_err(|e| e.to_string())
        };
        #[cfg(feature = "desktop")]
        let positions = match &self.projected_grid {
            Some(positions) if positions.len() == slots.len() => positions.clone(),
            Some(_) => return Err("Mismatched projected grid".into()),
            None => grid()?,
        };
        #[cfg(not(feature = "desktop"))]
        let positions = grid()?;

        let session = host.simulation_begin().map_err(|e| e.to_string())?;
        let race = match self.upload(&mut host, session, positions[0], lifecycle) {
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
        lifecycle: &Race,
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
            lifecycle.previous_best_ms.as_slice(),
            true, // no authored introduction
            restore_opposite,
            !lifecycle.recording_allowed,
        )?;
        configure_native_race(
            engine,
            session,
            race,
            &v.packet,
            v.slots,
            TrackCapabilities {
                surfaces: &[String::new()],
                section_surfaces: &vec![String::new(); c.sections.len()],
                moving_road_id: None,
                rail_capture_distance: None,
                events: &[],
            },
        )?;
        Ok(race)
    }
}
