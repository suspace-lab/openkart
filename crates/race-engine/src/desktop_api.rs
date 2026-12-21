//! Minimal native-host entry points over the shared `BevyRenderer` and
//! CPU `World` subsystems. No ad-hoc camera, HUD, or physics stubs live here.
use crate::*;
#[cfg(feature = "desktop")]
mod studio;
#[cfg(feature = "desktop")]
pub use studio::{display_camera, ReplayDriver};

pub struct DriverPetModel<'a> {
    pub model: &'a resources::ResourceAsset,
    pub animation: u32,
    pub body_texture: u32,
    pub faces: &'a [[u32; 2]],
}

pub struct DriverPets<'a> {
    pub ground: DriverPetModel<'a>,
    pub head: DriverPetModel<'a>,
}

pub struct DriverLinkedCharacter<'a> {
    pub model: &'a resources::ResourceAsset,
    pub clips: &'a [&'a resources::ResourceAsset],
    pub motions: &'a [[i32; 5]],
    pub body_texture: u32,
    pub face_texture: u32,
    pub face_textures: &'a [[u32; 2]],
    pub always: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverDecorationSlot {
    Goggle,
    HeadBand,
    HeadPhone,
    HandGearL,
    Balloon,
    Aura,
    OpeningParticle,
    FlyingPetLaunch,
    FlyingPetAlive,
}

pub struct DriverDecorationScene {
    pub asset: resources::ResourceAsset,
    pub textures: Vec<f64>,
}

pub struct DriverDecoration {
    pub slot: DriverDecorationSlot,
    pub scenes: Vec<DriverDecorationScene>,
    pub wire_color: u32,
}

/// View-owned environment texture and authored extra coating mounts.
#[derive(Clone, Debug)]
pub struct DriverCoating {
    pub(crate) environment: u32,
    pub(crate) clock: u32,
    pub(crate) atlas_lease: u32,
    pub(crate) source_index: u8,
    pub(crate) attachments: [String; 8],
}

/// Authored wheel/animation options for compiling a driver actor topology.
#[derive(Clone, Debug)]
pub struct DriverActorOptions {
    pub normal_uv_scale: f64,
    pub character_scale: f64,
    pub reverse: bool,
    pub hide_character: bool,
    pub wheel_fixed: bool,
    pub ignore_wheel_steer: bool,
    pub ext_wheel_type: u32,
    pub ext_wheel_speed: f64,
    pub ext_wheels: [String; 2],
    pub ext_steers: [String; 2],
    pub motorcycle: bool,
    pub character_animation_type: u8,
    pub legacy_reflection: Option<u32>,
    pub award_motions: Vec<[i32; 5]>,
    pub face_textures: Vec<[u32; 2]>,
    pub coating: Option<DriverCoating>,
}

impl Default for DriverActorOptions {
    fn default() -> Self {
        Self {
            normal_uv_scale: 0.3,
            character_scale: 1.0,
            reverse: false,
            hide_character: false,
            wheel_fixed: false,
            ignore_wheel_steer: false,
            ext_wheel_type: 0,
            ext_wheel_speed: 0.,
            ext_wheels: ["extwheel0".into(), "extwheel1".into()],
            ext_steers: ["extsteer0".into(), "extsteer1".into()],
            motorcycle: false,
            character_animation_type: 0,
            legacy_reflection: None,
            award_motions: Vec::new(),
            face_textures: Vec::new(),
            coating: None,
        }
    }
}

#[cfg(feature = "desktop")]
include!("desktop_api/mount.rs");
/// Pure CPU `World` host exposing the exact same shared simulation and race
/// lifecycle orchestrator APIs as `BevyRenderer`, so headless execution and
/// native desktop sessions share one identical engine pipeline.
pub struct HeadlessRaceHost {
    solo: Option<Box<race_lifecycle::orchestrator::native_phase::SoloAccess>>,
    world: World,
}

impl Default for HeadlessRaceHost {
    fn default() -> Self {
        Self::new()
    }
}

fn sample_route<const N: usize>(
    world: &mut World,
    session: u32,
    distances: [f64; N],
) -> Result<[Option<[f64; 3]>; N], RuntimeError> {
    crate::simulation::validate(world, session)?;
    Ok(openkart_simulation::app_runtime::with_route(
        world,
        |route| {
            let mut points = [None; N];
            for (point, distance) in points.iter_mut().zip(distances) {
                if !distance.is_finite() || distance < 0. {
                    return Err("Invalid lookahead distance");
                }
                *point = route
                    .sample_ahead(0, distance, 0)?
                    .map(|p| [p[0], p[1], p[2]]);
            }
            Ok(points)
        },
    )?)
}

impl HeadlessRaceHost {
    pub fn wheel_snapshot(
        &mut self,
        session: u32,
    ) -> Result<openkart_simulation::app_runtime::physics::WheelSnapshot, RuntimeError> {
        let world = &mut self.world;
        crate::simulation::validate(world, session)?;
        Ok(crate::physics_observation::read(world, |physics| {
            Ok(physics.wheel_snapshot())
        })?)
    }
}

impl HeadlessRaceHost {
    /// Read drift and the race crash counter without acknowledging audio.
    pub fn driving_events(&mut self, session: u32) -> Result<(bool, u32), RuntimeError> {
        crate::simulation::validate(&self.world, session)?;
        Ok(crate::physics_observation::driving_events(&mut self.world)?)
    }

    /// Sample the local driver's default route branch in world coordinates.
    pub fn sample_ahead<const N: usize>(
        &mut self,
        session: u32,
        distances: [f64; N],
    ) -> Result<[Option<[f64; 3]>; N], RuntimeError> {
        sample_route(&mut self.world, session, distances)
    }

    pub fn new() -> Self {
        let mut world = World::new();
        world.init_resource::<simulation::Owner>();
        world.init_resource::<race_lifecycle::Sessions>();
        Self { world, solo: None }
    }

    pub fn simulation_begin(&mut self) -> Result<u32, RuntimeError> {
        simulation::begin(&mut self.world)
    }

    pub fn simulation_end(&mut self, session: u32) -> Result<(), RuntimeError> {
        simulation::end_headless(&mut self.world, session)
    }

    pub fn simulation_batch(
        &mut self,
        session: u32,
        ops: &[u32],
        args: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        simulation::batch(&mut self.world, session, ops, args)
    }

    pub fn simulation_read(
        &mut self,
        session: u32,
        domain: u32,
        kind: u32,
        id: u32,
        offset: u32,
        count: u32,
    ) -> Result<Vec<f64>, RuntimeError> {
        simulation::buffer(
            &mut self.world,
            session,
            domain,
            kind,
            id,
            offset,
            count,
            None,
        )
    }

    pub fn simulation_write(
        &mut self,
        session: u32,
        domain: u32,
        kind: u32,
        id: u32,
        offset: u32,
        values: &[f64],
    ) -> Result<(), RuntimeError> {
        simulation::buffer(
            &mut self.world,
            session,
            domain,
            kind,
            id,
            offset,
            values.len() as u32,
            Some(values),
        )?;
        Ok(())
    }

    pub fn simulation_scene_resource(
        &mut self,
        session: u32,
        scene: u32,
        op: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        asset_core_scene::access(&mut self.world, session, scene, op, values)
    }

    pub fn simulation_raw_scene(
        &mut self,
        session: u32,
        asset: &resources::ResourceAsset,
        roots: &[u32],
    ) -> Result<String, RuntimeError> {
        asset_core_scene::create(&mut self.world, session, asset, roots)
    }

    pub fn race_lifecycle_create(
        &mut self,
        session: u32,
        best: &[f64],
        skip: bool,
    ) -> Result<u32, RuntimeError> {
        race_lifecycle::create(&mut self.world, session, best, skip)
    }

    pub fn race_lifecycle_command(
        &mut self,
        session: u32,
        id: u32,
        op: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        race_lifecycle::command(&mut self.world, session, id, op, values)
    }

    pub fn race_native_configure(
        &mut self,
        session: u32,
        id: u32,
        values: &[f64],
    ) -> Result<(), RuntimeError> {
        race_lifecycle::closed::configure(&mut self.world, session, id, values)
    }

    pub fn race_capabilities_configure(
        &mut self,
        session: u32,
        id: u32,
        source: &str,
    ) -> Result<(), RuntimeError> {
        race_lifecycle::closed::configure_capabilities(&mut self.world, session, id, source)
    }

    pub fn race_frame_configure(
        &mut self,
        session: u32,
        id: u32,
        source: &str,
    ) -> Result<(), RuntimeError> {
        race_frame::configure(&mut self.world, session, id, source)
    }

    pub fn race_input_command(
        &mut self,
        session: u32,
        id: u32,
        op: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        race_lifecycle::input_command(&mut self.world, session, id, op, values)
    }

    pub fn race_engine_advance_binary(
        &mut self,
        session: u32,
        id: u32,
        request: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        engine_frame::advance_binary(&mut self.world, session, id, request, values)
    }

    pub fn race_frame_control_binary(
        &mut self,
        session: u32,
        id: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        engine_schedule::control_binary(&mut self.world, session, id, values)
    }

    pub fn race_frame_acknowledge(
        &mut self,
        session: u32,
        race: u32,
        generation: u32,
        simulation: u32,
        accepted: bool,
    ) -> Result<bool, RuntimeError> {
        race_lifecycle::validate_frame_owner(&self.world, session, race)?;
        Ok(race_frame::acknowledge(
            &mut self.world,
            session,
            race,
            generation,
            simulation,
            accepted,
        ))
    }

    pub fn race_engine_present(
        &mut self,
        session: u32,
        id: u32,
        generation: u32,
        simulation: u32,
        presentation: u32,
    ) -> Result<String, RuntimeError> {
        engine_frame::present(
            &mut self.world,
            session,
            id,
            engine_frame::Revision {
                generation,
                simulation,
                presentation,
            },
        )
    }
    pub fn race_audio_extract(&mut self, session: u32) -> Result<Vec<f64>, RuntimeError> {
        crate::simulation::validate(&self.world, session)?;
        Ok(crate::physics_observation::host_audio(&mut self.world)?)
    }

    pub fn recording_create(&mut self, ceiling: f64) -> Result<u32, RuntimeError> {
        let created = crate::recording::command(&mut self.world, 0, 0, &[ceiling])?;
        created
            .first()
            .copied()
            .map(|value| value as u32)
            .ok_or_else(|| RuntimeError::message("Recorder identity missing"))
    }

    pub fn recording_command(
        &mut self,
        recorder: u32,
        op: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        crate::recording::command(&mut self.world, recorder, op, values)
    }

    pub fn recording_bind(
        &mut self,
        session: u32,
        race: u32,
        recorder: u32,
    ) -> Result<(), RuntimeError> {
        race_lifecycle::closed::bind_recording(&mut self.world, session, race, recorder)
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn headless_sessions_can_fail_and_reopen_without_view_state() {
        let mut host = super::HeadlessRaceHost::new();
        for _ in 0..2 {
            let session = host.simulation_begin().unwrap();
            let race = host.race_lifecycle_create(session, &[], true).unwrap();
            // This race deliberately has no configured driver.
            let error = host
                .race_frame_control_binary(session, race, &[3., 0., 0., 0., 0.])
                .unwrap_err();
            assert_eq!(error.to_string(), "Native race is unconfigured");
            host.simulation_end(session).unwrap();
            assert!(host.driving_events(session).is_err());
            #[cfg(feature = "desktop")]
            {
                assert!(!host.world.contains_resource::<crate::views::Handles>());
                assert!(!host
                    .world
                    .contains_resource::<crate::simulation::PoseCache>());
                assert!(!host
                    .world
                    .contains_resource::<crate::gpu_publication::Queue>());
                assert!(!host
                    .world
                    .contains_resource::<crate::actor_model::PoseCollector>());
            }
        }
    }

    #[test]
    fn headless_observation_rejects_foreign_sessions() {
        let mut host = super::HeadlessRaceHost::new();
        let session = host.simulation_begin().unwrap();
        let foreign = session.wrapping_add(1);
        assert!(host.driving_events(foreign).is_err());
        assert!(host.sample_ahead(foreign, [10.]).is_err());
        host.simulation_end(session).unwrap();
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn ghost_actor_config_marks_every_drawable_node_translucent() {
        use super::ghost_driver_config;
        use serde_json::json;
        let config = json!({
            "models": [
                {"kind": "kart", "nodes": [[101, 0, 1, 2], [102, 0, 3, -1]]},
                {"kind": "character", "nodes": [[201, 1, 0, -1]]}
            ]
        });
        let ghost = ghost_driver_config(config);
        let kart = ghost["models"][0]["appearances"].as_array().unwrap();
        let character = ghost["models"][1]["appearances"].as_array().unwrap();
        assert_eq!(kart.len(), 2);
        assert_eq!(character.len(), 1);
        assert_eq!(kart[0], json!([101, {"ghost": true}]));
        assert_eq!(kart[1], json!([102, {"ghost": true}]));
        assert_eq!(character[0], json!([201, {"ghost": true}]));
    }
}

mod rollout;
pub use rollout::{RolloutCheckpoint, RolloutFrame};

pub use openkart_simulation::app_runtime::SharedCourse;
