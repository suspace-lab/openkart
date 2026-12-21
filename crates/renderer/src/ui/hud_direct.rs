//! Same-World NativeUI HUD bindings: speedometer text/needle and MQ gauge
//! directly consume `physics_observation::hud(world)` without host round-tripping.
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::{Mut, Resource, World};
use std::collections::BTreeMap;

fn error(message: &str) -> RuntimeError {
    RuntimeError::message(message)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HudTargets {
    session: u32,
    speed_text: Option<u32>,
    speed_hand: Option<u32>,
    mq_gauge: Option<u32>,
}

fn parse_targets(world: &World, handle: u32, node: u32) -> Result<HudTargets, RuntimeError> {
    let tree = crate::ui_tree::get(world, handle)?;
    let binding = tree
        .nodes
        .get(&node)
        .ok_or_else(|| error("Stale HUD binding"))?
        .hud_binding
        .ok_or_else(|| error("Missing HUD binding"))?;
    let session = binding.session.map_err(error)?;
    crate::simulation::validate(world, session)?;
    let openkart_native_ui::bindings::HudNodes {
        speed_text,
        speed_hand,
        mq_gauge,
    } = binding.nodes.map_err(error)?;
    if speed_text.is_none() && speed_hand.is_none() && mq_gauge.is_none() {
        return Err(error("Empty HUD binding"));
    }
    for target in [speed_text, speed_hand, mq_gauge].into_iter().flatten() {
        if !tree.nodes.contains_key(&target) {
            return Err(error("Stale HUD target node"));
        }
    }
    Ok(HudTargets {
        session,
        speed_text,
        speed_hand,
        mq_gauge,
    })
}

pub fn binding(world: &World, handle: u32, node: u32) -> Result<u32, RuntimeError> {
    Ok(parse_targets(world, handle, node)?.session)
}

use openkart_race_hud::format_speed_text;

fn format_mq_gauge(speed_kmh: f64) -> String {
    openkart_race_hud::mq_speed_text(speed_kmh).1
}

fn format_speed_hand(speed_kmh: f64) -> String {
    let mut buffer = ryu_js::Buffer::new();
    buffer.format(speed_kmh).to_owned()
}

pub fn frame(world: &mut World, handle: u32, node: u32) -> Result<u32, RuntimeError> {
    let targets = parse_targets(world, handle, node)?;
    let hud = crate::race_lifecycle::closed::hud_observation(world, targets.session)?;
    apply_speed(world, handle, targets, hud.speed_kmh)
}

#[derive(Clone)]
struct AppliedSpeed {
    targets: HudTargets,
    speed: u64,
    speed_text: Option<String>,
    speed_hand: Option<String>,
    mq_gauge: Option<String>,
}

#[derive(Default, Resource)]
struct SpeedCache {
    trees: BTreeMap<u32, AppliedSpeed>,
}

pub(crate) fn forget(world: &mut World, handle: u32) {
    if let Some(mut cache) = world.get_resource_mut::<SpeedCache>() {
        cache.trees.remove(&handle);
    }
}

fn sync_attr(
    tree: &mut crate::ui_tree::Tree,
    node: Option<u32>,
    key: &str,
    value: Option<&str>,
) -> bool {
    let (Some(node), Some(value)) = (node, value) else {
        return false;
    };
    let Some(target) = tree.nodes.get_mut(&node) else {
        return false;
    };
    if target.attrs.get(key).map(String::as_str) == Some(value) {
        return false;
    }
    target.attrs.insert(key.into(), value.to_owned());
    true
}

fn apply_speed(
    world: &mut World,
    handle: u32,
    targets: HudTargets,
    speed_kmh: f64,
) -> Result<u32, RuntimeError> {
    if !world.contains_resource::<SpeedCache>() {
        world.insert_resource(SpeedCache::default());
    }
    let speed = speed_kmh.to_bits();
    world.resource_scope(|world, mut cache: Mut<SpeedCache>| {
        let mut tree = crate::ui_tree::get_mut(world, handle)?;
        if let Some(state) = cache
            .trees
            .get(&handle)
            .filter(|state| state.targets == targets && state.speed == speed)
        {
            let mut changed = false;
            changed |= sync_attr(
                &mut tree,
                targets.speed_text,
                "text",
                state.speed_text.as_deref(),
            );
            changed |= sync_attr(
                &mut tree,
                targets.speed_hand,
                "defaultVal",
                state.speed_hand.as_deref(),
            );
            changed |= sync_attr(
                &mut tree,
                targets.mq_gauge,
                "text",
                state.mq_gauge.as_deref(),
            );
            if changed {
                tree.paint_dirty = true;
            }
            return Ok(tree.revision);
        }
        let speed_text = targets.speed_text.map(|_| format_speed_text(speed_kmh));
        let speed_hand = targets.speed_hand.map(|_| format_speed_hand(speed_kmh));
        let mq_gauge = targets.mq_gauge.map(|_| format_mq_gauge(speed_kmh));
        let mut changed = false;
        changed |= sync_attr(&mut tree, targets.speed_text, "text", speed_text.as_deref());
        changed |= sync_attr(
            &mut tree,
            targets.speed_hand,
            "defaultVal",
            speed_hand.as_deref(),
        );
        changed |= sync_attr(&mut tree, targets.mq_gauge, "text", mq_gauge.as_deref());
        if changed {
            tree.paint_dirty = true;
        }
        let revision = tree.revision;
        cache.trees.insert(
            handle,
            AppliedSpeed {
                targets,
                speed,
                speed_text,
                speed_hand,
                mq_gauge,
            },
        );
        Ok(revision)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn formats_speed_text_hand_and_mq_gauge_identically_to_js() {
        assert_eq!(format_speed_text(0.), "000");
        assert_eq!(format_speed_text(9.9), "009");
        assert_eq!(format_speed_text(42.7), "042");
        assert_eq!(format_speed_text(215.4), "215");
        assert_eq!(format_speed_text(-5.), "0-5");
        assert_eq!(format_speed_text(-42.7), "-42");
        assert_eq!(format_speed_text(999.9), "999");
        assert_eq!(format_speed_text(f64::NAN), "000");
        assert_eq!(format_speed_hand(160.5), "160.5");
        assert_eq!(format_mq_gauge(0.), "0000000000000000000");
        assert_eq!(format_mq_gauge(100.), "1111100000000000000");
        assert_eq!(format_mq_gauge(300.), "2222222222222222000");
    }

    #[test]
    fn direct_hud_frame_updates_nodes_and_sets_paint_dirty_only_on_change() {
        let mut world = World::new();
        world.insert_resource(crate::simulation::Owner {
            active: true,
            generation: 1,
            ..Default::default()
        });
        let source = json!({
            "root": 1,
            "defaults": {},
            "nodes": [
                {
                    "id": 1,
                    "kind": "Container",
                    "attrs": [["windowRect", "0 0 800 600"]],
                    "children": [2, 3, 4],
                    "meta": {
                        "hudBinding": {
                            "session": 1,
                            "speedText": 2,
                            "speedHand": 3,
                            "mqGauge": 4
                        }
                    }
                },
                {"id": 2, "kind": "CharPanel", "attrs": [["name", "kmh"], ["windowRect", "0 0 100 20"], ["text", "000"]], "children": [], "meta": {}},
                {"id": 3, "kind": "Graduation", "attrs": [["name", "hand"], ["windowRect", "0 0 100 100"], ["defaultVal", "0"]], "children": [], "meta": {}},
                {"id": 4, "kind": "CharPanel", "attrs": [["name", "speedGauge"], ["windowRect", "0 0 100 20"], ["text", "0000000000000000000"]], "children": [], "meta": {}}
            ]
        });
        let tree = crate::ui_tree::create(&mut world, &source.to_string()).unwrap();
        let targets = parse_targets(&world, tree, 1).unwrap();
        assert_eq!(binding(&world, tree, 1).unwrap(), 1);
        crate::ui_tree::get_mut(&mut world, tree)
            .unwrap()
            .paint_dirty = false;

        apply_speed(&mut world, tree, targets, 185.25).unwrap();
        {
            let state = crate::ui_tree::get(&world, tree).unwrap();
            assert!(state.paint_dirty);
            assert_eq!(state.nodes[&2].a("text"), Some("185"));
            assert_eq!(state.nodes[&3].a("defaultVal"), Some("185.25"));
            assert_eq!(state.nodes[&4].a("text"), Some("1111111111000000000"));
        }

        // Unchanged speed must not dirty paint again.
        crate::ui_tree::get_mut(&mut world, tree)
            .unwrap()
            .paint_dirty = false;
        apply_speed(&mut world, tree, targets, 185.25).unwrap();
        assert!(!crate::ui_tree::get(&world, tree).unwrap().paint_dirty);

        crate::ui_tree::remove(&mut world, tree).unwrap();
    }

    #[test]
    fn unchanged_speed_reuses_cached_strings_and_repairs_external_writes() {
        let mut world = World::new();
        world.insert_resource(crate::simulation::Owner {
            active: true,
            generation: 1,
            ..Default::default()
        });
        let source = json!({
            "root": 1,
            "defaults": {},
            "nodes": [
                {
                    "id": 1,
                    "kind": "Container",
                    "attrs": [["windowRect", "0 0 800 600"]],
                    "children": [2, 3, 4],
                    "meta": {
                        "hudBinding": {
                            "session": 1,
                            "speedText": 2,
                            "speedHand": 3,
                            "mqGauge": 4
                        }
                    }
                },
                {"id": 2, "kind": "CharPanel", "attrs": [["name", "kmh"], ["windowRect", "0 0 100 20"], ["text", "000"]], "children": [], "meta": {}},
                {"id": 3, "kind": "Graduation", "attrs": [["name", "hand"], ["windowRect", "0 0 100 100"], ["defaultVal", "0"]], "children": [], "meta": {}},
                {"id": 4, "kind": "CharPanel", "attrs": [["name", "speedGauge"], ["windowRect", "0 0 100 20"], ["text", "0000000000000000000"]], "children": [], "meta": {}}
            ]
        });
        let tree = crate::ui_tree::create(&mut world, &source.to_string()).unwrap();
        let targets = parse_targets(&world, tree, 1).unwrap();
        crate::ui_tree::get_mut(&mut world, tree)
            .unwrap()
            .paint_dirty = false;
        apply_speed(&mut world, tree, targets, 123.75).unwrap();
        {
            let state = crate::ui_tree::get(&world, tree).unwrap();
            assert_eq!(state.nodes[&2].a("text"), Some("123"));
            assert_eq!(state.nodes[&3].a("defaultVal"), Some("123.75"));
            assert_eq!(state.nodes[&4].a("text"), Some("1111110000000000000"));
            let cached = world
                .get_resource::<SpeedCache>()
                .unwrap()
                .trees
                .get(&tree)
                .unwrap();
            assert_eq!(cached.targets, targets);
            assert_eq!(cached.speed, 123.75_f64.to_bits());
            assert_eq!(cached.speed_text.as_deref(), Some("123"));
            assert_eq!(cached.speed_hand.as_deref(), Some("123.75"));
            assert_eq!(cached.mq_gauge.as_deref(), Some("1111110000000000000"));
        }
        // A repeated frame keeps the applied strings and does not dirty paint.
        crate::ui_tree::get_mut(&mut world, tree)
            .unwrap()
            .paint_dirty = false;
        apply_speed(&mut world, tree, targets, 123.75).unwrap();
        assert!(!crate::ui_tree::get(&world, tree).unwrap().paint_dirty);
        // A later historical/HUD write is repaired from the cached raw speed.
        {
            let mut tree_ref = crate::ui_tree::get_mut(&mut world, tree).unwrap();
            tree_ref
                .nodes
                .get_mut(&2)
                .unwrap()
                .attrs
                .insert("text".into(), "050".into());
            tree_ref
                .nodes
                .get_mut(&4)
                .unwrap()
                .attrs
                .insert("text".into(), "0000000000000000000".into());
            tree_ref.paint_dirty = false;
        }
        apply_speed(&mut world, tree, targets, 123.75).unwrap();
        {
            let state = crate::ui_tree::get(&world, tree).unwrap();
            assert!(state.paint_dirty);
            assert_eq!(state.nodes[&2].a("text"), Some("123"));
            assert_eq!(state.nodes[&4].a("text"), Some("1111110000000000000"));
        }
        // A changed speed formats and replaces the cached parameters.
        crate::ui_tree::get_mut(&mut world, tree)
            .unwrap()
            .paint_dirty = false;
        apply_speed(&mut world, tree, targets, 200.5).unwrap();
        {
            let state = crate::ui_tree::get(&world, tree).unwrap();
            assert!(state.paint_dirty);
            assert_eq!(state.nodes[&2].a("text"), Some("200"));
            assert_eq!(state.nodes[&3].a("defaultVal"), Some("200.5"));
            assert_eq!(state.nodes[&4].a("text"), Some("1111111111000000000"));
            let cached = world
                .get_resource::<SpeedCache>()
                .unwrap()
                .trees
                .get(&tree)
                .unwrap();
            assert_eq!(cached.speed, 200.5_f64.to_bits());
            assert_eq!(cached.speed_text.as_deref(), Some("200"));
        }
        crate::ui_tree::remove(&mut world, tree).unwrap();
        assert!(world.get_resource::<SpeedCache>().unwrap().trees.is_empty());
    }
}
