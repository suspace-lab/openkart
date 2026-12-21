pub(crate) mod hud_direct;
pub(crate) mod paint;
pub(crate) mod quads;
pub(crate) mod slots;

pub(crate) mod classes {
    pub(crate) use openkart_native_ui::classes::*;
}

pub(crate) mod dialect {
    pub(crate) use openkart_native_ui::dialect::*;
}

pub(crate) mod choices {
    use crate::{RuntimeError, RuntimeErrorExt};
    use bevy::prelude::World;

    fn err(e: String) -> RuntimeError {
        RuntimeError::message(&e)
    }

    pub(crate) fn command(
        world: &mut World,
        handle: u32,
        node: u32,
        op: u32,
        arg: f64,
        time: f64,
    ) -> Result<String, RuntimeError> {
        openkart_native_ui::choices::command(world, handle, node, op, arg, time).map_err(err)
    }

    pub(crate) fn status(world: &World, handle: u32) -> Result<String, RuntimeError> {
        openkart_native_ui::choices::status(world, handle).map_err(err)
    }
}

pub(crate) mod compute {
    use crate::{RuntimeError, RuntimeErrorExt};
    use bevy::prelude::World;

    pub(crate) use openkart_native_ui::compute::stats;

    fn err(e: String) -> RuntimeError {
        RuntimeError::message(&e)
    }

    pub(crate) fn command(world: &mut World, op: u32, v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
        openkart_native_ui::compute::command(world, op, v).map_err(err)
    }

    pub(crate) fn bytes(
        world: &mut World,
        op: u32,
        id: u32,
        v: &[f64],
        input: &[u8],
    ) -> Result<Vec<u8>, RuntimeError> {
        openkart_native_ui::compute::bytes(world, op, id, v, input).map_err(err)
    }
}

pub(crate) mod widgets {
    use crate::{RuntimeError, RuntimeErrorExt};
    use bevy::prelude::World;

    pub(crate) use openkart_native_ui::widgets::stats;

    fn err(e: String) -> RuntimeError {
        RuntimeError::message(&e)
    }

    pub(super) fn slot_item_mode(world: &World, id: u32) -> Result<bool, RuntimeError> {
        openkart_native_ui::widgets::slot_item_mode(world, id).map_err(err)
    }

    pub(crate) fn command(world: &mut World, op: u32, v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
        openkart_native_ui::widgets::command(world, op, v).map_err(err)
    }
}

pub(crate) mod tree {
    use crate::{RuntimeError, RuntimeErrorExt};
    use bevy::prelude::{Mut, World};

    pub(crate) use openkart_native_ui::tree::{stats, Rect, Tree};

    fn err(e: String) -> RuntimeError {
        RuntimeError::message(&e)
    }

    pub(crate) fn create(world: &mut World, source: &str) -> Result<u32, RuntimeError> {
        openkart_native_ui::tree::create(world, source).map_err(err)
    }

    pub(crate) fn patch(world: &mut World, handle: u32, source: &str) -> Result<u32, RuntimeError> {
        openkart_native_ui::tree::patch(world, handle, source).map_err(err)
    }

    pub(crate) fn patch_fields(
        world: &mut World,
        handle: u32,
        source: &str,
        rows: &[u32],
        strings: &[u16],
    ) -> Result<u32, RuntimeError> {
        openkart_native_ui::tree::patch_fields(world, handle, source, rows, strings).map_err(err)
    }

    pub(crate) fn geometry(world: &World, handle: u32) -> Result<Vec<f64>, RuntimeError> {
        openkart_native_ui::tree::geometry(world, handle).map_err(err)
    }

    pub(crate) fn surface_clients(world: &World, handle: u32) -> Result<Vec<f64>, RuntimeError> {
        openkart_native_ui::tree::surface_clients(world, handle).map_err(err)
    }

    pub(crate) fn rectangle(
        world: &World,
        handle: u32,
        node: u32,
        parent: &[f64],
        source: &str,
    ) -> Result<Vec<f64>, RuntimeError> {
        openkart_native_ui::tree::rectangle(world, handle, node, parent, source).map_err(err)
    }

    pub(crate) fn arrangement(
        world: &World,
        handle: u32,
        node: u32,
    ) -> Result<Vec<f64>, RuntimeError> {
        openkart_native_ui::tree::arrangement(world, handle, node).map_err(err)
    }

    pub(crate) fn slider(world: &World, handle: u32, node: u32) -> Result<Vec<f64>, RuntimeError> {
        openkart_native_ui::tree::slider(world, handle, node).map_err(err)
    }

    pub(crate) fn slider_value(
        world: &World,
        handle: u32,
        node: u32,
        x: f64,
        y: f64,
    ) -> Result<f64, RuntimeError> {
        openkart_native_ui::tree::slider_value(world, handle, node, x, y).map_err(err)
    }

    pub(crate) fn hit(
        world: &World,
        handle: u32,
        x: f64,
        y: f64,
        mask: u32,
    ) -> Result<u32, RuntimeError> {
        openkart_native_ui::tree::hit(world, handle, x, y, mask).map_err(err)
    }

    pub(crate) fn menu(
        world: &mut World,
        handle: u32,
        op: u32,
        button: u32,
        x: f64,
        y: f64,
    ) -> Result<Vec<u32>, RuntimeError> {
        openkart_native_ui::tree::menu(world, handle, op, button, x, y).map_err(err)
    }

    pub(crate) fn remove(world: &mut World, handle: u32) -> Result<(), RuntimeError> {
        super::hud_direct::forget(world, handle);
        openkart_native_ui::tree::remove(world, handle).map_err(err)
    }

    pub(crate) fn get_mut(world: &mut World, handle: u32) -> Result<Mut<'_, Tree>, RuntimeError> {
        openkart_native_ui::tree::get_mut(world, handle).map_err(err)
    }

    pub(crate) fn get(world: &World, handle: u32) -> Result<&Tree, RuntimeError> {
        openkart_native_ui::tree::get(world, handle).map_err(err)
    }
}

pub(crate) mod tree_paint {
    use crate::{RuntimeError, RuntimeErrorExt};
    use bevy::prelude::World;

    pub(crate) use openkart_native_ui::tree_paint::{
        create_desktop, discard, finish, leased_images, tooltip_geometry, wrapped_text,
        PaintSegment,
    };

    fn err(e: String) -> RuntimeError {
        RuntimeError::message(&e)
    }

    pub(crate) fn advance(
        world: &mut World,
        handle: u32,
        time: f64,
        frame: &[f64],
        input: &[u32],
        events: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        openkart_native_ui::tree_paint::advance(world, handle, time, frame, input, events)
            .map_err(err)
    }

    pub(crate) fn surface_bitmaps(world: &World, handle: u32) -> Result<Vec<f64>, RuntimeError> {
        openkart_native_ui::tree_paint::surface_bitmaps(world, handle).map_err(err)
    }

    pub(crate) fn requests(world: &World, handle: u32) -> Result<String, RuntimeError> {
        openkart_native_ui::tree_paint::requests(world, handle).map_err(err)
    }

    pub(crate) fn allocations(
        world: &mut World,
        handle: u32,
        invalid: &[u32],
    ) -> Result<(), RuntimeError> {
        openkart_native_ui::tree_paint::allocations(world, handle, invalid).map_err(err)
    }

    pub(crate) fn resolve(
        world: &mut World,
        handle: u32,
        source: &str,
        rows: &[u32],
        bytes: &[u8],
    ) -> Result<(), RuntimeError> {
        openkart_native_ui::tree_paint::resolve(world, handle, source, rows, bytes).map_err(err)
    }

    pub(crate) fn barriers(
        world: &World,
        handle: u32,
        version: u32,
    ) -> Result<Vec<u32>, RuntimeError> {
        openkart_native_ui::tree_paint::barriers(world, handle, version).map_err(err)
    }

    pub(crate) fn snapshot(
        world: &World,
        handle: u32,
        version: u32,
        segment: u32,
    ) -> Result<PaintSegment, RuntimeError> {
        openkart_native_ui::tree_paint::snapshot(world, handle, version, segment).map_err(err)
    }
}
