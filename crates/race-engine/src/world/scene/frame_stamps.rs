use super::frame_update::{publication_matrix, publication_visible, source_presentation};
use super::*;

pub(super) fn publish_draws(
    model: &mut ModelParts<'_, impl AssetAccess>,
    scenes: &mut preparation::Scenes<'_, '_, '_>,
    time: f64,
    projection: [f64; 16],
    view: [f64; 16],
    camera_world: [f64; 16],
    visibles: &[Vec<bool>],
) -> Result<(), &'static str> {
    for index in 0..model.instance.draws.len() {
        let draw = &model.instance.draws[index];
        let state = source_presentation(
            &model.instance.sources,
            &model.instance.actors,
            &model.instance.attachments,
            scenes,
            draw.source.ordinal(model.instance.sources.len()),
            draw.node,
        )?;
        model.instance.presentation_materials.apply(
            &mut model.instance.materials,
            &mut model.instance.draws,
            index,
            state,
        );
    }
    #[cfg(feature = "diagnostics")]
    let _draw_trace = crate::diagnostics::span(25);
    model
        .view
        .draw_world
        .resize(model.instance.draws.len(), [0.; 16]);
    model
        .view
        .draw_client
        .resize(model.instance.draws.len(), [0.; 16]);
    model
        .view
        .uniforms
        .resize(model.instance.draws.len() * 64, 0.);
    model
        .view
        .toon_tints
        .resize(model.instance.draws.len(), [0.; 4]);
    model.view.keys.resize(model.instance.draws.len(), 0.);
    model.view.flips.resize(model.instance.draws.len(), false);
    model
        .view
        .coating_world
        .resize(model.instance.draws.len(), ident());
    // Every HUD view follows Renderer.render's projected depth order. Authored
    // panel cameras can face +Z; the world's -view-Z key reverses their layers
    // and lets transparent, depth-writing foregrounds erase the background.
    let classic_clip = model
        .instance
        .role
        .is_hud_scene()
        .then(|| core::matrix_multiply(projection, view));
    if model.instance.role.is_hud_scene() {
        model
            .view
            .classic_keys
            .resize(model.instance.draws.len(), 0.);
    }
    model.view.order.clear();
    let sources = &model.instance.sources;
    let mut authority_masks = None;
    for projection in sources
        .iter()
        .filter_map(|source| source.track_projection.as_ref())
    {
        let masks = authority_masks.get_or_insert_with(|| vec![None; sources.len()]);
        masks[projection.authority] = Some(&projection.retained);
    }
    for (i, draw) in model.instance.draws.iter().enumerate() {
        let material_source = draw.source.ordinal(sources.len());
        if authority_masks
            .as_ref()
            .and_then(|masks| masks.get(material_source))
            .is_some_and(|mask| mask.is_some_and(|retained| !retained.contains(&draw.node)))
        {
            continue;
        }
        let draw_projection = sources
            .get(material_source)
            .and_then(|source| source.track_projection.as_ref());
        if draw_projection.is_some_and(|projection| projection.suppressed.contains(&draw.node)) {
            continue;
        }
        let mirror = draw_projection.and_then(|projection| {
            projection.mirrored[draw.node].map(|node| (projection.authority, node))
        });
        let (pose_source, pose_node) = mirror.unwrap_or((material_source, draw.node));
        let marker = draw.hud_marker.map(|i| &model.instance.hud_markers[i]);
        if let Some(coating) = &model.instance.materials[draw.material].coating {
            if coating[9] >= 0. && coating[11] >= 0. {
                let entity = *model
                    .instance
                    .actors
                    .get(coating[9] as usize)
                    .ok_or("Coating matrix actor")?;
                let actor = scenes.actor(entity)?;
                let visible = actor
                    .visible
                    .get(coating[11] as usize)
                    .ok_or("Coating body visibility node")?;
                if !*visible {
                    continue;
                }
            }
        }

        if marker.is_some_and(|m| !m.visible)
            || !publication_visible(
                model.instance.sources.len(),
                &model.instance.actors,
                scenes,
                visibles,
                pose_source,
                pose_node,
            )?
        {
            continue;
        }
        let mut matrix = publication_matrix(
            &model.instance.sources,
            &model.instance.actors,
            scenes,
            pose_source,
            pose_node,
        )?;
        if let Some(marker) = marker {
            let original = publication_matrix(
                &model.instance.sources,
                &model.instance.actors,
                scenes,
                draw.source.ordinal(model.instance.sources.len()),
                marker.root,
            )?;
            matrix = if draw.node == marker.root {
                marker.matrix
            } else {
                core::matrix_multiply(
                    core::matrix_multiply(marker.matrix, core::matrix_inverse(original)),
                    matrix,
                )
            };
        }
        if model.instance.materials[draw.material].values[26] == 5. {
            if let Some(sprite) = model.instance.sources
                [draw.source.scene().ok_or("Sprite draw scene source")?]
            .sprite_world
            {
                matrix = sprite.for_camera(&camera_world);
            }
        }
        model.view.draw_world[i] = matrix;
        if model.instance.materials[draw.material].values[26] == 1. {
            if draw.source.scene().is_some() {
                model.view.draw_client[i] = scenes
                    .client_matrix(model.instance.sources[pose_source].scene, pose_node as u32)
                    .ok_or("M2 toon client matrix owner missing")?;
            }
        }
        model.view.flips[i] = model.instance.materials[draw.material].values[26] != 5.
            && (matrix[0] * (matrix[5] * matrix[10] - matrix[6] * matrix[9])
                - matrix[4] * (matrix[1] * matrix[10] - matrix[2] * matrix[9])
                + matrix[8] * (matrix[1] * matrix[6] - matrix[2] * matrix[5])
                < 0.);
        let panel = sources
            .get(material_source)
            .and_then(|s| s.item_camera.as_ref());
        let (projection, view) = match panel {
            Some(p) => (p.camera.projection, p.camera.view),
            None => (projection, view),
        };
        let mv = core::matrix_multiply(view, matrix);
        model.view.toon_tints[i] = model
            .instance
            .presentation_materials
            .toon_tint(draw.material)
            .unwrap_or([0.; 4])
            .map(|v| v as f32);
        let m = &model.instance.materials[draw.material].values;
        let u = &mut model.view.uniforms[i * 64..i * 64 + 64];
        for j in 0..16 {
            u[j] = projection[j] as f32;
            u[16 + j] = mv[j] as f32;
        }
        u[32..36].copy_from_slice(&std::array::from_fn::<_, 4, _>(|j| m[10 + j] as f32));
        if let Some(tint) = marker.and_then(|m| m.tint) {
            u[32] = ((tint >> 16) & 255) as f32 / 255.;
            u[33] = ((tint >> 8) & 255) as f32 / 255.;
            u[34] = (tint & 255) as f32 / 255.;
        }
        u[36..40].copy_from_slice(&[m[15] as f32, m[16] as f32, m[17] as f32, m[18] as f32]);
        u[40..44].copy_from_slice(&[m[19] as f32, m[1] as f32, m[2] as f32, m[3] as f32]);
        u[44..48].copy_from_slice(&[m[4] as f32, m[5] as f32, m[6] as f32, m[8] as f32]);
        u[48..52].copy_from_slice(&[
            m[7] as f32,
            m[14] as f32,
            m[9] as f32,
            if m[20] == 0. { 1. } else { 0. },
        ]);
        u[60] = m[26] as f32;
        u[61] = m[28] as f32;
        u[62] = m[29] as f32;
        u[63] = if m[30] < 0. { -m[30] as f32 } else { 0.3 };
        let fog = if m[30] > 0.
            || model
                .instance
                .sources
                .get(draw.source.ordinal(model.instance.sources.len()))
                .is_some_and(|s| s.sky)
        {
            [0.; 7]
        } else {
            model.instance.fog
        };
        u[52..56].copy_from_slice(&[fog[1] as f32, fog[2] as f32, fog[3] as f32, fog[0] as f32]);
        u[56..60].copy_from_slice(&[fog[4] as f32, fog[5] as f32, fog[6] as f32, 0.]);
        let sort_matrix = if marker.is_some() || mirror.is_some() {
            matrix
        } else {
            publication_matrix(
                &model.instance.sources,
                &model.instance.actors,
                scenes,
                draw.source.ordinal(model.instance.sources.len()),
                draw.sort_node,
            )?
        };
        let sort: &[f64] = &sort_matrix;
        let vx = view.map(|v| v as f32);
        let depth = ((sort[12] as f32 * vx[2] + sort[14] as f32 * vx[10])
            + sort[13] as f32 * vx[6])
            + vx[14];
        if let Some(clip) = &classic_clip {
            let [x, y, z] = [matrix[12], matrix[13], matrix[14]];
            let reciprocal = 1. / (clip[3] * x + clip[7] * y + clip[11] * z + clip[15]);
            model.view.classic_keys[i] =
                (clip[2] * x + clip[6] * y + clip[10] * z + clip[14]) * reciprocal;
        }
        model.view.keys[i] = if panel.is_some() {
            // Panel cameras face +Z, unlike the follow camera.
            depth + draw.bias
        } else if [3., 4., 5., 6.].contains(&m[26]) {
            draw.bias
        } else {
            draw.bias - depth + draw.key_offset
        };
        if model
            .instance
            .events
            .as_ref()
            .is_none_or(|events| events.includes_draw(draw.source))
        {
            model.view.order.push(i);
        }
    }
    let drift_track_layer = |draw: &super::Draw| {
        model.instance.drift_pbr.is_some()
            && matches!(model.instance.materials[draw.material].values[26], 8. | 9.)
    };
    let drift_decal = |draw: &super::Draw| {
        model.instance.drift_pbr.as_ref().is_some_and(|config| {
            config
                .material_maps
                .get(draw.material)
                .is_some_and(|slots| slots.depth_bias)
        })
    };
    let event_order = events_owner::DrawOrder::from_visible(model.instance, &model.view.order);
    // Stable source order for opaque; original descending f32 depth key for blend.
    model.view.order.sort_by(|a, b| {
        let a_draw = &model.instance.draws[*a];
        let authored = || {
            event_order.as_ref().map_or_else(
                || a.cmp(b),
                |order| {
                    order
                        .key(a_draw, *a)
                        .cmp(&order.key(&model.instance.draws[*b], *b))
                },
            )
        };
        if model.instance.role.is_hud_scene() {
            let b_draw = &model.instance.draws[*b];
            return a_draw
                .transparent
                .cmp(&b_draw.transparent)
                .then_with(|| {
                    if a_draw.transparent {
                        draw_depth_order(model.view.classic_keys[*b], model.view.classic_keys[*a])
                    } else {
                        a_draw.material.cmp(&b_draw.material).then_with(|| {
                            draw_depth_order(
                                model.view.classic_keys[*a],
                                model.view.classic_keys[*b],
                            )
                        })
                    }
                })
                .then_with(authored);
        }
        let b_draw = &model.instance.draws[*b];
        let a_sky = model
            .instance
            .sources
            .get(a_draw.source.ordinal(model.instance.sources.len()))
            .is_some_and(|s| s.sky);
        let b_sky = model
            .instance
            .sources
            .get(b_draw.source.ordinal(model.instance.sources.len()))
            .is_some_and(|s| s.sky);
        b_sky
            .cmp(&a_sky)
            .then(a_draw.transparent.cmp(&b_draw.transparent))
            .then_with(|| {
                if a_draw.transparent {
                    compare_transparent(
                        drift_track_layer(a_draw),
                        drift_track_layer(b_draw),
                        a_draw.phase,
                        b_draw.phase,
                        model.view.keys[*a],
                        model.view.keys[*b],
                    )
                } else {
                    // Paint decals once the opaque pass has established road depth.
                    drift_decal(a_draw).cmp(&drift_decal(b_draw))
                }
            })
            .then_with(authored)
    });
    let mut bound = false;
    for i in &model.view.order {
        let texture = model.instance.materials[model.instance.draws[*i].material].values[0];
        if texture >= 0. {
            bound = true;
        } else if texture == -2. && !bound {
            return Err("Inherited texture has no preceding binding");
        }
    }
    model.view.sealed = true;
    model.view.prepared_time = Some(time);
    // GPU-only output is copied after all callbacks, at the same accepted
    // publication boundary where extraction previously read actor matrices.
    for (i, draw) in model.instance.draws.iter().enumerate() {
        model.view.coating_world[i] =
            if let Some(coating) = &model.instance.materials[draw.material].coating {
                if coating[9] >= 0. {
                    let actor = scenes.actor(
                        *model
                            .instance
                            .actors
                            .get(coating[9] as usize)
                            .ok_or("Coating matrix actor")?,
                    )?;
                    *actor
                        .matrices
                        .get(coating[10] as usize)
                        .ok_or("Coating matrix source node")?
                } else {
                    model.view.draw_world[i]
                }
            } else {
                model.view.draw_world[i]
            };
    }
    if model.instance.presentation_materials.publish_bindings() {
        model.view.resource_generation = model.view.resource_generation.wrapping_add(1);
    }
    model.view.output_shape = model.native_output_shape();
    let next = content_stamp(model.instance);
    model.view.retained_domains = model
        .view
        .sealed_content
        .map(|previous| previous.unchanged(next))
        .unwrap_or(crate::gpu_publication::Domains::NONE);
    model.view.sealed_content = Some(next);
    model.view.revision = model.view.revision.wrapping_add(1);
    Ok(())
}
fn mix_stamp(acc: u64, value: u64) -> u64 {
    acc.wrapping_mul(0x100000001b3) ^ value
}
fn geometry_stamp(geometries: &[Geometry]) -> Option<u64> {
    let mut acc = mix_stamp(0xcbf29ce484222325, geometries.len() as u64);
    for geometry in geometries {
        acc = mix_stamp(acc, geometry.vertices.revision()?);
        acc = mix_stamp(acc, geometry.normals.revision()?);
        acc = mix_stamp(acc, geometry.indices.revision()?);
        if let Some(skin) = &geometry.skin {
            acc = mix_stamp(acc, skin.rest.revision()?);
        }
    }
    Some(acc)
}
fn palette_stamp(geometries: &[Geometry]) -> Option<u64> {
    let mut acc = 0xcbf29ce484222325u64;
    let mut skins = 0u64;
    for geometry in geometries {
        if let Some(skin) = &geometry.skin {
            skins += 1;
            acc = mix_stamp(acc, skin.palette.revision()?);
        }
    }
    Some(mix_stamp(acc, skins))
}
fn texture_stamp(instance: &SceneInstance) -> u64 {
    let mut acc = mix_stamp(0xcbf29ce484222325, instance.dynamic_textures.len() as u64);
    for (index, revision) in &instance.dynamic_textures {
        acc = mix_stamp(mix_stamp(acc, *index as u64), *revision);
    }
    acc = mix_stamp(acc, instance.texture_overrides.len() as u64);
    for (index, texture) in &instance.texture_overrides {
        acc = mix_stamp(
            acc,
            mix_stamp(
                *index as u64,
                std::sync::Arc::as_ptr(texture) as usize as u64,
            ),
        );
    }
    acc
}
fn content_stamp(instance: &SceneInstance) -> ContentStamp {
    ContentStamp {
        geometry: geometry_stamp(&instance.geometries),
        palette: palette_stamp(&instance.geometries),
        texture: texture_stamp(instance),
    }
}

fn compare_transparent(
    a_track: bool,
    b_track: bool,
    a_phase: u32,
    b_phase: u32,
    a_key: f32,
    b_key: f32,
) -> std::cmp::Ordering {
    // Track translucency is composited before actor effects at every camera angle.
    b_track
        .cmp(&a_track)
        .then(a_phase.cmp(&b_phase))
        .then_with(|| draw_depth_order(b_key as f64, a_key as f64))
}

#[cfg(test)]
mod drift_sort_tests {
    use super::compare_transparent;
    use std::cmp::Ordering;

    #[test]
    fn track_translucency_precedes_booster_on_both_sides_of_origin() {
        for key in [-1400., 1400.] {
            assert_eq!(
                compare_transparent(true, false, 0, 0, key, 3.5),
                Ordering::Less
            );
        }
        assert_eq!(
            compare_transparent(false, false, 0, 0, -1400., 3.5),
            Ordering::Greater
        );
        assert_eq!(
            compare_transparent(true, true, 0, 0, -1400., 3.5),
            Ordering::Greater
        );
    }
}

#[cfg(test)]
mod track_projection_tests {
    use super::*;

    #[test]
    fn projected_dynamic_draws_follow_authority_pose_and_visibility() {
        let mut world = World::new();
        world.init_resource::<Handles>();
        let view = world
            .spawn((
                Model { session: 1 },
                SceneAssets::default(),
                SceneInstance::default(),
                ViewPacket::default(),
            ))
            .id();
        world.resource_mut::<Handles>().models.insert(9, view);
        let make_scene = |world: &mut World| {
            let graph = std::sync::Arc::new(openkart_resources::AssetGraph {
                root: serde_json::json!({"root":{"$objectValue":1}}),
                objects: [(
                    1,
                    serde_json::json!({
                        "kind":"node","className":"Relement","name":"root",
                        "position":[0.,0.,0.],"scale":[1.,1.,1.],
                        "transform":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]],
                        "serializedBoundsOverride":0.,"cullingTraversalMode":0.,"nodeEnabled":1.,
                        "bounds0":{"min":[0.,0.,0.],"max":[0.,0.,0.]},
                        "slots":[null,null,null,null,null,null,null,null,null,null,null],
                        "children":[]
                    }),
                )]
                .into_iter()
                .collect::<BTreeMap<_, _>>()
                .into(),
                fields: Default::default(),
                base: None,
                road_records: Default::default(),
            });
            crate::asset_core_scene::compile(&graph, &[])
                .unwrap()
                .install(world)
                .unwrap()
        };
        let road = make_scene(&mut world);
        let projected = make_scene(&mut world);
        preparation::run(&mut world, 9, |model, _| -> Result<(), &'static str> {
            let mut parent = ident().to_vec();
            parent.push(0.);
            for scene in [road, projected] {
                source_internal(model, scene, &parent, &[-1., 1., -1., 0., 0.], false)?;
            }
            model.instance.sources[1].track_projection = Some(TrackDrawProjection {
                authority: 0,
                retained: Default::default(),
                mirrored: vec![Some(0)],
                suppressed: Default::default(),
            });
            model.instance.materials.push(Material {
                values: [0.; 32],
                coating: None,
            });
            for source in 0..2 {
                model.instance.draws.push(Draw {
                    source: DrawSource::Scene(source),
                    node: 0,
                    geometry: 0,
                    material: 0,
                    first: 0,
                    count: 3,
                    bias: 0.,
                    key_offset: 0.,
                    sort_node: 0,
                    transparent: false,
                    phase: 0,
                    display_space_effect: false,
                    hud_marker: None,
                });
            }
            Ok(())
        })
        .unwrap();
        for (seconds, visible) in [(1., true), (2., false), (3., true)] {
            let mut pose = ident();
            pose[12] = seconds * 4.25;
            core::scenes::with_instance(&mut world, road, |scene| {
                scene.local(0, 16, Some(&pose))?;
                scene.graphics_refresh(1, None)
            })
            .unwrap();
            preparation::run(&mut world, 9, |model, scenes| {
                // Authority visibility toggles a node whose projected mesh
                // has independent authored controllers and local transforms.
                publish_draws(
                    model,
                    scenes,
                    seconds,
                    ident(),
                    ident(),
                    ident(),
                    &[vec![visible], vec![true]],
                )?;
                if visible {
                    assert_eq!(&model.view.order[..], &[1]);
                    assert_eq!(
                        model.view.draw_world[1].map(f64::to_bits),
                        pose.map(f64::to_bits)
                    );
                } else {
                    assert!(model.view.order.is_empty());
                }
                Ok::<_, &'static str>(())
            })
            .unwrap();
        }
    }
}
