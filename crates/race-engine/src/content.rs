//! Immutable unlit meshes and view-owned rigid instances. No package handles.
use crate::{race_vehicle, world_scene, BevyRenderer, RuntimeError};

pub struct Mesh<'a> {
    pub positions: &'a [[f32; 3]],
    pub normals: &'a [[f32; 3]],
    pub uv: Option<&'a [[f32; 2]]>,
    pub indices: &'a [u32],
    pub color: [f32; 4],
    pub texture: Option<u32>,
    pub double_sided: bool,
}

impl Mesh<'_> {
    fn columns(&self) -> Result<Vec<f32>, &'static str> {
        let n = self.positions.len();
        if self.normals.len() != n
            || self.normals.iter().flatten().any(|v| !v.is_finite())
            || self.uv.is_some_and(|v| v.len() != n)
            || self.texture.is_some() && self.uv.is_none()
            || self.color[3] != 1.
            || self.color.iter().any(|v| !(0. ..=1.).contains(v))
        {
            return Err("Invalid static mesh attributes");
        }
        let mut data = Vec::with_capacity(9 * n);
        for (i, p) in self.positions.iter().enumerate() {
            data.extend(p);
            data.extend(self.uv.map_or([0.; 2], |v| v[i]));
            data.extend(self.color);
        }
        Ok(data)
    }
}

/// Ids are local to the owning view and reused for each driver.
pub struct Part {
    view: u32,
    geometry: u32,
    material: u32,
    count: u32,
}

impl BevyRenderer {
    pub fn content_mesh(&mut self, view: u32, mesh: Mesh<'_>) -> Result<Part, RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |model| {
            let geometry = world_scene::geometry(model, &mesh.columns()?, mesh.indices)?;
            model.instance.geometries[geometry as usize].normals =
                mesh.normals.as_flattened().to_vec().into();
            // Opaque, depth-write, LEQUAL. Shader 10 samples white for solid meshes.
            let mut m = [0.; 32];
            m[0] = mesh.texture.map_or(-1., f64::from);
            m[1] = f64::from(mesh.texture.is_some());
            m[2] = 4.;
            m[5] = 8.;
            m[7..14].fill(1.);
            m[17..19].fill(1.);
            m[21..27].copy_from_slice(&[
                5.,
                6.,
                4.,
                1.,
                if mesh.double_sided { 2. } else { 0. },
                10.,
            ]);
            let material = world_scene::material(model, &m)?;
            Ok(Part {
                view,
                geometry,
                material,
                count: mesh.indices.len() as u32,
            })
        })
    }

    pub fn content_instance(&mut self, view: u32, parts: &[Part]) -> Result<u32, RuntimeError> {
        race_vehicle::register_effect_draws(&mut *self.main_world()?, view, |model, source| {
            for p in parts {
                if p.view != view {
                    return Err("Foreign static mesh");
                }
                world_scene::draw(
                    model,
                    &[
                        source.into(),
                        0.,
                        p.geometry.into(),
                        p.material.into(),
                        0.,
                        p.count.into(),
                        0.,
                        0.,
                        0.,
                    ],
                )?;
            }
            model.instance.live_sources.insert(source as usize);
            Ok(source)
        })
    }

    /// A recorded driver is presentation only. It never joins the live grid.
    pub fn rigid_replay_pose(
        &mut self,
        view: u32,
        roots: [u32; 2],
        seat: [[f64; 4]; 4],
        pose: [f64; 16],
        visible: bool,
    ) -> Result<(), RuntimeError> {
        let world = &mut *self.main_world()?;
        let local = seat.as_flattened().try_into().unwrap();
        let rider = openkart_simulation::app_runtime::matrix_multiply(pose, local);
        world_scene::edit(world, view, |model| {
            if !roots
                .iter()
                .all(|id| model.instance.live_sources.contains(&(*id as usize)))
                || !pose.iter().chain(&rider).all(|x| x.is_finite())
            {
                return Err("Invalid rigid replay pose");
            }
            for (id, parent) in roots.into_iter().zip([pose, rider]) {
                let source = &mut model.instance.sources[id as usize];
                source.parent = parent;
                source.visible = visible;
            }
            Ok(())
        })
    }

    pub fn map_rigid_driver(
        &mut self,
        view: u32,
        race: u32,
        drivers: &[[u32; 2]],
        seat: [[f64; 4]; 4],
    ) -> Result<(), RuntimeError> {
        self.map_rigid_grid(view, race, drivers, &vec![seat; drivers.len()])
    }

    pub fn map_rigid_grid(
        &mut self,
        view: u32,
        race: u32,
        drivers: &[[u32; 2]],
        seats: &[[[f64; 4]; 4]],
    ) -> Result<(), RuntimeError> {
        let world = &mut *self.main_world()?;
        let roots: Vec<_> = drivers.iter().map(|ids| ids.map(|v| v as usize)).collect();
        let mut bound = std::collections::BTreeSet::new();
        world_scene::edit(world, view, |model| {
            if !(1..=8).contains(&roots.len())
                || !model.instance.actors.is_empty()
                || roots
                    .iter()
                    .flatten()
                    .any(|id| !bound.insert(*id) || !model.instance.live_sources.contains(id))
                || seats.len() != roots.len()
                || seats.iter().flatten().flatten().any(|v| !v.is_finite())
            {
                return Err("Invalid rigid driver mount");
            }
            Ok(())
        })?;
        let entity = *world
            .resource::<crate::views::Handles>()
            .models
            .get(&view)
            .ok_or("Stale rigid view")?;
        world
            .entity_mut(entity)
            .insert(world_scene::view_prepare::RigidDriver {
                roots: roots.into(),
                race,
                seats: seats
                    .iter()
                    .map(|s| s.as_flattened().try_into().unwrap())
                    .collect(),
            });
        Ok(())
    }
}

#[test]
fn content_vertex_columns_preserve_uv_and_linear_factor() {
    let mut mesh = Mesh {
        positions: &[[1., 2., 3.]],
        normals: &[[0., 1., 0.]],
        uv: Some(&[[0.2, 0.3]]),
        indices: &[0, 0, 0],
        color: [0.1, 0.4, 0.8, 1.],
        texture: Some(0),
        double_sided: false,
    };
    assert_eq!(
        mesh.columns().unwrap(),
        [1., 2., 3., 0.2, 0.3, 0.1, 0.4, 0.8, 1.]
    );
    mesh.uv = None;
    assert!(mesh.columns().is_err());
}
