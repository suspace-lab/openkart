//! Host bindings for compiled CPU scenes. Presentation and session validation
//! stay in the renderer's existing world.
pub(crate) use openkart_race_core::scene::*;
pub(crate) mod bank;
pub(crate) mod callbacks;
mod track_projection;
#[derive(Resource, Default)]
pub(crate) struct Banks(BTreeMap<(u32, u32), BankEntry>);

struct BankEntry {
    owner: bank::Shared,
    track: Option<track_projection::TrackScene>,
}

impl Banks {
    fn insert_entry(&mut self, session: u32, scene: u32, entry: BankEntry) {
        self.0.insert((session, scene), entry);
    }

    #[cfg(test)]
    pub(crate) fn insert(&mut self, session: u32, scene: u32, owner: bank::Shared) {
        self.insert_entry(session, scene, BankEntry { owner, track: None });
    }

    pub(crate) fn get(&self, session: u32, scene: u32) -> Option<bank::Shared> {
        self.0.get(&(session, scene)).map(|entry| entry.owner.clone())
    }
}
pub(crate) fn shared_bank(world: &World, session: u32, scene: u32) -> Option<bank::Shared> {
    world
        .get_resource::<Banks>()
        .and_then(|banks| banks.get(session, scene))
}
pub(crate) fn release_bank(world: &mut World, session: u32, scene: u32) {
    if let Some(mut banks) = world.get_resource_mut::<Banks>() {
        banks.0.remove(&(session, scene));
    }
    bank::drain_retired(world);
}

pub fn clear(world: &mut World, session: u32) {
    if let Some(mut banks) = world.get_resource_mut::<Banks>() {
        banks.0.retain(|(owner, _), _| *owner != session);
    }
    bank::drain_retired(world);
}
use crate::asset_resources::{AssetGraph, ResourceAsset};
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::{Resource, World};
use openkart_simulation::app_runtime as core;
use serde_json::{json, Value};
use std::collections::BTreeMap;
type R<T> = Result<T, &'static str>;

pub(crate) fn sample_track_motion(
    world: &mut World,
    graph: &AssetGraph,
    roots: &[u32],
    ages: &[f64],
) -> R<Vec<f64>> {
    let active = world
        .get_resource::<crate::simulation::Owner>()
        .is_some_and(|owner| owner.active);
    openkart_race_core::scene::sample_track_motion(world, active, graph, roots, ages)
}

pub fn create(
    world: &mut World,
    session: u32,
    asset: &ResourceAsset,
    roots: &[u32],
) -> Result<String, RuntimeError> {
    crate::simulation::validate(world, session)?;
    let compiled = compile(&asset.graph, roots).map_err(|e| RuntimeError::message(e))?;
    let bank = bank::Bank::new(&asset.graph, &compiled.nodes).map_err(RuntimeError::message)?;
    let scene = compiled.install(world).map_err(RuntimeError::message)?;
    #[derive(serde::Serialize)]
    struct InstalledScene<'a> {
        counts: Value,
        nodes: Vec<SceneBinding<'a>>,
        scene: u32,
    }
    let [nodes, children, controllers, keys, planes] = compiled.counts;
    let result = serde_json::to_string(&InstalledScene {
        counts: json!({
            "nodes": nodes, "children": children, "controllers": controllers,
            "keys": keys, "planes": planes,
        }),
        nodes: (0..nodes)
            .map(|i| compiled.binding(i, Some(compiled.ranges[i])))
            .collect(),
        scene,
    })
    .map_err(|_| RuntimeError::message("Raw scene manifest serialization"));
    if result.is_ok() {
        use track_projection::{Role, TrackScene};
        let role = if asset.graph.root["nativeTrackVisualOnly"] == true {
            Some(Role::Visual)
        } else {
            asset.graph.root_course().map(|_| Role::Authority)
        };
        let track = role.map(|role| {
            let nodes = compiled
                .objects
                .iter()
                .copied()
                .zip(compiled.nodes.iter().map(|node| node.parent));
            TrackScene::new(role, nodes)
        });
        let owner = bank::create(world, bank);
        world.init_resource::<Banks>();
        world
            .resource_mut::<Banks>()
            .insert_entry(session, scene, BankEntry { owner, track });
    } else {
        core::scenes::dispose(world, scene);
    }
    result
}
/// Read projection identities from the scenes already installed in this session.
pub(crate) fn track_projection_json(
    world: &World,
    session: u32,
    authority: u32,
    visual: Option<u32>,
    input: &str,
) -> Result<String, RuntimeError> {
    use track_projection::{Role, TrackProjectionPlan};
    crate::simulation::validate(world, session)?;
    let plan: TrackProjectionPlan = serde_json::from_str(input)
        .map_err(|err| RuntimeError::message(&format!("Invalid track projection plan: {err}")))?;
    let track = |scene, role, message| {
        if world
            .get_resource::<core::SceneIndex>()
            .and_then(|index| index.entity(scene))
            .is_none()
        {
            return Err(RuntimeError::message(message));
        }
        world.get_resource::<Banks>()
            .and_then(|banks| banks.0.get(&(session, scene)))
            .and_then(|entry| entry.track.as_ref())
            .filter(|track| track.role == role)
            .ok_or_else(|| RuntimeError::message(message))
    };
    let authority = track(
        authority, Role::Authority, "Track projection authority scene is unavailable.",
    )?;
    let result = if let Some(visual) = visual {
        let visual = track(visual, Role::Visual, "Track projection visual scene is unavailable.")?;
        serde_json::to_string(&plan.bindings(authority, visual).map_err(RuntimeError::message)?)
    } else {
        serde_json::to_string(&plan.roots(authority))
    };
    result.map_err(|_| RuntimeError::message("Track projection plan serialization"))
}
// Optimization note (raw-scene-compat-buffers): retain the existing arena layout,
// authored f64 multiply order and original f32 key words for exact host behavior.
// A direct constructor/packed arena may remove intermediate Rust vectors;
// gain NOT_MEASURED. Require independent matrix/PRS/billboard/collision/query,
// growth, failed-load rollback, shared GPU borrowing and disposal A/B first.

fn with_scene_owner<T>(
    world: &mut World,
    scene: u32,
    body: impl FnOnce(&mut core::SceneInstance<'_>) -> R<T>,
) -> R<T> {
    let entity = world
        .get_resource::<core::SceneIndex>()
        .and_then(|index| index.entity(scene))
        .ok_or("Stale scene")?;
    let mut columns = world
        .get_mut::<core::SceneColumns>(entity)
        .ok_or("Stale scene")?;
    body(&mut columns.instance())
}
fn scene_span(world: &World, scene: u32, count: usize) -> bool {
    let Some(entity) = world
        .get_resource::<core::SceneIndex>()
        .and_then(|index| index.entity(scene))
    else {
        return false;
    };
    let Some(columns) = world.get::<core::SceneColumns>(entity) else {
        return false;
    };
    columns.matrix((count - 1) as u32).is_some() && columns.matrix(count as u32).is_none()
}
/// Both buffers are overwritten before use and stay out of race checkpoints.
#[derive(Default)]
pub(crate) struct SceneScratch {
    enabled: Vec<f64>,
    events: Vec<u32>,
}

/// Existing scene arena query/control boundary used before GPU source adoption.
/// values prefix [nodeCount,node,time,arg], followed by optional scale/parent.
pub fn access(
    world: &mut World,
    session: u32,
    scene: u32,
    op: u32,
    values: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    access_with_scratch(
        world,
        session,
        scene,
        op,
        values,
        &mut SceneScratch::default(),
    )
}

pub(crate) fn access_with_scratch(
    world: &mut World,
    session: u32,
    scene: u32,
    op: u32,
    values: &[f64],
    scratch: &mut SceneScratch,
) -> Result<Vec<f64>, RuntimeError> {
    crate::simulation::validate(world, session)?;
    if op == 15 {
        release_bank(world, session, scene);
        return Ok(vec![]);
    }
    let bank = shared_bank(world, session, scene);
    if op == 16 {
        let Some(bank) = &bank else {
            return Ok(vec![0., 0., 0., 0.]);
        };
        let counts = bank.counts();
        return Ok(vec![
            1.,
            counts[0] as f64,
            counts[1] as f64,
            counts[2] as f64,
        ]);
    }

    let mut run = |world: &mut World, mut bank_state: Option<&mut bank::BankState>| {
        if values.len() < 4 || values.iter().any(|v| !v.is_finite()) {
            return Err("Raw scene access values");
        }
        let count = values[0] as usize;
        let node = values[1] as usize;
        if op == 20 {
            if values[0] != count as f64
                || values[1] != node as f64
                || count == 0
                || node > count
                || !scene_span(world, scene, count)
            {
                return Err("Raw presentation owner shape");
            }
            bank_state
                .as_deref_mut()
                .ok_or("Raw scene presentation bank missing")?
                .bank
                .presentation
                .set(node, &values[4..])?;
            return Ok(vec![]);
        }

        let time = values[2];
        let arg = values[3];
        if count == 0
            || count > 20000
            || values[0] != count as f64
            || node >= count
            || values[1] != node as f64
            || !scene_span(world, scene, count)
        {
            return Err("Raw scene access shape");
        }
        match op {
            18 => with_scene_owner(world, scene, |instance| {
                // Explicit refresh only republishes existing Object3D locals.
                // It must not mutate authored serialization or client history.
                instance.graphics_refresh(count, None)?;
                Ok(vec![])
            }),
            19 => {
                let writer = arg as u32;
                if values.len() != 20 || arg != writer as f64 {
                    return Err("Raw scene local pose shape");
                }
                // ReEnchant sets each root's scale before the next hierarchy
                // update. The root pose belongs to this scene
                // instance. Its descendants still sample their authored PRS.
                with_scene_owner(world, scene, |instance| {
                    let pose = core::ScenePose::Local(values[4..20].try_into().unwrap());
                    instance.pose_override(writer, node, Some(pose))?;
                    // Explicit-camera playback also refreshes the current locals
                    // immediately after sampling the frame.
                    instance.local(node * 16, 16, Some(&values[4..20]))?;
                    Ok(vec![])
                })
            }
            17 => bank_state
                .as_deref()
                .ok_or("Raw scene bank missing")?
                .bank
                .diagnostic(node),
            0 => with_scene_owner(world, scene, |instance| {
                Ok(instance
                    .client_matrix(node as u32)
                    .ok_or("Stale raw scene node")?
                    .to_vec())
            }),
            1 => with_scene_owner(world, scene, |instance| {
                Ok(instance.sample(node as u32, time)?.to_vec())
            }),
            2 => with_scene_owner(world, scene, |instance| instance.bounds(node * 7, 7, None)),
            9 => with_scene_owner(world, scene, |instance| {
                instance.update_bounds()?;
                Ok(vec![])
            }),
            3..=6 => {
                with_scene_owner(world, scene, |instance| {
                    let ids = instance.meta(count * 3, count, None)?;
                    let mut states = instance.states(0, count * 10, None)?;
                    for i in 0..count {
                        if ids[i] < 0. {
                            continue;
                        }
                        let row = instance.prs(ids[i] as usize * 32, 32, None)?;
                        let state = &mut states[i * 10..i * 10 + 10];
                        let authored = if values.len() == 4 + count * 2 {
                            [values[4 + i * 2], values[5 + i * 2]]
                        } else if row[13] >= 0. {
                            [row[16], row[17]]
                        } else if row[8] >= 0. {
                            [row[11], row[12]]
                        } else {
                            [row[6], row[7]]
                        };
                        let range = if op == 6 && !(state[6] == 0. && state[7] == 0.) {
                            [state[6], state[7]]
                        } else {
                            authored
                        };

                        match op {
                            3 => {
                                state[0] = core::number_word(time) as f64;
                                state[1] = 0.;
                                state[2] = 0.;
                                state[3] = 1.;
                                state[5] = 0.;
                                state[9] = 0.;
                            }
                            4 => {
                                state[0] = core::number_word(time) as f64;
                                state[1] = 0.;
                                state[2] = 0.;
                                state[9] = 0.;
                                state[6] = range[0];
                                state[7] = range[1];
                                state[3] = 1.;
                                let duration = core::number_word(arg);
                                if duration != 0 && range[1] != 0. {
                                    let length = core::number_word(
                                        ((range[1] as u32).wrapping_sub(range[0] as u32) as f32
                                            * row[1] as f32)
                                            as f64,
                                    ) as f32;
                                    state[3] = (length / duration as f32) as f64;
                                }
                            }
                            5 => {
                                state[4] = core::number_word(arg) as f64;
                                state[8] = 1.;
                            }
                            6 => {
                                state[5] = core::controller_time(
                                    &row[..3],
                                    state,
                                    core::number_word(time),
                                    range[0],
                                    range[1],
                                )?;
                                state[9] = 1.;
                            }
                            _ => unreachable!(),
                        }
                    }
                    instance.states(0, count * 10, Some(&states))?;
                    if op == 3 {
                        instance.flags(count, count, Some(&vec![1.; count]))?;
                    }
                    Ok(())
                })?;
                if let Some(bank) = bank_state.as_deref_mut() {
                    bank.command(op - 3, core::number_word(time), arg)?;
                }
                Ok(vec![])
            }
            7 => {
                if values.len() != 20 {
                    return Err("Raw scene scale shape");
                }
                with_scene_owner(world, scene, |instance| {
                    let prs = instance.meta(count * 3 + node, 1, None)?[0];
                    if prs >= 0. {
                        return Err("Raw controlled node scale");
                    }
                    instance.serialized(node * 16, 16, Some(&values[4..20]))?;
                    let parents = instance.meta(0, count, None)?;
                    instance.flags(count + node, 1, Some(&[1.]))?;
                    instance.flags(3 * count + node, 1, Some(&[1.]))?;
                    let mut p = parents[node];
                    while p >= 0. {
                        instance.flags(4 * count + p as usize, 1, Some(&[1.]))?;
                        p = parents[p as usize];
                    }
                    Ok(vec![])
                })
            }
            8 => {
                if values.len() != 20 && values.len() != 36 && values.len() != 40 {
                    return Err("Raw scene hierarchy values");
                }
                let parent: [f64; 16] = values[4..20].try_into().unwrap();
                let mut input = core::SceneFrameInput {
                    time,
                    force_hierarchy: arg,
                    camera_available: values.len() >= 36,
                    cull_camera: values.len() == 40,
                    occlusion: 1.,
                    client_parent: [
                        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
                    ],
                    graphics_parent: parent,
                    billboard_camera: [[0.; 3]; 4],
                    camera_world: [0.; 16],
                    frustum: [0.; 4],
                    eye: [0.; 3],
                };
                if values.len() >= 36 {
                    let camera: [f64; 16] = values[20..36].try_into().unwrap();
                    let basis = core::matrix_multiply(core::matrix_inverse(parent), camera);
                    for c in 0..3 {
                        let offset = c * 4;
                        let length = (basis[offset] * basis[offset]
                            + basis[offset + 1] * basis[offset + 1]
                            + basis[offset + 2] * basis[offset + 2])
                            .sqrt();
                        for r in 0..3 {
                            input.billboard_camera[c][r] =
                                basis[offset + r] * (1. / if length == 0. { 1. } else { length });
                        }
                    }
                    input.billboard_camera[3].copy_from_slice(&basis[12..15]);
                    input.camera_world = camera;
                    input.eye.copy_from_slice(&camera[12..15]);
                    if values.len() == 40 {
                        input.frustum.copy_from_slice(&values[36..40]);
                    }
                }
                let SceneScratch { enabled, events } = &mut *scratch;
                let collect = bank_state.is_some();
                if let Some(bank) = bank_state.as_deref_mut() {
                    bank.enabled_into(core::number_word(time), true, enabled)?;
                }
                with_scene_owner(world, scene, |instance| {
                    instance.prepare_frame(count, collect.then_some(enabled.as_slice()), &input)?;
                    let mut step = instance.hierarchy();
                    // PARITY-LOCK(raw-scene-billboard-number-port): V8 trig stays.
                    // The owner stays borrowed; Math.acos/sin/cos does not reenter.
                    while step.status == 3 {
                        let request = step.billboard.ok_or("Map hierarchy failed")?;
                        let angle = angle_acos(request[0]);
                        let heading = if request[2] == 3. {
                            if request[1] != 0. {
                                1.570796012878418 - angle
                            } else {
                                angle + 1.570796012878418
                            }
                        } else {
                            angle
                        };
                        step = instance.continue_hierarchy([
                            crate::process_fx::angle_cos(heading),
                            crate::process_fx::angle_sin(heading),
                        ]);
                    }
                    if step.status != 0 {
                        return Err("Map hierarchy failed");
                    }
                    if instance.cull_collect(None, collect.then_some(&mut *events))? != 0 {
                        return Err("Raw scene callback collection");
                    }
                    Ok(())
                })?;
                if let Some(bank) = bank_state.as_deref_mut() {
                    for &event in events.iter() {
                        bank.sample(
                            (event >> 1) as usize,
                            event & 1 != 0,
                            core::number_word(time),
                        )?;
                    }
                }
                Ok(vec![])
            }
            _ => Err("Unknown raw scene resource operation"),
        }
    };
    let result = if let Some(owner) = bank.as_ref().filter(|_| matches!(op, 3..=6 | 8 | 17 | 20)) {
        bank::cold_scope(world, owner, |world, state| run(world, Some(state)))
            .and_then(|value| value)
    } else {
        run(world, None)
    }
    .map_err(RuntimeError::message);
    #[cfg(feature = "desktop")]
    if result.is_ok() && matches!(op, 3..=6 | 8) {
        if let Some(owner) = &bank {
            let views = world
                .get_resource::<crate::views::Handles>()
                .map(|models| models.models.keys().copied().collect::<Vec<_>>())
                .unwrap_or_default();
            for view in views {
                if !crate::world_scene::get_model(world, view).is_some_and(|model| {
                    model.instance.sources.iter().any(|source| {
                        source
                            .bank
                            .as_ref()
                            .is_some_and(|binding| std::sync::Arc::ptr_eq(owner, &binding.owner))
                    })
                }) {
                    continue;
                }
                crate::world_scene::preparation::run(world, view, |model, scenes| {
                    for source in &model.instance.sources {
                        if let Some(binding) = &source.bank {
                            if std::sync::Arc::ptr_eq(owner, &binding.owner) {
                                binding.publish_all(
                                    &mut scenes.banks,
                                    &mut model.instance.geometries,
                                    &mut model.instance.materials,
                                )?;
                            }
                        }
                    }
                    Ok::<_, &'static str>(())
                })?;
            }
        }
    }
    result
}

pub(crate) use crate::number_math::acos as angle_acos;
#[cfg(test)]
mod track_projection_tests {
    use super::*;

    // One track root and three authored elements with preorder [2, 3, 4].
    fn course() -> ResourceAsset {
        let mut bytes = Vec::new();
        let mut object = |stamp: u32, id: u16, data: &[u8]| {
            bytes.extend(0x47aa_u16.to_le_bytes());
            bytes.extend(stamp.to_le_bytes());
            bytes.extend(id.to_le_bytes());
            bytes.extend(0_u32.to_le_bytes());
            bytes.extend(data);
        };
        let core = [0; 15 * 4 + 6 * 4 + 1 + 4 + 6 * 4 + 4 + 1 + 12];
        object(0x28f90598, 1, &[]);
        object(0x0e07033c, 2, &2_u32.to_le_bytes());
        for id in [3, 4] {
            let leaf = [0_u32.to_le_bytes().as_slice(), &core].concat();
            object(0x0e07033c, id, &leaf);
        }
        bytes.extend(core);
        bytes.extend(0_u32.to_le_bytes()); // No track objects.
        ResourceAsset::new("track", &bytes).unwrap()
    }

    #[test]
    fn scene_steps_overwrite_and_reuse_frame_buffers() {
        let mut world = World::new();
        let session = 1;
        world.insert_resource(crate::simulation::Owner {
            generation: session,
            active: true,
            ..Default::default()
        });
        let manifest: Value =
            serde_json::from_str(&create(&mut world, session, &course(), &[]).unwrap()).unwrap();
        let scene = manifest["scene"].as_u64().unwrap() as u32;
        let count = manifest["counts"]["nodes"].as_u64().unwrap() as usize;
        let mut packet = [0.; 20];
        packet[0] = count as f64;
        for i in 0..4 {
            packet[4 + i * 5] = 1.;
        }
        let mut scratch = SceneScratch {
            enabled: vec![f64::NAN; count],
            events: vec![u32::MAX; count * 2],
        };
        let buffers = (scratch.enabled.as_ptr(), scratch.events.as_ptr());
        for time in [0., 16.] {
            packet[2] = time;
            access_with_scratch(&mut world, session, scene, 8, &packet, &mut scratch).unwrap();
            assert_eq!(scratch.enabled.len(), count);
            assert!(scratch.enabled.iter().all(|flag| flag.is_finite()));
            assert!(!scratch.events.contains(&u32::MAX));
            assert_eq!((scratch.enabled.as_ptr(), scratch.events.as_ptr()), buffers);
        }
        access(&mut world, session, scene, 15, &[]).unwrap();
        core::scenes::dispose(&mut world, scene);
    }

    #[test]
    fn projection_uses_installed_indices_after_exclusion_and_rejects_stale_scene_roles() {
        let mut world = World::new();
        let session = 1;
        world.insert_resource(crate::simulation::Owner {
            generation: session,
            active: true,
            ..Default::default()
        });
        let source = course();
        let install = |world: &mut World, asset| {
            let manifest: Value =
                serde_json::from_str(&create(world, session, asset, &[]).unwrap()).unwrap();
            manifest["scene"].as_u64().unwrap() as u32
        };
        let authority = install(&mut world, &source);
        let plan =
            json!({"roots":[[3,4]],"exclude":[3],"retain":[3,4],"mirror":[[4,4]]}).to_string();
        let roots = track_projection_json(&world, session, authority, None, &plan).unwrap();
        let roots: Value = serde_json::from_str(&roots).unwrap();
        assert_eq!(roots, json!({"roots":[],"exclude":[3]}));

        let options = json!({
            "trackVisualOnly":true,"roots":[2],"excludedSubtrees":roots["exclude"],
            "invisible":[],"matrixOnly":[],"poses":[],"alpha":[],"z":[]
        });
        let variant = source.scene_variant(&options.to_string()).unwrap();
        let visual = install(&mut world, &variant);
        let bindings =
            track_projection_json(&world, session, authority, Some(visual), &plan).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&bindings).unwrap(),
            json!({"mirror":[[2,1]],"retain":[1]})
        );

        assert!(
            track_projection_json(&world, session + 1, authority, Some(visual), &plan).is_err()
        );
        assert!(track_projection_json(&world, session, visual, None, &plan).is_err());
        assert!(track_projection_json(&world, session, authority, Some(authority), &plan).is_err());
        access(&mut world, session, visual, 15, &[]).unwrap();
        assert!(track_projection_json(&world, session, authority, Some(visual), &plan).is_err());
        core::scenes::dispose(&mut world, visual);
        core::scenes::dispose(&mut world, authority);
    }
}
