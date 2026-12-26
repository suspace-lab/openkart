//! Camera fit uses authored world transforms and the same vertex columns as the scene.
use crate::*;
use openkart_resources::AssetField;
use resources::ResourceAsset;

impl ResourceAsset {
    /// Parent transforms are already composed by the same scene compiler
    /// that admits the geometry, including non-identity grouping nodes.
    pub fn scene_anchors(&self, names: &[&str]) -> Result<Vec<[f64; 16]>, RuntimeError> {
        let scene = asset_core_scene::compile(&self.graph, &[]).map_err(RuntimeError::message)?;
        names
            .iter()
            .map(|name| {
                scene
                    .nodes
                    .iter()
                    .find(|n| n.source.name() == *name)
                    .map(|n| n.authored_world)
                    .ok_or_else(|| RuntimeError::message(&format!("Missing scene anchor {name}")))
            })
            .collect()
    }

    pub fn display_bounds(&self) -> Result<[[f64; 3]; 2], RuntimeError> {
        let graph = &self.graph;
        let scene = asset_core_scene::compile(graph, &[]).map_err(RuntimeError::message)?;
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        for n in &scene.nodes {
            let m = n.authored_world;
            let mut include = |p: [openkart_resources::ResourceFloat; 3]| {
                let [x, y, z] = p.map(|v| f32::from_bits(v.0) as f64);
                let axis = |i: usize| m[i] * x + m[4 + i] * y + m[8 + i] * z + m[12 + i];
                for (i, v) in [axis(0), axis(2), -axis(1)].into_iter().enumerate() {
                    min[i] = min[i].min(v);
                    max[i] = max[i].max(v);
                }
            };
            match n.source.class() {
                Some("ReToonRigid") => {
                    if let Some(AssetField::Rigid(mesh)) =
                        n.source.geometry_field(graph, "rigidGeometry")
                    {
                        mesh.positions.iter().copied().for_each(&mut include);
                    }
                }
                Some("ReTriList" | "ReTriStrip") => {
                    if let Some(AssetField::Vertex(mesh)) =
                        n.source.geometry_field(graph, "vertexData")
                    {
                        if let Some(vertices) = &mesh.columns.positions {
                            vertices.iter().copied().for_each(&mut include);
                        }
                    }
                }
                _ => {}
            }
        }
        if min.iter().chain(&max).any(|v| !v.is_finite()) || min == max {
            return Err(RuntimeError::message("No display geometry"));
        }
        Ok([min, max])
    }
}

pub fn display_camera(
    center: [f64; 3],
    direction: [f64; 3],
    distance: f64,
    aspect: f64,
    span: f64,
) -> [f64; 53] {
    let position = std::array::from_fn(|i| center[i] + direction[i] * distance);
    let up = if direction[1].abs() > 0.999 {
        [0., 0., -1.]
    } else {
        [0., 1., 0.]
    };
    crate::race_camera::matrix_camera(
        position,
        direction,
        up,
        40.,
        aspect,
        // Keep the depth range tight. With a race-sized far plane, a
        // near plane close to the eye can quantize roads into the terrain.
        (distance - span).max(distance * 0.1).max(0.001),
        distance + span.max(0.01),
    )
    .0
}

impl BevyRenderer {
    pub fn result_camera(
        eye: [f64; 3],
        back: [f64; 3],
        up: [f64; 3],
        hfov: f64,
        aspect: f64,
    ) -> [f64; 53] {
        crate::race_camera::matrix_camera(eye, back, up, hfov, aspect, 1.5, 500.).0
    }

    pub fn display_model(
        &mut self,
        view: u32,
        asset: &ResourceAsset,
        textures: [u32; 3],
        clips: &[ResourceAsset],
        motions: &[[i32; 5]],
    ) -> Result<[[f64; 3]; 2], RuntimeError> {
        let (skeleton, config) = actor_native_topology::hud_rider_topology(
            &asset.graph,
            textures,
            &DriverActorOptions::default(),
            clips.len(),
            motions,
        )
        .map_err(RuntimeError::from)?;
        let bounds = Self::actor_bounds(asset, &skeleton, &config)?;
        let handles = std::iter::once(asset.handle())
            .chain(clips.iter().map(ResourceAsset::handle))
            .collect::<Vec<_>>();
        self.map_raw_actor(view, &handles, &skeleton, &config.to_string())?;
        Ok(bounds)
    }
    pub fn kart_bounds(asset: &ResourceAsset) -> Result<[[f64; 3]; 2], RuntimeError> {
        let (skeleton, config) = actor_native_topology::hud_rider_topology(
            &asset.graph,
            [0; 3],
            &DriverActorOptions::default(),
            0,
            &[],
        )
        .map_err(RuntimeError::from)?;
        Self::actor_bounds(asset, &skeleton, &config)
    }
    fn actor_bounds(
        asset: &ResourceAsset,
        skeleton: &[f64],
        config: &serde_json::Value,
    ) -> Result<[[f64; 3]; 2], RuntimeError> {
        use bevy::math::{DMat4, DVec3};
        let mut transforms = Vec::<DMat4>::new();
        for row in skeleton[1..].chunks_exact(19) {
            let local = DMat4::from_cols_array(row[3..].try_into().unwrap());
            transforms.push(if row[0] < 0. {
                local
            } else {
                transforms[row[0] as usize] * local
            });
        }
        let mut min = DVec3::splat(f64::INFINITY);
        let mut max = -min;
        for binding in config["models"][0]["nodes"].as_array().unwrap() {
            let id = binding[0].as_u64().unwrap() as u16;
            let m = transforms[binding[1].as_u64().unwrap() as usize];
            let mut include = |p: [openkart_resources::ResourceFloat; 3]| {
                let p =
                    m.transform_point3(DVec3::from_array(p.map(|x| f32::from_bits(x.0) as f64)));
                min = min.min(p);
                max = max.max(p);
            };
            match asset
                .graph
                .model_node_view(id)
                .and_then(|n| n.geometry_field())
                .and_then(|f| asset.graph.typed_field(f))
            {
                Some(AssetField::Rigid(mesh)) => {
                    mesh.positions.iter().copied().for_each(&mut include)
                }
                Some(AssetField::Skin(mesh)) => mesh
                    .vertices
                    .iter()
                    .map(|v| v.position)
                    .for_each(&mut include),
                Some(AssetField::Vertex(mesh)) => {
                    if let Some(p) = &mesh.columns.positions {
                        p.iter().copied().for_each(&mut include);
                    }
                }
                _ => {}
            }
        }
        if !min.is_finite() || !max.is_finite() || min == max {
            return Err(RuntimeError::message("No actor geometry"));
        }
        Ok([min.to_array(), max.to_array()])
    }
}

#[test]
fn map_camera_preserves_road_separation_at_depth16() {
    let c = display_camera([0.; 3], [0., 1., 0.], 3000., 1., 100.);
    let depth = |height: f64| {
        let z = height - 3000.;
        (((c[10] * z + c[14]) / -z + 1.) * 0.5 * u16::MAX as f64).round()
    };
    assert!(depth(0.1) < depth(0.));
    assert!(depth(-90.) < u16::MAX as f64 && depth(90.) > 0.);
}

/// Retain the resource handles until all raw scenes have been uploaded.
/// The first actor seals raw scene admission, even for later riders.
pub struct ReplayDriver<'a> {
    pub kart: ResourceAsset,
    pub character: ResourceAsset,
    pub clips: Vec<ResourceAsset>,
    pub motions: Vec<[i32; 5]>,
    pub textures: [u32; 4],
    pub options: DriverActorOptions,
    pub kart_clips: Vec<ResourceAsset>,
    pub decorations: Vec<DriverDecoration>,
    pub effects: race_vehicle::RaceVehiclePlan,
    pub boosters: Vec<race_vehicle::BoosterSource>,
    pub surfaces: Vec<race_vehicle::EffectDraw>,
    pub stamps: &'a [f64],
}

impl BevyRenderer {
    pub fn map_replay_drivers(
        &mut self,
        view: u32,
        drivers: &[ReplayDriver<'_>],
        offset: f64,
    ) -> Result<(), RuntimeError> {
        let mut prepared = Vec::with_capacity(drivers.len());
        for d in drivers {
            prepared.push(self.prepare_driver(
                view,
                &d.kart,
                &d.character,
                &d.clips.iter().collect::<Vec<_>>(),
                &d.motions,
                d.textures,
                &d.options,
                Some((&d.effects.animation, &d.kart_clips)),
                None,
                None,
                None,
                &d.decorations,
            )?);
        }
        let mut rows = vec![u32::MAX];
        for (d, driver) in drivers.iter().zip(prepared) {
            let (actor, nodes, _) = self.install_driver(view, driver, &mut rows)?;
            d.effects.bind_replay(
                self,
                view,
                actor,
                &d.surfaces,
                &d.boosters,
                |object| nodes.get(&object).copied(),
                d.stamps,
                offset,
            )?;
        }
        self.bind_driver_sockets(view, &rows)?;
        self.start_race_decorations(view, false)
    }
}
