//! Ordered solid/panel quads. NativeUI remains the layout/font/hit-test owner.
use crate::views::{Handles, View};
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;

pub const STRIDE: usize = 13;
pub const DEFAULT: [f32; STRIDE * 3] = [
    0., -1., -1., 1., 1., 0.2, 0.4, 0.6, 1., -1., -1., 1., 1., 1., -0.8, -0.8, 0.8, 0.8, 1., 1.,
    1., 1., -1., -1., 1., 1., 0., 0.15, -0.7, 0.9, 0.1, 0.6, 0.1, 0.4, 0.75, -1., -1., 1., 1.,
];
pub fn set(world: &mut World, view: u32, paint: &[f32]) -> Result<(), RuntimeError> {
    if paint.len() % STRIDE != 0
        || paint.len() > 256 * STRIDE
        || paint.iter().any(|v| !v.is_finite())
    {
        return Err(RuntimeError::message("Invalid UI paint batch"));
    }
    for row in paint.chunks_exact(STRIDE) {
        if (row[0] != 0. && row[0] != 1.)
            || row[1] >= row[3]
            || row[2] >= row[4]
            || row[1..5].iter().any(|v| v.abs() > 1.)
            || row[5..9].iter().any(|v| !(0. ..=1.).contains(v))
            || row[9] >= row[11]
            || row[10] >= row[12]
            || row[9..13].iter().any(|v| v.abs() > 1.)
        {
            return Err(RuntimeError::message("Invalid UI paint command"));
        }
    }
    let entity = *world
        .resource::<Handles>()
        .views
        .get(&view)
        .ok_or_else(|| RuntimeError::message("Stale view"))?;
    let mut view = world.get_mut::<View>(entity).unwrap();
    if view.paint != paint {
        view.paint = paint.to_vec();
        view.revision += 1;
    }
    Ok(())
}
