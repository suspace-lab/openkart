use super::asset_slots::{
    texture_owner_candidate, texture_with_candidate, MAX_SCENE_MATERIALS, MAX_SCENE_TEXTURE_SLOTS,
};
use super::*;

mod sprite_world_tests {
    use super::*;

    #[test]
    fn lamp_flare_moves_one_world_unit_toward_each_draw_camera() {
        let mut matrix = ident();
        matrix[0] = -2.;
        matrix[5] = 3.;
        matrix[12..15].copy_from_slice(&[2., 3., 4.]);
        let flare = SpriteWorld::LampFlare(matrix);
        let mut camera = ident();
        for (eye, expected) in [
            ([5., 7., 4.], [2.6, 3.8, 4.]),
            ([2., 3., 0.], [2., 3., 3.]),
            ([2., 3., 4.], [2., 3., 5.]),
        ] {
            camera[12..15].copy_from_slice(&eye);
            let draw = flare.for_camera(&camera);
            assert_eq!(draw[12..15], expected);
            assert_eq!(draw[..12], matrix[..12]);
            assert_eq!(SpriteWorld::Fixed(matrix).for_camera(&camera), matrix);
        }
    }
}

mod canonical_texture_tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn full_recorded_race_fits_the_bounded_scene_texture_slots() {
        let layout = [0, 1, 1, 1, 1001, 1001, 1003, 1003, 1, 0, 1, 1, 4];
        let bytes = [1, 2, 3, 255];
        let mut assets = SceneAssets::default();
        let mut instance = SceneInstance::default();
        let mut packet = ViewPacket::default();
        let mut model = ModelParts {
            session: 1,
            assets: &mut assets,
            instance: &mut instance,
            view: &mut packet,
        };
        for slot in 0..558 {
            assert_eq!(texture(&mut model, &layout, &bytes), Ok(slot));
        }
        for slot in 558..MAX_SCENE_TEXTURE_SLOTS as u32 {
            assert_eq!(target_texture(&mut model, 1), Ok(slot));
        }
        assert_eq!(
            texture(&mut model, &layout, &bytes),
            Err("Scene texture budget exceeded")
        );
        assert!(target_texture(&mut model, 1).is_err());
        assert_eq!(model.assets.textures.len(), MAX_SCENE_TEXTURE_SLOTS);
    }

    #[test]
    fn full_roster_materials_fit_and_the_scene_budget_still_rejects_overflow() {
        let mut values = [0.; 32];
        values[0] = -1.;
        for i in [2, 5, 21, 22, 23] {
            values[i] = 1.;
        }
        let mut assets = SceneAssets::default();
        let mut instance = SceneInstance::default();
        let mut packet = ViewPacket::default();
        let mut model = ModelParts {
            session: 1,
            assets: &mut assets,
            instance: &mut instance,
            view: &mut packet,
        };
        for slot in 0..MAX_SCENE_MATERIALS as u32 {
            assert_eq!(material(&mut model, &values), Ok(slot));
        }
        assert_eq!(
            material(&mut model, &values),
            Err("Scene material budget exceeded")
        );
        assert_eq!(model.instance.materials.len(), MAX_SCENE_MATERIALS);
    }

    #[test]
    fn same_source_guard_shares_exact_asset_and_forks_for_mutation() {
        let layout = [0, 1, 1, 1, 1001, 1001, 1003, 1003, 1, 0, 1, 1, 4];
        let bytes = [1, 2, 3, 255];
        let asset = Arc::new(texture_data(&layout, &bytes).unwrap());
        let mut assets = SceneAssets::default();
        let mut instance = SceneInstance::default();
        let mut packet = ViewPacket::default();
        let mut model = ModelParts {
            session: 1,
            assets: &mut assets,
            instance: &mut instance,
            view: &mut packet,
        };
        texture_with_candidate(&mut model, &layout, &bytes, Some(asset.clone())).unwrap();
        assert!(Arc::ptr_eq(&model.assets.textures[0], &asset));
        let changed = [9, 2, 3, 255];
        texture_with_candidate(&mut model, &layout, &changed, Some(asset.clone())).unwrap();
        assert!(!Arc::ptr_eq(&model.assets.textures[1], &asset));
        assert_eq!(model.assets.textures[0].data, bytes);
        let mut filter = layout;
        filter[6] = 1006;
        texture_with_candidate(&mut model, &filter, &bytes, Some(asset.clone())).unwrap();
        assert!(!Arc::ptr_eq(&model.assets.textures[2], &asset));
        assert!(
            texture_with_candidate(&mut model, &layout, &bytes[..3], Some(asset.clone())).is_err()
        );
        assert_eq!(model.assets.textures.len(), 3);
        drop(asset);
        assert_eq!(model.assets.textures[0].data, bytes);
    }
    #[test]
    fn canonical_source_rejects_missing_slot_and_bypasses_instance_mutation() {
        let mut assets = SceneAssets::default();
        assets.textures.push(Arc::new(Texture {
            borrowed_target: None,
            layout: vec![],
            data: vec![],
        }));
        let mut instance = SceneInstance::default();
        let packet = ViewPacket::default();
        let source = ModelRef {
            session: 1,
            assets: &assets,
            instance: &instance,
            view: &packet,
        };
        assert!(texture_owner_candidate(source, 1).is_err());
        assert!(Arc::ptr_eq(
            &texture_owner_candidate(source, 0).unwrap().unwrap(),
            &assets.textures[0]
        ));
        instance.dynamic_textures.insert(0, 1);
        assert!(texture_owner_candidate(
            ModelRef {
                session: 1,
                assets: &assets,
                instance: &instance,
                view: &packet
            },
            0
        )
        .unwrap()
        .is_none());
        instance.dynamic_textures.clear();
        instance
            .texture_overrides
            .insert(0, assets.textures[0].clone());
        assert!(texture_owner_candidate(
            ModelRef {
                session: 1,
                assets: &assets,
                instance: &instance,
                view: &packet
            },
            0
        )
        .unwrap()
        .is_none());
    }
}

mod canonical_geometry_tests {
    use super::*;
    #[test]
    fn secondary_preparations_preserve_the_active_world_and_stale_views_fail() {
        let mut world = World::new();
        world.init_resource::<Handles>();
        for (id, portrait, hud) in [
            (1, false, false),
            (2, true, false),
            (3, false, true),
            (4, false, false),
        ] {
            let entity = world
                .spawn((
                    Model { session: 1 },
                    SceneAssets::default(),
                    SceneInstance {
                        role: if portrait {
                            ViewRole::HudPortrait
                        } else if hud {
                            ViewRole::HudScene
                        } else {
                            ViewRole::World
                        },
                        ..Default::default()
                    },
                    ViewPacket::default(),
                ))
                .id();
            world.resource_mut::<Handles>().models.insert(id, entity);
        }
        activate_prepared_world(&mut world, 2).unwrap();
        assert_eq!(world.resource::<views::Handles>().active, None);
        activate_prepared_world(&mut world, 1).unwrap();
        for panel in [2, 3] {
            activate_prepared_world(&mut world, panel).unwrap();
            assert_eq!(world.resource::<views::Handles>().active, Some(1));
        }
        activate_prepared_world(&mut world, 4).unwrap();
        assert_eq!(world.resource::<views::Handles>().active, Some(4));
        assert!(activate_prepared_world(&mut world, 99).is_err());
        assert_eq!(world.resource::<views::Handles>().active, Some(4));
    }
    #[test]
    fn authored_coating_origin_does_not_relax_host_or_material_state() {
        let mut assets = SceneAssets::default();
        assets.textures.push(std::sync::Arc::new(Texture {
            borrowed_target: None,
            layout: vec![],
            data: vec![],
        }));
        let mut instance = SceneInstance::default();
        let mut packet = ViewPacket::default();
        let mut model = ModelParts {
            session: 1,
            assets: &mut assets,
            instance: &mut instance,
            view: &mut packet,
        };
        let mut values = [0.; 48];
        values[2] = 1.;
        values[5] = 1.;
        values[21] = 5.;
        values[22] = 6.;
        values[23] = 4.;
        values[26] = 7.;
        values[34] = f64::NAN;
        values[35] = f64::INFINITY;
        values[36] = -0.;
        assert!(material(&mut model, &values).is_err());
        let id = authored_coating_material(&mut model, &values).unwrap();
        let origin = model.instance.materials[id as usize].coating.unwrap();
        assert!(origin[2].is_nan());
        assert_eq!(origin[3], f64::INFINITY);
        assert_eq!(origin[4].to_bits(), (-0f64).to_bits());
        for field in [0, 27, 32, 33, 37, 39, 40, 41, 44] {
            let mut bad = values;
            bad[field] = f64::NAN;
            assert!(
                authored_coating_material(&mut model, &bad).is_err(),
                "semantic field {field}"
            );
        }
        assert_eq!(model.instance.materials.len(), 1);
    }

    #[test]
    fn authored_columns_preserve_ieee_while_host_inputs_and_indices_stay_checked() {
        let mut assets = SceneAssets::default();
        let mut instance = SceneInstance::default();
        let mut packet = ViewPacket::default();
        let mut model = ModelParts {
            session: 1,
            assets: &mut assets,
            instance: &mut instance,
            view: &mut packet,
        };
        let mut vertices = vec![0.; 27];
        vertices[0] = f32::from_bits(4290772992);
        assert!(geometry(&mut model, &vertices, &[0, 1, 2]).is_err());
        let source = Geometry {
            unculled_indices: None,
            skin: None,
            normals: vec![0.; 9].into(),
            dynamic: false,
            vertex_capacity: 3,
            index_capacity: 3,
            vertices: vertices.into(),
            indices: vec![0, 1, 2].into(),
        };
        let id = geometry_columns(&mut model, source.clone()).unwrap();
        assert!(model.instance.geometries[id as usize].vertices[0].is_nan());
        let mut bad = source;
        bad.indices = vec![0, 1, 3].into();
        assert!(geometry_columns(&mut model, bad).is_err());
        assert_eq!(model.instance.geometries.len(), 1);
    }
}

mod draw_depth_tests {
    use super::draw_depth_order as cmp;
    #[test]
    fn authored_nan_depths_have_a_transitive_stable_order_without_coercion() {
        let source = [
            3.,
            f64::NAN,
            -0.,
            0.,
            -2.,
            -f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ];
        for a in source {
            for b in source {
                assert_eq!(cmp(a, b), cmp(b, a).reverse());
                for c in source {
                    if cmp(a, b).is_le() && cmp(b, c).is_le() {
                        assert!(cmp(a, c).is_le());
                    }
                }
            }
        }
        let mut ids: Vec<usize> = (0..source.len()).collect();
        ids.sort_by(|a, b| cmp(source[*a], source[*b]));
        assert_eq!(ids, [7, 4, 2, 3, 0, 6, 1, 5]);
        ids.sort_by(|a, b| cmp(source[*b], source[*a]));
        assert_eq!(ids, [1, 5, 6, 0, 2, 3, 4, 7]);
        assert!(source[1].is_nan());
        assert!(source[5].is_nan());
    }
}
