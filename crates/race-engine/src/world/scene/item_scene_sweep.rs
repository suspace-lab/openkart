//! Opt-in pack-backed checks of scene admission, animation and draw submission.
//! No proprietary assets or render buffers are written to disk.
use super::*;
use openkart_archive::{decode_pack_index, pack_mounts, RhoArchive};
use openkart_resources::{binary_xml, Reader};
use openkart_simulation::race_driver::ScenePlacement;

fn item_fixture(bytes: &[u8]) -> Fixture {
    fixture_with_source(bytes, 0., |world, view, item, parent| {
        // Texture discovery and decoding are covered in the host. Here we only
        // need a bound image to exercise the original material controllers.
        let requirements: serde_json::Value =
            serde_json::from_str(&item.scene_requirements().unwrap()).unwrap();
        let mut model = get_model_mut(world, view).unwrap();
        model.view.viewport = [800., 600.];
        let layout = [0, 1, 1, 1, 1001, 1001, 1003, 1003, 1, 0, 1, 1, 4];
        let image = texture(&mut model, &layout, &[255; 4]).unwrap();
        let mut bindings = Vec::new();
        for plane in requirements["textures"].as_array().unwrap() {
            bindings.extend([plane["node"].as_f64().unwrap(), f64::from(image)]);
        }
        asset::item_source(world, view, item, parent, &bindings).unwrap()
    })
}

fn clip_vertex(uniform: &[f32], vertex: &[f32]) -> [f32; 4] {
    let transform = |m: &[f32], p: [f32; 4]| {
        std::array::from_fn(|i| m[i] * p[0] + m[4 + i] * p[1] + m[8 + i] * p[2] + m[12 + i] * p[3])
    };
    let camera = transform(&uniform[16..], [vertex[0], vertex[1], vertex[2], 1.]);
    transform(uniform, camera)
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn item_scene_sweep() -> Result<(), String> {
    let dir =
        std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("data dir")?);
    let decoded =
        decode_pack_index(&std::fs::read(dir.join("aaa.pk")).map_err(|e| e.to_string())?)?;
    let root = binary_xml(&mut Reader::new(&decoded, 1_000_000))?;
    let mount = pack_mounts(&root)?
        .into_iter()
        .find(|m| m.file_name.eq_ignore_ascii_case("item.rho"))
        .ok_or("item archive missing")?;
    let mut file = RhoArchive::open(
        &dir.join(mount.file_name),
        mount.key,
        mount.media_size,
        mount.data_hash,
    )?;
    let paths = file
        .entries()
        .filter(|p| p.ends_with(".1s"))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let camera = crate::race_sample::camera_projection(
        &[0., 0., 200., 0., 0., 0., 1., 70., 0.5, 1000.],
        &[800., 600.],
    )?;
    let mut visible = 0;
    let mut animated = 0;
    let mut overlays = 0;
    let mut missing = Vec::new();
    let mut motion_only = 0;
    for path in &paths {
        let mut f = item_fixture(&file.read(path)?);
        let model = get_model(&f.world, f.view).unwrap();
        let overlay = model.instance.sources[0].item_camera.is_some();
        assert!(!model.instance.sources[0].visible);
        let placement = ScenePlacement {
            scene: f.scene,
            parent: openkart_rules::item_presentation::place_world_matrix(ident()),
            visible: true,
            restart_at: Some(12_000),
        };
        apply_scene_placements(&mut f.world, f.view, &[placement]).map_err(|e| e.to_string())?;
        let mut samples = Vec::new();
        let mut appears = false;
        let mut on_screen = false;
        let mut wings = Vec::new();
        for age in [0, 55, 81, 182, 300, 500, 800, 1200, 1700, 2500, 3100] {
            get_model_mut(&mut f.world, f.view)
                .unwrap()
                .instance
                .simulation_time = Some(12_000 + age);
            frame(&mut f.world, f.view, f64::from(2000 + age), &camera)
                .map_err(|e| format!("{path}: {e}"))?;
            let model = get_model(&f.world, f.view).unwrap();
            let mut sample = Vec::new();
            for &i in model.view.order.iter() {
                let draw = &model.instance.draws[i];
                let m = model.instance.materials[draw.material].values;
                let world = model.view.draw_world[i];
                assert!(
                    world.iter().all(|x| x.is_finite()),
                    "{path} {age} node {} matrix {world:?}",
                    draw.node
                );
                sample.push((i, world, m));
                if m[8] <= 0. || draw.count == 0 {
                    continue;
                }
                appears = true;
                if overlay {
                    let uniform = &model.view.uniforms[i * 64..i * 64 + 64];
                    let mesh = &model.instance.geometries[draw.geometry];
                    let range = draw.first as usize..(draw.first + draw.count) as usize;
                    on_screen |= mesh.indices[range].chunks_exact(3).any(|tri| {
                        let points: [_; 3] = std::array::from_fn(|j| {
                            clip_vertex(uniform, &mesh.vertices[tri[j] as usize * 9..])
                        });
                        (0..3).all(|axis| {
                            [-1., 1.].into_iter().all(|sign| {
                                points.iter().any(|p| p[3] > 0. && p[axis] * sign <= p[3])
                            })
                        })
                    });
                    assert!(
                        draw.display_space_effect && draw.transparent && m[23] == 8. && m[24] == 0.
                    );
                }
                if path == "waterFly/item00.1s" && draw.node == 6 && age <= 81 {
                    wings.push(world[1]);
                }
            }
            sample.sort_by_key(|e| e.0);
            samples.push(sample);
        }
        let moving = samples.windows(2).any(|s| s[0] != s[1]);
        if appears {
            visible += 1;
        } else if get_model(&f.world, f.view)
            .unwrap()
            .instance
            .draws
            .is_empty()
        {
            motion_only += 1;
        } else {
            missing.push(path);
        }
        if moving {
            animated += 1;
        }
        if overlay {
            overlays += 1;
            assert!(
                on_screen && moving,
                "{path}: screen={on_screen} animated={moving}"
            );
        }
        if path == "waterFly/item00.1s" {
            assert_eq!(wings.len(), 3);
            assert!(
                (wings[0] - wings[2]).abs() > 0.1,
                "water fly wing motion {wings:?}"
            );
        }
        if matches!(
            path.as_str(),
            "waterFly/item00.1s"
                | "waterFly/item01.1s"
                | "waterFly/fired01.1s"
                | "waterBomb/item00.1s"
                | "waterBomb/item01.1s"
                | "rocket/item01.1s"
        ) {
            assert!(
                appears && moving,
                "{path}: appears={appears} animated={moving}"
            );
        }
    }
    assert!(
        missing.is_empty(),
        "no nontransparent draws for {missing:?}"
    );
    assert_eq!(
        (paths.len(), visible, motion_only, overlays),
        (673, 661, 12, 11)
    );
    assert!(animated >= 608);
    println!("{} models, {visible} visible, {motion_only} motion-only, {overlays} overlays, {animated} with changes, missing {missing:?}",paths.len());
    Ok(())
}
