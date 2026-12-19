//! Shared engine seam between the desktop `BevyRenderer` and CPU
//! `HeadlessRaceHost`. Both execute the exact same simulation, route, and
//! race lifecycle orchestrator inside `crates/renderer`.
use openkart_renderer::{resources::ResourceAsset, BevyRenderer, HeadlessRaceHost, RuntimeError};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Deserialize)]
struct OpSpec {
    name: String,
}

static OP_IDS: OnceLock<HashMap<String, u32>> = OnceLock::new();

pub(crate) fn sim_op(name: &str) -> Result<u32, String> {
    let table = OP_IDS.get_or_init(|| {
        let specs: Vec<OpSpec> = serde_json::from_str(openkart_simulation::app_runtime::OPERATIONS)
            .expect("valid simulation OPERATIONS schema");
        specs
            .into_iter()
            .enumerate()
            .map(|(index, spec)| (spec.name, index as u32))
            .collect()
    });
    table
        .get(name)
        .copied()
        .ok_or_else(|| format!("unknown simulation operation: {name}"))
}

pub trait RaceEngine {
    fn simulation_begin(&mut self) -> Result<u32, RuntimeError>;
    fn simulation_end(&mut self, session: u32) -> Result<(), RuntimeError>;
    fn simulation_batch(
        &mut self,
        session: u32,
        ops: &[u32],
        args: &[f64],
    ) -> Result<Vec<f64>, RuntimeError>;
    fn simulation_read(
        &mut self,
        session: u32,
        domain: u32,
        kind: u32,
        id: u32,
        offset: u32,
        count: u32,
    ) -> Result<Vec<f64>, RuntimeError>;
    fn simulation_write(
        &mut self,
        session: u32,
        domain: u32,
        kind: u32,
        id: u32,
        offset: u32,
        values: &[f64],
    ) -> Result<(), RuntimeError>;
    fn simulation_scene_resource(
        &mut self,
        session: u32,
        scene: u32,
        op: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError>;
    fn simulation_raw_scene(
        &mut self,
        session: u32,
        asset: &ResourceAsset,
        roots: &[u32],
    ) -> Result<String, RuntimeError>;
    fn race_lifecycle_create(
        &mut self,
        session: u32,
        best: &[f64],
        skip: bool,
    ) -> Result<u32, RuntimeError>;
    fn race_lifecycle_command(
        &mut self,
        session: u32,
        id: u32,
        op: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError>;
    fn race_native_configure(
        &mut self,
        session: u32,
        id: u32,
        values: &[f64],
    ) -> Result<(), RuntimeError>;
    fn race_capabilities_configure(
        &mut self,
        session: u32,
        id: u32,
        source: &str,
    ) -> Result<(), RuntimeError>;
    fn race_frame_configure(
        &mut self,
        session: u32,
        id: u32,
        source: &str,
    ) -> Result<(), RuntimeError>;
    fn race_input_command(
        &mut self,
        session: u32,
        id: u32,
        op: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError>;
    fn race_engine_advance_binary(
        &mut self,
        session: u32,
        id: u32,
        request: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError>;
    fn race_frame_control_binary(
        &mut self,
        session: u32,
        id: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError>;
    fn race_frame_acknowledge(
        &mut self,
        session: u32,
        race: u32,
        generation: u32,
        simulation: u32,
        accepted: bool,
    ) -> Result<bool, RuntimeError>;
    fn race_engine_present(
        &mut self,
        session: u32,
        id: u32,
        generation: u32,
        simulation: u32,
        presentation: u32,
    ) -> Result<String, RuntimeError>;
    fn race_audio_extract(&mut self, session: u32) -> Result<Vec<f64>, RuntimeError>;
    fn recording_create(&mut self, ceiling: f64) -> Result<u32, RuntimeError>;
    fn recording_command(
        &mut self,
        recorder: u32,
        op: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError>;
    fn recording_bind(
        &mut self,
        session: u32,
        race: u32,
        recorder: u32,
    ) -> Result<(), RuntimeError>;
}

macro_rules! impl_race_engine {
    ($ty:ty) => {
        impl RaceEngine for $ty {
            fn simulation_begin(&mut self) -> Result<u32, RuntimeError> {
                <$ty>::simulation_begin(self)
            }
            fn simulation_end(&mut self, session: u32) -> Result<(), RuntimeError> {
                <$ty>::simulation_end(self, session)
            }
            fn simulation_batch(
                &mut self,
                session: u32,
                ops: &[u32],
                args: &[f64],
            ) -> Result<Vec<f64>, RuntimeError> {
                <$ty>::simulation_batch(self, session, ops, args)
            }
            fn simulation_read(
                &mut self,
                session: u32,
                domain: u32,
                kind: u32,
                id: u32,
                offset: u32,
                count: u32,
            ) -> Result<Vec<f64>, RuntimeError> {
                <$ty>::simulation_read(self, session, domain, kind, id, offset, count)
            }
            fn simulation_write(
                &mut self,
                session: u32,
                domain: u32,
                kind: u32,
                id: u32,
                offset: u32,
                values: &[f64],
            ) -> Result<(), RuntimeError> {
                <$ty>::simulation_write(self, session, domain, kind, id, offset, values)
            }
            fn simulation_scene_resource(
                &mut self,
                session: u32,
                scene: u32,
                op: u32,
                values: &[f64],
            ) -> Result<Vec<f64>, RuntimeError> {
                <$ty>::simulation_scene_resource(self, session, scene, op, values)
            }
            fn simulation_raw_scene(
                &mut self,
                session: u32,
                asset: &ResourceAsset,
                roots: &[u32],
            ) -> Result<String, RuntimeError> {
                <$ty>::simulation_raw_scene(self, session, asset, roots)
            }
            fn race_lifecycle_create(
                &mut self,
                session: u32,
                best: &[f64],
                skip: bool,
            ) -> Result<u32, RuntimeError> {
                <$ty>::race_lifecycle_create(self, session, best, skip)
            }
            fn race_lifecycle_command(
                &mut self,
                session: u32,
                id: u32,
                op: u32,
                values: &[f64],
            ) -> Result<Vec<f64>, RuntimeError> {
                <$ty>::race_lifecycle_command(self, session, id, op, values)
            }
            fn race_native_configure(
                &mut self,
                session: u32,
                id: u32,
                values: &[f64],
            ) -> Result<(), RuntimeError> {
                <$ty>::race_native_configure(self, session, id, values)
            }
            fn race_capabilities_configure(
                &mut self,
                session: u32,
                id: u32,
                source: &str,
            ) -> Result<(), RuntimeError> {
                <$ty>::race_capabilities_configure(self, session, id, source)
            }
            fn race_frame_configure(
                &mut self,
                session: u32,
                id: u32,
                source: &str,
            ) -> Result<(), RuntimeError> {
                <$ty>::race_frame_configure(self, session, id, source)
            }
            fn race_input_command(
                &mut self,
                session: u32,
                id: u32,
                op: u32,
                values: &[f64],
            ) -> Result<Vec<f64>, RuntimeError> {
                <$ty>::race_input_command(self, session, id, op, values)
            }
            fn race_engine_advance_binary(
                &mut self,
                session: u32,
                id: u32,
                request: u32,
                values: &[f64],
            ) -> Result<Vec<f64>, RuntimeError> {
                <$ty>::race_engine_advance_binary(self, session, id, request, values)
            }
            fn race_frame_control_binary(
                &mut self,
                session: u32,
                id: u32,
                values: &[f64],
            ) -> Result<Vec<f64>, RuntimeError> {
                <$ty>::race_frame_control_binary(self, session, id, values)
            }
            fn race_frame_acknowledge(
                &mut self,
                session: u32,
                race: u32,
                generation: u32,
                simulation: u32,
                accepted: bool,
            ) -> Result<bool, RuntimeError> {
                <$ty>::race_frame_acknowledge(self, session, race, generation, simulation, accepted)
            }
            fn race_engine_present(
                &mut self,
                session: u32,
                id: u32,
                generation: u32,
                simulation: u32,
                presentation: u32,
            ) -> Result<String, RuntimeError> {
                <$ty>::race_engine_present(self, session, id, generation, simulation, presentation)
            }
            fn race_audio_extract(&mut self, session: u32) -> Result<Vec<f64>, RuntimeError> {
                <$ty>::race_audio_extract(self, session)
            }
            fn recording_create(&mut self, ceiling: f64) -> Result<u32, RuntimeError> {
                <$ty>::recording_create(self, ceiling)
            }
            fn recording_command(
                &mut self,
                recorder: u32,
                op: u32,
                values: &[f64],
            ) -> Result<Vec<f64>, RuntimeError> {
                <$ty>::recording_command(self, recorder, op, values)
            }
            fn recording_bind(
                &mut self,
                session: u32,
                race: u32,
                recorder: u32,
            ) -> Result<(), RuntimeError> {
                <$ty>::recording_bind(self, session, race, recorder)
            }
        }
    };
}

impl_race_engine!(BevyRenderer);
impl_race_engine!(HeadlessRaceHost);

pub(crate) fn call_sim<E: RaceEngine>(
    engine: &mut E,
    session: u32,
    name: &str,
    args: &[f64],
) -> Result<f64, String> {
    let op = sim_op(name)?;
    let reply = engine
        .simulation_batch(session, &[op], args)
        .map_err(|err| format!("{name}: {err}"))?;
    let status = reply.first().copied().unwrap_or(-1.0);
    if status < 0.0 {
        return Err(format!("simulation command {name} failed with {status}"));
    }
    Ok(status)
}
