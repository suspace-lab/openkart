//! Session-scoped prepared command stages. Descriptions stay resident; input and
//! returned values are owned copies. A stage is one optional atomic buffer write
//! followed by the existing batch; it is not a cross-command transaction.
use crate::simulation::{validate, Owner};
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
use openkart_simulation::app_runtime as core;
use std::sync::Arc;

pub struct Stage {
    ops: Vec<u32>,
    args: usize,
    write: Option<[u32; 5]>,
}
fn error(message: &str) -> RuntimeError {
    RuntimeError::message(message)
}
pub fn prepare(
    world: &mut World,
    session: u32,
    ops: &[u32],
    args: &[f64],
    write: &[u32],
) -> Result<u32, RuntimeError> {
    validate(world, session)?;
    core::validate_batch(ops, args).map_err(error)?;
    let write: Option<[u32; 5]> = match write.len() {
        0 => None,
        5 if write[4] <= 8192 => Some(write.try_into().unwrap()),
        _ => return Err(error("Invalid prepared IO descriptor")),
    };
    if let Some([domain, kind, id, offset, count]) = write {
        core::buffer_in_world(
            world,
            domain,
            kind,
            id,
            offset as usize,
            count as usize,
            None,
        )
        .map_err(error)?;
    }
    let mut owner = world.resource_mut::<Owner>();
    if owner.stages.len() >= 256 {
        return Err(error("Prepared stage budget exceeded"));
    }
    let handle = owner
        .next_stage
        .checked_add(1)
        .ok_or_else(|| error("Prepared stage space exhausted"))?;
    owner.next_stage = handle;
    owner.stages.insert(
        handle,
        Arc::new(Stage {
            ops: ops.to_vec(),
            args: args.len(),
            write,
        }),
    );
    Ok(handle)
}
pub fn remove(world: &mut World, session: u32, handle: u32) -> Result<(), RuntimeError> {
    validate(world, session)?;
    world
        .resource_mut::<Owner>()
        .stages
        .remove(&handle)
        .ok_or_else(|| error("Stale prepared stage"))?;
    Ok(())
}
pub fn execute(
    world: &mut World,
    session: u32,
    handle: u32,
    values: &[f64],
    frame: bool,
) -> Result<Vec<f64>, RuntimeError> {
    validate(world, session)?;
    let stage = world
        .resource::<Owner>()
        .stages
        .get(&handle)
        .cloned()
        .ok_or_else(|| error("Stale prepared stage"))?;
    if frame && stage.ops.len() != 1 {
        return Err(error("Frame stage requires exactly one command"));
    }
    let count = stage.write.map_or(0, |write| write[4] as usize);
    if values.len() != count + stage.args {
        return Err(error("Prepared stage input length mismatch"));
    }
    let args = &values[count..];
    // Validate every command's format before the optional IO write. Its original
    // exchange validates every typed element before modifying that buffer.
    core::validate_batch(&stage.ops, args).map_err(error)?;
    if let Some([domain, kind, id, offset, _]) = stage.write {
        core::buffer_in_world(
            world,
            domain,
            kind,
            id,
            offset as usize,
            count,
            Some(&values[..count]),
        )
        .map_err(error)?;
    }
    core::batch_in_world(world, &stage.ops, args).map_err(error)
}
