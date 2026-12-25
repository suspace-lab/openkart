//! Shared engine seam between the desktop `BevyRenderer` and CPU
//! `HeadlessRaceHost`. Both execute the exact same simulation, route, and
//! race lifecycle orchestrator inside `crates/race-engine`.
#[cfg(feature = "desktop")]
use openkart_race_engine::BevyRenderer;
use openkart_race_engine::{resources::ResourceAsset, HeadlessRaceHost, RuntimeError};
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
        let specs: Vec<Option<OpSpec>> =
            serde_json::from_str(openkart_simulation::app_runtime::OPERATIONS)
                .expect("valid simulation OPERATIONS schema");
        specs
            .into_iter()
            .enumerate()
            .filter_map(|(index, spec)| spec.map(|spec| (spec.name, index as u32)))
            .collect()
    });
    table
        .get(name)
        .copied()
        .ok_or_else(|| format!("unknown simulation operation: {name}"))
}

#[test]
fn simulation_names_keep_batch_ids_across_the_retired_vehicle_entry() {
    assert_eq!(sim_op("kart_flags_len").unwrap(), 22);
    assert_eq!(sim_op("kart_runtime_layout").unwrap(), 24);
    assert_eq!(sim_op("track_configure").unwrap(), 51);
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct DeliveryProbe {
    pub fail: &'static str,
    pub calls: Vec<&'static str>,
    pub writes: Vec<(u32, u32, u32, u32, Vec<u64>)>,
    pub batches: Vec<(Vec<u32>, Vec<f64>)>,
}

#[cfg(test)]
macro_rules! probe_upload {
    ($s:ident, simulation_write, $session:ident,$domain:ident,$kind:ident,$id:ident,$offset:ident,$values:ident) => {
        $s.writes.push((
            $domain,
            $kind,
            $id,
            $offset,
            $values.iter().map(|x| x.to_bits()).collect(),
        ))
    };
    ($s:ident, simulation_batch, $session:ident,$ops:ident,$args:ident) => {
        $s.batches.push(($ops.to_vec(), $args.to_vec()))
    };
    ($s:ident, $name:ident $(, $arg:ident)*) => {};
}

#[cfg(test)]
macro_rules! probe_result {
    ($s:ident, simulation_batch) => {
        Ok(vec![0.])
    };
    ($s:ident, simulation_write) => {
        Ok(())
    };
    ($s:ident, race_lifecycle_create) => {
        Ok(1)
    };
    ($s:ident, race_input_command) => {
        Ok(vec![])
    };
    ($s:ident, race_lifecycle_command) => {
        Ok(vec![])
    };
    ($s:ident, race_engine_advance_binary) => {
        Ok(vec![0.; 120])
    };
    ($s:ident, race_frame_control_binary) => {
        Ok(vec![0.; 120])
    };
    ($s:ident, simulation_read) => {
        Ok(vec![1., 2., 3.])
    };
    ($s:ident, race_frame_acknowledge) => {
        Ok($s.fail != "reject")
    };
    ($s:ident, race_engine_present) => {
        Ok(String::new())
    };
    ($s:ident, $other:ident) => {
        panic!("unexpected {}", stringify!($other))
    };
}

// Declare each operation once so the desktop and headless adapters
// cannot diverge in argument order, even for adjacent u32 handles.
macro_rules! race_engine {
    (@declare [$($signature:tt)*] [$($arg:ident),*]) => {
        $($signature)*;
    };
    // Older adapters can still run solo races. Only the roster operations
    // require the new capability, and they must fail before changing state.
    (@declare [$($signature:tt)*] [$($arg:ident),*] unsupported) => {
        $($signature)* {
            let _ = ($($arg,)*);
            Err("This race engine does not support multiple drivers".into())
        }
    };
    ($(fn $name:ident(&mut self $(, $arg:ident: $ty:ty)* $(,)?) -> $result:ty $(=> $fallback:ident)?;)*) => {
        pub trait RaceEngine {
            $(race_engine!(@declare [fn $name(&mut self $(, $arg: $ty)*) -> $result] [$($arg),*] $($fallback)?);)*
        }

        #[cfg(feature = "desktop")]
        impl RaceEngine for BevyRenderer {
            $(fn $name(&mut self $(, $arg: $ty)*) -> $result {
                BevyRenderer::$name(self $(, $arg)*)
            })*
        }

        #[cfg(test)]
        impl RaceEngine for DeliveryProbe {
            $(fn $name(&mut self $(, $arg: $ty)*) -> $result {
                let _ = ($($arg,)*);
                self.calls.push(stringify!($name));
                if self.fail == stringify!($name) { return Err("injected".into()); }
                probe_upload!(self,$name $(,$arg)*);
                probe_result!(self, $name)
            })*
        }

        impl RaceEngine for HeadlessRaceHost {
            $(fn $name(&mut self $(, $arg: $ty)*) -> $result {
                HeadlessRaceHost::$name(self $(, $arg)*)
            })*
        }
    };
}

race_engine! {
    fn ghost_owner_create(&mut self, words: &[f64]) -> Result<u32, RuntimeError>;
    fn ghost_owner_sample(&mut self, owner: u32, time: f64) -> Result<(), RuntimeError>;
    fn story_route_drop(&mut self, pose: u32, route: u32) -> Result<(), RuntimeError>;
    fn ghost_route_owner_create(
        &mut self,
        session: u32,
        surfaces: &[String],
    ) -> Result<u32, RuntimeError>;
    fn ghost_route_owner_seed(
        &mut self,
        route: u32,
        pos: [f64; 3],
        pose: u32,
    ) -> Result<(), RuntimeError>;
    fn ghost_route_owner_sample(&mut self, route: u32, time: f64)
        -> Result<[f64; 9], RuntimeError>;
    fn story_item_reaction(
        &mut self,
        session: u32,
        race: u32,
        command: openkart_simulation::race_driver::ItemReaction,
    ) -> Result<Option<[f64; 16]>, RuntimeError>;
    fn story_local_item(
        &mut self,
        session: u32,
        race: u32,
        kind: &str,
        velocity: [f64; 3],
        duration: f64,
    ) -> Result<(), RuntimeError>;
    fn driving_events(&mut self, session: u32) -> Result<(bool, u32), RuntimeError>;
    fn story_fleet_create(&mut self, config: openkart_rules::scenario_ai::Configuration) -> Result<u32, RuntimeError>;
    fn story_fleet_command(
        &mut self,
        id: u32,
        cmd: openkart_rules::scenario_ai::ScenarioRequest,
    ) -> Result<openkart_rules::scenario_ai::ScenarioResponse, RuntimeError>;
    fn story_interaction(&mut self,session:u32,race:u32)->Result<(bool, bool),RuntimeError>;
    fn story_item_destination(&mut self, session: u32, race: u32, actor: u32,ahead:f64) -> Result<[f64; 3], RuntimeError>;
    fn story_fleet_drop(&mut self, id: u32) -> Result<(), RuntimeError>;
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
    fn race_attach_drivers(
        &mut self,
        session: u32,
        race: u32,
        positions: &[[f64; 3]],
        slots: &[u8],
        has_scene: bool,
    ) -> Result<(), RuntimeError> => unsupported;
    fn race_enable_car_contact(&mut self, session: u32, race: u32) -> Result<(), RuntimeError> => unsupported;
    fn race_peer_inputs(
        &mut self,
        session: u32,
        race: u32,
        inputs: &[openkart_race_core::protocol::InputFrame],
    ) -> Result<(), RuntimeError> => unsupported;
    fn race_driver_frames(
        &mut self,
        session: u32,
        race: u32,
    ) -> Result<Vec<openkart_race_engine::RolloutFrame>, RuntimeError> => unsupported;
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
