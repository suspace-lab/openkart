//! One result view per direct race. Reuse the admitted track, rider graphs and
//! textures, but keep all award poses and clocks independent of race simulation.
use super::*;
use crate::desktop::room::Results;
use openkart_resources::affine_math::{affine, mul, wide, M};
use openkart_simulation::driving_camera::DrivingLens;

pub(super) struct Rider {
    pub linked: Option<LinkedCharacterActorAssets>,
    pub kart: ResourceAsset,
    pub character: ResourceAsset,
    pub clips: Vec<ResourceAsset>,
    pub motions: Vec<[i32; 5]>,
    pub textures: [u32; 4],
    pub options: openkart_race_engine::DriverActorOptions,
}

pub(super) struct Podium {
    pub track: ResourceAsset,
    pub bindings: Vec<f64>,
    pub track_root: String,
    pub directories: Vec<String>,
    pub grid: M,
    pub riders: Vec<Rider>,
    pub kart_items_by_seat: Vec<Option<u16>>,
    pub focus: usize,
    pub team: bool,
    pub view: Option<u32>,
    pub inputs: Vec<f64>,
}

fn stand(grid: M, team: bool) -> M {
    let (s, c) = (-0.9_f64).sin_cos();
    let x = if team { 2.2 } else { 3. };
    mul(grid, [c, -s, 0., x, s, c, 0., 0., 0., 0., 1., 0.])
}

fn distance(ms: f64) -> f64 {
    if ms < 500. {
        21. - 7. * ms / 500.
    } else {
        14. - 3. * ((ms - 500.) / 1500.).min(1.)
    }
}

fn camera(grid: M, ms: f64, aspect: f64) -> [f64; 53] {
    let back = std::array::from_fn(|i| -grid[4 * i + 1]);
    let up = std::array::from_fn(|i| grid[4 * i + 2]);
    let mut eye =
        std::array::from_fn(|i| grid[4 * i + 3] + (5. + distance(ms)) * back[i] + 1.7 * up[i]);
    eye[1] += 1.;
    // The result camera offsets the normal horizontal lens after aspect
    // conversion. Changing UI resolution never changes the stand or the eye.
    let base = DrivingLens::Adaptive.targets(aspect, false)[0];
    let hfov = f64::from(base as f32 - 17.046_377_f32);
    BevyRenderer::result_camera(eye, back, up, hfov, aspect)
}

fn model(team: bool, groups: usize) -> (&'static str, &'static [&'static str]) {
    match (team, groups) {
        (false, _) => ("indi", &["first", "second", "third"]),
        (true, 4) => ("duo", &["victory00", "victory01"]),
        (true, _) => (
            "team",
            &["victory00", "victory01", "victory02", "victory03"],
        ),
    }
}

fn places(results: &Results, focus: usize) -> impl Iterator<Item = usize> + '_ {
    results
        .rows
        .iter()
        .filter(|r| results.on_podium(r.slot))
        // Camera focus is mounted first, followed by the other grid slots.
        .map(move |r| {
            if r.slot == focus {
                0
            } else {
                r.slot + usize::from(r.slot < focus)
            }
        })
}

fn award_effect(results: &Results, karts: &[Option<u16>]) -> &'static str {
    if results
        .rows
        .iter()
        .any(|r| results.on_podium(r.slot) && matches!(karts[r.slot], Some(36..=41)))
    {
        "ob_award_efect_b"
    } else {
        "ob_award_efect_a"
    }
}

fn project_label(camera: &[f64; 53], [x, y, z]: [f64; 3]) -> Option<[f64; 2]> {
    let view = &camera[16..32];
    let axis = |i: usize| view[i] * x + view[i + 4] * y + view[i + 8] * z + view[i + 12];
    let depth = -axis(2);
    (camera[50]..=camera[51]).contains(&depth).then(|| {
        [
            0.5 + 0.5 * camera[0] * axis(0) / depth,
            0.5 - 0.5 * camera[5] * axis(1) / depth,
        ]
    })
}

pub(super) fn live_label(
    (view, projection): &([f64; 16], [f64; 16]),
    [x, y, z]: [f64; 3],
    linked: bool,
) -> Option<[f64; 2]> {
    let y = y + 2.5 + f64::from(linked);
    let eye: [f64; 4] =
        std::array::from_fn(|i| view[i] * x + view[i + 4] * y + view[i + 8] * z + view[i + 12]);
    let clip: [f64; 4] = std::array::from_fn(|i| {
        projection[i] * eye[0]
            + projection[i + 4] * eye[1]
            + projection[i + 8] * eye[2]
            + projection[i + 12] * eye[3]
    });
    let [x, y, z, w] = clip;
    ((0.00001..200.).contains(&w) && (-1.0..=1.0).contains(&(z / w)))
        .then(|| [0.5 + 0.5 * x / w, 0.5 - 0.5 * y / w])
}

fn keep_mount(result: Result<(), String>, remove: impl FnOnce()) -> bool {
    if let Err(error) = result {
        remove();
        eprintln!("Podium unavailable, displaying results over the track: {error}");
        return false;
    }
    true
}

impl Podium {
    pub(super) fn rider(&self, index: usize) -> &Rider {
        &self.riders[if self.riders.len() == 1 { 0 } else { index }]
    }

    pub fn dispose(&mut self, renderer: &mut BevyRenderer) {
        if let Some(view) = self.view.take() {
            let _ = renderer.remove_view(view);
        }
        self.inputs.clear();
    }

    pub fn prepare(
        &mut self,
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
        surface: &frame::RaceSurface,
        results: &mut Results,
    ) -> Result<Option<u32>, RuntimeError> {
        let view = if let Some(view) = self.view {
            view
        } else {
            let view = renderer.create_view()?;
            let mounted = self.mount(renderer, client, surface, view, results);
            if !keep_mount(mounted, || {
                let _ = renderer.remove_view(view);
            }) {
                return Ok(None);
            }
            self.view = Some(view);
            view
        };
        let [w, h] = surface.size.map(f64::from);
        let time = results.age_ms - Results::RACE_OVER_MS;
        let camera = camera(self.grid, time, w / h);
        renderer.map_actor_prepare(view, time, &camera, &self.inputs, &[w, h])?;
        // Reuse each actor's placement and the same camera for both pages.
        let mut positions = [None; 8];
        for (index, input) in places(results, self.focus).zip(self.inputs.chunks_exact(64)) {
            let slot = crate::desktop::room::grid_slot(self.focus, index);
            let extra = if self.rider(index).linked.is_some() {
                1.
            } else {
                0.
            };
            positions[slot] =
                project_label(&camera, [input[24], input[25] + 2.5 + extra, input[26]]);
        }
        results.podium_positions = positions;
        Ok(Some(view))
    }

    fn mount(
        &mut self,
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
        surface: &frame::RaceSurface,
        view: u32,
        results: &Results,
    ) -> Result<(), String> {
        renderer
            .map_create(view, surface.session, false)
            .map_err(msg)?;
        renderer.map_gpu_skin(view, true).map_err(msg)?;
        renderer.map_world_depth16(view).map_err(msg)?;
        renderer.map_specialize_shaders(view, true).map_err(msg)?;
        let toon = renderer
            .borrow_view_texture(view, surface.view, self.riders[0].textures[0])
            .map_err(msg)?;
        renderer.map_toon(view, toon).map_err(msg)?;
        let mut uploader = TextureUploader {
            client,
            renderer,
            view,
            resident: HashMap::new(),
            plate_loaded: false,
            plate: None,
        };
        let mut missing = BTreeSet::new();
        uploader.skydome(&self.track_root, &self.directories, &mut missing)?;
        let mut bindings = self.bindings.clone();
        let mut remap = HashMap::new();
        for row in bindings.chunks_exact_mut(2) {
            let slot = row[1] as u32;
            if let std::collections::hash_map::Entry::Vacant(e) = remap.entry(slot) {
                e.insert(
                    uploader
                        .renderer
                        .borrow_view_texture(view, surface.view, slot)
                        .map_err(msg)?,
                );
            }
            row[1] = f64::from(remap[&slot]);
        }
        uploader
            .renderer
            .map_raw_source(view, &self.track, &CLIENT_TO_WORLD_TRACK, &bindings)
            .map_err(msg)?;

        let (name, anchors) = model(self.team, results.scores.len());
        let base = stand(self.grid, self.team);
        let mut parent = CLIENT_TO_WORLD_TRACK;
        parent[..16].copy_from_slice(&wide(base));
        let mut load = |dir: &str, name: &str| -> Result<ResourceAsset, String> {
            let root = format!("stuff/award/{dir}");
            let path = format!("{root}/{name}.1s");
            let bytes = uploader
                .client
                .find(&path)?
                .ok_or_else(|| format!("Missing {path}"))?;
            let asset = ResourceAsset::new("scene", &bytes).map_err(msg)?;
            let mut missing = BTreeSet::new();
            let bindings = uploader.scene_bindings(&asset, &[root], &mut missing)?;
            if !missing.is_empty() {
                return Err(format!("Missing textures for {path}: {missing:?}"));
            }
            uploader
                .renderer
                .map_raw_source(view, &asset, &parent, &bindings)
                .map_err(msg)?;
            Ok(asset)
        };
        let model = load("stand", name)?;
        let mounts = model.scene_anchors(anchors).map_err(msg)?;
        load("effect", award_effect(results, &self.kart_items_by_seat))?;
        for (index, mount) in places(results, self.focus).zip(mounts) {
            let rider = self.rider(index);
            let borrow = |slot| {
                renderer
                    .borrow_view_texture(view, surface.view, slot)
                    .map_err(msg)
            };
            let mut textures = rider.textures;
            let mut options = rider.options.clone();
            for slot in textures
                .iter_mut()
                .chain(options.face_textures.iter_mut().map(|row| &mut row[1]))
                .chain(options.legacy_reflection.iter_mut())
            {
                *slot = borrow(*slot)?;
            }
            let linked_clips: Vec<_> = rider.linked.iter().flat_map(|link| &link.clips).collect();
            let mut faces = Vec::new();
            let linked = if let Some(link) = &rider.linked {
                for &[id, slot] in &link.face_textures {
                    faces.push([id, borrow(slot)?]);
                }
                Some(DriverLinkedCharacter {
                    body_texture: borrow(link.body_texture)?,
                    face_texture: borrow(link.face_texture)?,
                    face_textures: &faces,
                    ..link.binding(&linked_clips)
                })
            } else {
                None
            };
            let (actor, _, _) = renderer
                .map_race_driver_actor_with_pets_and_linked(
                    view,
                    &rider.kart,
                    &rider.character,
                    &rider.clips.iter().collect::<Vec<_>>(),
                    &rider.motions,
                    textures,
                    &options,
                    None,
                    None,
                    None,
                    linked.as_ref(),
                )
                .map_err(msg)?;
            renderer
                .map_actor_control(view, actor, 0, 2, 0)
                .map_err(msg)?;
            // The vehicle carries its own seat and client-to-world rotation.
            let mut vehicle = mul(base, affine(mount));
            if options.reverse {
                vehicle = mul(vehicle, [-1., 0., 0., 0., 0., -1., 0., 0., 0., 0., 1., 0.]);
            }
            let world = mul(vehicle, [1., 0., 0., 0., 0., 0., -1., 0., 0., 1., 0., 0.]);
            let mut input = [0.; 64];
            input[11] = -1.;
            input[12..28].copy_from_slice(&wide(world));
            input[39] = 1.;
            self.inputs.extend(input);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn name_plates_project_above_the_vehicle_and_follow_the_camera() {
        let grid = [1., 0., 0., 0., 0., 0., 1., 0., 0., -1., 0., 0.];
        let first = camera(grid, 0., 16. / 9.);
        let last = camera(grid, 2000., 16. / 9.);
        let point = [2., 4., 0.];
        let a = project_label(&first, point).unwrap();
        let b = project_label(&last, point).unwrap();
        assert!(b[0] > a[0] && a[0] > 0.5);
        assert!(b[1] < a[1] && a[1] < 0.5);
        assert!(project_label(&last, [0., 0., 30.]).is_none());
    }

    #[test]
    fn result_camera_converts_aspect_before_applying_the_podium_offset() {
        let grid = [1., 0., 0., 0., 0., 0., 1., 0., 0., -1., 0., 0.];
        for (aspect, degrees) in [
            (1600. / 900., 74.26216),
            (1920. / 1080., 74.26216),
            (1400. / 1050., 57.95362),
            (16. / 10., 68.2309),
        ] {
            let matrix = camera(grid, 2000., aspect);
            let horizontal = 2. * (1. / matrix[0]).atan().to_degrees();
            assert!((horizontal - degrees).abs() < 0.0001, "{horizontal}");
            assert!((matrix[5] / matrix[0] - aspect).abs() < 1e-9);
            assert_eq!(&matrix[50..52], &[1.5, 500.]);
        }
    }

    #[test]
    fn result_camera_stops_at_the_last_key() {
        assert_eq!(
            [0., 250., 500., 1250., 2000., 15000.].map(distance),
            [21., 17.5, 14., 12.5, 11., 11.]
        );
    }

    #[test]
    fn podium_uses_result_order_and_maps_seats_to_the_focused_rig() {
        use crate::{desktop::room::Row, TeamScore};
        let mut results = Results {
            rows: [3, 0, 2, 1]
                .into_iter()
                .enumerate()
                .map(|(i, slot)| Row {
                    slot,
                    rank: (i < 3).then_some(i as u8 + 1),
                    team: None,
                    name: String::new(),
                    finish: (i < 3).then_some(1. + i as f64),
                })
                .collect(),
            ..Default::default()
        };
        assert_eq!(places(&results, 2).collect::<Vec<_>>(), [3, 1, 0]);
        for row in &mut results.rows {
            row.team = Some(1 + (row.slot % 2) as u8);
        }
        assert_eq!(places(&results, 2).count(), 0);
        results.scores.push(TeamScore {
            team_id: 2,
            points: 10,
            best_rank: Some(1),
        });
        for (kart, special) in [(35, false), (36, true), (41, true), (42, false)] {
            let art = award_effect(&results, &[Some(36), Some(kart), None, None]);
            assert_eq!(art == "ob_award_efect_b", special);
        }
        // Seat 1 did not finish but is a member of the winning team.
        assert_eq!(places(&results, 2).collect::<Vec<_>>(), [3, 2]);
        assert_eq!(model(true, 4).1.len(), 2);
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn p3563_podium_mounts_match_the_stand_models() -> Result<(), String> {
        let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
        let mut client = Client::open(std::path::Path::new(&data))?;
        for (team, groups) in [(false, 0), (true, 2), (true, 4)] {
            let (name, anchors) = model(team, groups);
            let path = format!("stuff/award/stand/{name}.1s");
            let bytes = client.find(&path)?.ok_or(path)?;
            let asset = ResourceAsset::new("scene", &bytes).map_err(msg)?;
            let missing = asset
                .scene_anchors(&["missing-test-anchor"])
                .map(|_| ())
                .map_err(msg);
            let mut released = false;
            assert!(!keep_mount(missing, || released = true));
            assert!(released);
            let mounts = asset.scene_anchors(anchors).map_err(msg)?;
            assert_eq!(mounts.len(), anchors.len());
            assert!(mounts.iter().flatten().all(|v| v.is_finite()));
            if !team {
                assert!(mounts[0][14] > mounts[1][14] && mounts[1][14] > mounts[2][14]);
                assert!(mounts[1][12] < mounts[0][12] && mounts[0][12] < mounts[2][12]);
            } else {
                for pair in mounts.chunks_exact(2) {
                    assert!(pair[0][12] < pair[1][12]);
                }
            }
        }
        Ok(())
    }
}

#[test]
fn ui_fallback_discards_partial_podium_only_on_failure() {
    for failure in [
        "Missing stand/indi.1s",
        "Missing textures",
        "Missing anchor first",
    ] {
        let mut removed = false;
        assert!(!keep_mount(Err(failure.into()), || removed = true));
        assert!(removed);
    }
    assert!(keep_mount(Ok(()), || panic!("removed a complete podium")));
}
