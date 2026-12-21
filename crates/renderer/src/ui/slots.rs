//! Slot rules stay in ui_widgets; geometry is consumed by the tree, never host.
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::World;
use openkart_native_ui::bindings::SlotBinding;

fn config(world: &World, handle: u32, node: u32) -> Result<&SlotBinding, RuntimeError> {
    let tree = crate::ui_tree::get(world, handle)?;
    tree.nodes
        .get(&node)
        .ok_or_else(|| RuntimeError::message("Stale slot binding"))?
        .slot_binding
        .as_ref()
        .ok_or_else(|| RuntimeError::message("Invalid slot binding"))
}

pub fn binding(world: &World, handle: u32, node: u32) -> Result<(u32, u32), RuntimeError> {
    let (widget, session) = config(world, handle, node)?
        .owner
        .map_err(RuntimeError::message)?;
    crate::simulation::validate(world, session)?;
    Ok((widget, session))
}

pub fn frame(world: &mut World, handle: u32, node: u32, time: f64) -> Result<u32, RuntimeError> {
    if !time.is_finite() || time < 0. || time > u32::MAX as f64 {
        return Err(RuntimeError::message("Invalid slot frame clock"));
    }
    let (widget, session) = binding(world, handle, node)?;
    // Presentation input is an immutable copy of the selected semantic frame.
    // It stays in this tree/widget and must never restore or write the Driver.
    // Older callers without a selection retain the original resident read.
    let mut input = match config(world, handle, node)?
        .presentation()
        .map_err(RuntimeError::message)?
    {
        Some(values) => {
            let mut input = Vec::with_capacity(values.len() + 2);
            input.extend([widget as f64, time]);
            input.extend_from_slice(values);
            input
        }
        None => crate::race_lifecycle::closed::hud_slots(world, session)?,
    };
    input[0] = widget as f64;
    input[1] = time;
    let item_mode = crate::ui_widgets::slot_item_mode(world, widget)?;
    let values = crate::ui_widgets::command(world, 9, &input)?;
    let mut tree = crate::ui_tree::get_mut(world, handle)?;
    let before = tree.nodes[&node].a("windowRect").map(str::to_owned);
    tree.slots.0.insert(node, values);
    tree.slots.1.insert(node, item_mode);
    let mut frames = std::mem::take(&mut tree.slots);
    frames.apply(&mut tree.nodes);
    tree.slots = frames;
    if tree.nodes[&node].a("windowRect") != before.as_deref() {
        tree.relayout().map_err(|e| RuntimeError::message(&e))?;
    }
    tree.paint_dirty = true;
    Ok(tree.revision)
}

/// The exact rows already accepted by the retained slot owner. Querying never
/// advances a widget clock or reads/restores the resident race Driver.
pub fn state(world: &World, handle: u32, node: u32) -> Result<Vec<f64>, RuntimeError> {
    binding(world, handle, node)?;
    Ok(crate::ui_tree::get(world, handle)?
        .slots
        .0
        .get(&node)
        .cloned()
        .unwrap_or_default())
}
// Optimization note (slot-frame-copy): keep owned rows and their widget item-mode
// snapshot so later reorder/reset/disposal cannot change a queued UI frame.
// A shared packed-buffer lease is a candidate, with stale-owner and deferred
// frame risks; require empty/item0/disabled/blink/reorder/cancel pixel and
// module CPU/actual HUD GPU A/B before substitution; NOT_MEASURED.

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn source(widget: u32, items: [i32; 2], disabled: [u8; 2]) -> Value {
        json!({"root":1,"defaults":{},"nodes":[{
            "id":1,"kind":"Container","attrs":[["windowRect","0 0 800 600"]],
            "children":[],"meta":{"slotBinding":{"session":1,"widget":widget,"tokens":[],
            "presentation":[0,2,items[0],items[1],disabled[0],disabled[1]]}}
        }]})
    }

    #[test]
    fn selected_native_slot_frames_use_history_and_return_to_live_without_a_driver_read() {
        let mut world = World::new();
        world.insert_resource(crate::simulation::Owner {
            active: true,
            generation: 1,
            ..Default::default()
        });
        // There is deliberately no race Driver in this component fixture: an
        // accidental resident-inventory read cannot make this path pass.
        let widget = crate::ui_widgets::command(&mut world, 8, &[0.]).unwrap()[0] as u32;
        let live = source(widget, [6, -1], [0, 0]);
        let tree = crate::ui_tree::create(&mut world, &live.to_string()).unwrap();
        frame(&mut world, tree, 1, 3000.).unwrap();
        let current = crate::ui_tree::get(&world, tree).unwrap().slots.0[&1].clone();
        assert_eq!(
            current,
            vec![
                0., 1., 6., 94., 10., 166., 82., 98., 14., 162., 78., 56., 0., 128., 72., 1., 1.,
                0., 30., 10., 86., 66., 34., 14., 82., 62., 0., 0., 56., 56.
            ]
        );
        crate::ui_widgets::command(&mut world, 11, &[widget as f64]).unwrap();
        let historical = source(widget, [-1, 14], [0, 1]);
        crate::ui_tree::patch(&mut world, tree, &historical.to_string()).unwrap();
        frame(&mut world, tree, 1, 1000.).unwrap();
        let past = crate::ui_tree::get(&world, tree).unwrap().slots.0[&1].clone();
        assert_eq!(
            past.iter()
                .enumerate()
                .filter(|(i, _)| i % 15 == 2)
                .map(|(_, n)| *n)
                .collect::<Vec<_>>(),
            vec![0., -14.]
        );
        frame(&mut world, tree, 1, 1000.).unwrap();
        assert_eq!(crate::ui_tree::get(&world, tree).unwrap().slots.0[&1], past);
        crate::ui_widgets::command(&mut world, 11, &[widget as f64]).unwrap();
        crate::ui_tree::patch(&mut world, tree, &live.to_string()).unwrap();
        frame(&mut world, tree, 1, 3000.).unwrap();
        assert_eq!(
            crate::ui_tree::get(&world, tree).unwrap().slots.0[&1],
            current
        );
        assert_eq!(world.resource::<crate::simulation::Owner>().generation, 1);
        assert!(world.resource::<crate::simulation::Owner>().active);
        crate::ui_tree::remove(&mut world, tree).unwrap();
        crate::ui_widgets::command(&mut world, 12, &[widget as f64]).unwrap();
        assert_eq!(crate::ui_widgets::stats(&world), vec![0., 0., 0.]);
    }
}
