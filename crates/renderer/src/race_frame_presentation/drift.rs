//! Ordinary solo Drift frame choices. The renderer keeps the map, road-light
//! grid and camera input associated with their existing scene and race owners.

use super::{Antialiasing, WorldDraw};
use crate::{race_lifecycle, world_scene, BevyRenderer, RuntimeError, RuntimeErrorExt};
use bevy::prelude::{Component, Entity, World};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RoadLightBounds {
    size: usize,
    min_x: f64,
    max_x: f64,
    min_z: f64,
    max_z: f64,
}

#[derive(Component)]
struct RoadLight {
    bounds: RoadLightBounds,
    rgba: Vec<u8>,
}

impl RoadLight {
    fn new(bounds: RoadLightBounds, rgba: &[u8]) -> Result<Self, RuntimeError> {
        let n = bounds.size;
        if n < 4
            || n.checked_mul(n).and_then(|pixels| pixels.checked_mul(4)) != Some(rgba.len())
            || ![bounds.min_x, bounds.max_x, bounds.min_z, bounds.max_z]
                .into_iter()
                .all(f64::is_finite)
            || !((bounds.max_x - bounds.min_x).is_finite() && bounds.max_x > bounds.min_x)
            || !((bounds.max_z - bounds.min_z).is_finite() && bounds.max_z > bounds.min_z)
        {
            return Err(RuntimeError::message("Invalid Drift road light grid"));
        }
        Ok(Self {
            bounds,
            rgba: rgba.to_vec(),
        })
    }

    fn sample(&self, [x, z]: [f64; 2]) -> Option<[f32; 4]> {
        let RoadLightBounds {
            size: n,
            min_x,
            max_x,
            min_z,
            max_z,
        } = self.bounds;
        if !(min_x..=max_x).contains(&x) || !(min_z..=max_z).contains(&z) {
            return None;
        }
        let coordinate = |value: f64, min: f64, max: f64| {
            (((value - min) / (max - min)) * n as f64 - 0.5).clamp(0., (n - 1) as f64)
        };
        let u = coordinate(x, min_x, max_x);
        let v = coordinate(z, min_z, max_z);
        let (x0, z0) = (u.floor() as usize, v.floor() as usize);
        let (x1, z1) = ((x0 + 1).min(n - 1), (z0 + 1).min(n - 1));
        let (tx, tz) = (u - x0 as f64, v - z0 as f64);
        let lerp = |a, b, t| a * (1. - t) + b * t;
        let pixel =
            |x: usize, z: usize, channel: usize| f64::from(self.rgba[(z * n + x) * 4 + channel]);
        let channel = |c| {
            lerp(
                lerp(pixel(x0, z0, c), pixel(x1, z0, c), tx),
                lerp(pixel(x0, z1, c), pixel(x1, z1, c), tx),
                tz,
            ) / 255.
        };
        let shade = ((1. - channel(3) - 0.15_f64) / 0.65).clamp(0., 1.);
        Some([
            channel(0) as f32,
            channel(1) as f32,
            channel(2) as f32,
            (shade * shade * (3. - 2. * shade)) as f32,
        ])
    }
}

fn source(
    world: &World,
    session: u32,
    race: u32,
    view: u32,
) -> Result<(Entity, bool), RuntimeError> {
    if !race_lifecycle::read(world, session, race).is_some_and(|life| life.is_ordinary_solo()) {
        return Err(RuntimeError::message(
            "Drift presentation requires an ordinary solo race",
        ));
    }
    let model = world_scene::get_model(world, view)
        .filter(|model| model.session == session && model.instance.drift_pbr.is_some())
        .ok_or_else(|| {
            RuntimeError::message("Drift presentation requires its resident PBR view")
        })?;
    Ok((
        world_scene::model_entity(world, view)?,
        model.instance.depth16,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct FrameRequest {
    sample_position: [f64; 2],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DriftFrame {
    clear_color: [f32; 4],
    world: WorldDraw,
    toon_tint: Option<[f32; 4]>,
}

impl DriftFrame {
    pub(super) fn depth_resolve(&self) -> bool {
        self.world.depth_resolve
    }
}

pub(super) fn frame(
    world: &World,
    session: u32,
    race: u32,
    view: u32,
    antialiasing: Antialiasing,
    direct_outlines: bool,
    request: FrameRequest,
) -> Result<DriftFrame, RuntimeError> {
    let (entity, depth16) = source(world, session, race, view)?;
    Ok(DriftFrame {
        // Match the admitted browser's transparent world clear independently
        // of the outer compositor's previous color and alpha.
        clear_color: [0., 0., 0., 0.],
        world: WorldDraw::plan(depth16, antialiasing.enabled(), direct_outlines, true),
        toon_tint: world
            .get::<RoadLight>(entity)
            .and_then(|grid| grid.sample(request.sample_position)),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WarmRequest {
    position: [f64; 3],
    forward: [f64; 3],
    camera_far: Option<f64>,
    antialiasing: Antialiasing,
    direct_outlines: bool,
}

#[derive(Debug, PartialEq, Serialize)]
struct WarmCamera {
    position: [f64; 3],
    target: [f64; 3],
    fov: f64,
    near: f64,
    far: f64,
}

fn warm_camera(request: &WarmRequest) -> Result<WarmCamera, RuntimeError> {
    let [x, y, z] = request.position;
    let [fx, _, fz] = request.forward;
    let camera = WarmCamera {
        position: [x - fx * 5., y + 2., z - fz * 5.],
        target: [x, y + 0.8, z],
        fov: 55.,
        near: 0.1,
        far: crate::race_camera_binding::drift_camera_far(request.camera_far),
    };
    if !camera
        .position
        .into_iter()
        .chain(camera.target)
        .chain([camera.far])
        .all(f64::is_finite)
        || camera.far <= camera.near
    {
        return Err(RuntimeError::message("Invalid Drift warm camera"));
    }
    Ok(camera)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WarmPlan {
    time_ms: u32,
    camera: WarmCamera,
    world: WorldDraw,
    toon_tint: Option<[f32; 4]>,
}

impl BevyRenderer {
    /// Install the decoded grid once on its admitted view. The view owns its
    /// lifetime. The host still handles reading and decoding the package bytes.
    pub fn normal_race_drift_road_light(
        &mut self,
        session: u32,
        race: u32,
        view: u32,
        bounds: &str,
        rgba: &[u8],
    ) -> Result<(), RuntimeError> {
        let bounds =
            serde_json::from_str(bounds).map_err(|err| RuntimeError::message(&err.to_string()))?;
        let mut world = self.main_world()?;
        let (entity, _) = source(&world, session, race, view)?;
        world
            .entity_mut(entity)
            .insert(RoadLight::new(bounds, rgba)?);
        Ok(())
    }

    /// Plan a time-zero preview without advancing or invalidating the live view.
    pub fn normal_race_drift_warm_json(
        &mut self,
        session: u32,
        race: u32,
        view: u32,
        request: &str,
    ) -> Result<String, RuntimeError> {
        let request: WarmRequest =
            serde_json::from_str(request).map_err(|err| RuntimeError::message(&err.to_string()))?;
        let world = self.main_world()?;
        let (entity, depth16) = source(&world, session, race, view)?;
        let [x, _, z] = request.position;
        let plan = WarmPlan {
            time_ms: 0,
            camera: warm_camera(&request)?,
            world: WorldDraw::plan(
                depth16,
                request.antialiasing.enabled(),
                request.direct_outlines,
                true,
            ),
            toon_tint: world
                .get::<RoadLight>(entity)
                .and_then(|grid| grid.sample([x, z])),
        };
        serde_json::to_string(&plan).map_err(|err| RuntimeError::message(&err.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn depth_and_direct_paths_are_independent_for_all_eight_device_combinations() {
        use super::super::WorldMode::{DirectD16Resolve, DirectD32, OffscreenCopy};
        use Antialiasing::{Fxaa, Off};

        for (depth16, aa, direct_outlines, mode, direct, depth_resolve) in [
            (false, Off, false, DirectD32, true, false),
            (false, Off, true, DirectD32, true, false),
            (false, Fxaa, false, OffscreenCopy, false, false),
            (false, Fxaa, true, DirectD32, true, false),
            (true, Off, false, DirectD16Resolve, true, true),
            (true, Off, true, DirectD16Resolve, true, true),
            (true, Fxaa, false, OffscreenCopy, false, false),
            (true, Fxaa, true, OffscreenCopy, false, false),
        ] {
            assert_eq!(
                WorldDraw::plan(depth16, aa.enabled(), direct_outlines, true),
                WorldDraw {
                    mode,
                    direct,
                    depth16,
                    depth_resolve,
                    split_outlines: aa == Fxaa,
                }
            );
        }
        assert_eq!(
            WorldDraw::plan(false, Antialiasing::Smaa.enabled(), true, true).mode,
            DirectD32
        );
    }

    fn bounds() -> RoadLightBounds {
        RoadLightBounds {
            size: 4,
            min_x: 0.,
            max_x: 40.,
            min_z: 0.,
            max_z: 40.,
        }
    }

    #[test]
    fn road_light_matches_across_cells_and_returns_no_tint_outside() {
        let mut rgba = [255; 64];
        rgba[20..24].copy_from_slice(&[128, 192, 64, 134]);
        rgba[40..44].copy_from_slice(&[51, 102, 153, 0]);
        let grid = RoadLight::new(bounds(), &rgba).unwrap();
        let shade = ((1. - 134. / 255. - 0.15) / 0.65_f64).clamp(0., 1.);
        assert_eq!(grid.sample([5., 5.]), Some([1., 1., 1., 0.]));
        assert_eq!(
            grid.sample([15., 15.]),
            Some([
                128. / 255.,
                192. / 255.,
                64. / 255.,
                (shade * shade * (3. - 2. * shade)) as f32
            ])
        );
        assert_eq!(grid.sample([25., 25.]), Some([0.2, 0.4, 0.6, 1.]));
        let interpolated = grid.sample([20., 25.]).unwrap();
        assert_eq!(interpolated[..3], [0.6, 0.7, 0.8]);
        let shade = (0.5 - 0.15) / 0.65_f64;
        assert_eq!(interpolated[3], (shade * shade * (3. - 2. * shade)) as f32);
        assert_eq!(grid.sample([40., 40.]), Some([1., 1., 1., 0.]));
        assert_eq!(grid.sample([40.01, 5.]), None);
        assert_eq!(grid.sample([5., f64::NAN]), None);
        assert!(RoadLight::new(bounds(), &rgba[..63]).is_err());
        assert!(RoadLight::new(
            RoadLightBounds {
                max_x: 0.,
                ..bounds()
            },
            &rgba
        )
        .is_err());
    }

    #[test]
    fn warm_camera_matches_fixed_browser_start_and_does_not_use_live_camera() {
        let mut request = WarmRequest {
            position: [71.068802, 26.850002, -401.050690],
            forward: [0.0000036, 0., -1.],
            camera_far: None,
            antialiasing: Antialiasing::Off,
            direct_outlines: false,
        };
        let camera = warm_camera(&request).unwrap();
        for (actual, expected) in camera.position.into_iter().chain(camera.target).zip([
            71.068784,
            28.850002,
            -396.050690,
            71.068802,
            27.650002,
            -401.050690,
        ]) {
            assert!((actual - expected).abs() < 1e-6);
        }
        assert_eq!([camera.fov, camera.near, camera.far], [55., 0.1, 4200.]);
        request.camera_far = Some(1800.);
        assert_eq!(warm_camera(&request).unwrap().far, 1800.);
        request.camera_far = Some(0.1);
        assert_eq!(warm_camera(&request).unwrap().far, 4200.);
    }

    #[test]
    fn resident_drift_frame_uses_view_format_and_world_release_drops_its_grid() {
        let mut world = World::new();
        world.init_resource::<crate::simulation::Owner>();
        crate::simulation::initialize(&mut world);
        world.init_resource::<crate::views::Handles>();
        world.init_resource::<crate::gpu_publication::Queue>();
        world.init_resource::<race_lifecycle::Sessions>();
        let session = crate::simulation::begin(&mut world).unwrap();
        let race = race_lifecycle::create(&mut world, session, &[], false).unwrap();
        let view = crate::views::create_view(&mut world).unwrap();
        world_scene::create(&mut world, view, session, false).unwrap();
        let plan = |world: &World, sample_position| {
            frame(
                world,
                session,
                race,
                view,
                Antialiasing::Off,
                false,
                FrameRequest { sample_position },
            )
        };
        assert!(plan(&world, [5., 5.]).is_err());
        world_scene::drift_pbr(&mut world, view, "{}").unwrap();
        let (entity, _) = source(&world, session, race, view).unwrap();
        assert!(source(&world, session, race + 1, view).is_err());
        assert_eq!(plan(&world, [5., 5.]).unwrap().toon_tint, None);
        let rgba = [64, 68, 78, 255].repeat(16);
        world
            .entity_mut(entity)
            .insert(RoadLight::new(bounds(), &rgba).unwrap());
        let observed = serde_json::to_value(plan(&world, [5., 5.]).unwrap()).unwrap();
        assert_eq!(observed["clearColor"], json!([0., 0., 0., 0.]));
        assert_eq!(
            observed["world"],
            json!({"mode":"directD32", "direct":true, "depth16":false, "depthResolve":false, "splitOutlines":false})
        );
        assert_eq!(
            observed["toonTint"],
            json!([64_f32 / 255., 68_f32 / 255., 78_f32 / 255., 0.])
        );
        assert_eq!(plan(&world, [-1., 5.]).unwrap().toon_tint, None);
        world_scene::dispose(&mut world, view).unwrap();
        assert!(world.get::<RoadLight>(entity).is_none());
        assert!(plan(&world, [5., 5.]).is_err());
    }
}
