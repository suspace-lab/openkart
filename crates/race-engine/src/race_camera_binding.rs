//! Select authored cameras and attach them to the resident race view.
use crate::{resources::ResourceAsset, world_scene, BevyRenderer, RuntimeError, RuntimeErrorExt};
use openkart_resources::track_config;
use openkart_simulation::app_runtime as core;
use serde_json::{json, Value};

pub const READY_CAMERA_PATH: &str = "stage_/common/readyCamera.1s";
const DRIFT_CAMERA_FAR: f64 = 4200.;

/// A project clip must be usable by the follow lens as well as its warm and
/// ready cameras. They have different near planes but share this far policy.
pub fn drift_camera_far(authored: Option<f64>) -> f64 {
    authored
        .filter(|value| value.is_finite() && *value > 1.5)
        .unwrap_or(DRIFT_CAMERA_FAR)
}

/// Project an accepted scalar race camera for a host overlay. This uses the
/// same classic source lens and viewport fit as historical race sampling.
pub fn race_camera_projection(camera: &[f64], viewport: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    let projection =
        crate::race_sample::camera_projection(camera, viewport).map_err(RuntimeError::message)?;
    Ok(projection[..16].to_vec())
}

#[derive(Debug)]
struct AuthoredCamera {
    object: u16,
    optics: [f64; 3],
}

impl AuthoredCamera {
    fn read(camera: &Value) -> Result<Self, RuntimeError> {
        let invalid = || RuntimeError::message("Invalid authored race camera optics or object");
        if camera["projectionMode"] != 0 || camera["animatedOptics"] != false {
            return Err(invalid());
        }
        let object = camera["object"]
            .as_u64()
            .and_then(|id| u16::try_from(id).ok())
            .ok_or_else(invalid)?;
        let number = |name: &str| {
            camera[name]
                .as_f64()
                .filter(|value| value.is_finite())
                .ok_or_else(invalid)
        };
        let optics = [
            number("fieldOfViewDegrees")?,
            number("nearClip")?,
            number("farClip")?,
        ];
        if optics[0] <= 0. || optics[0] >= 180. || optics[1] <= 0. || optics[1] >= optics[2] {
            return Err(invalid());
        }
        Ok(Self { object, optics })
    }

    fn row(&self, scene: u32, node: u32, far_override: Option<f64>) -> [f64; 5] {
        [
            scene.into(),
            node.into(),
            self.optics[0],
            self.optics[1],
            self.optics[2].max(far_override.unwrap_or(self.optics[2])),
        ]
    }
}

pub struct RaceCameraPlan {
    warp: Option<AuthoredCamera>,
    warp_settings: Option<crate::race_modes::WarpSettings>,
    uses_warp: bool,
}

impl RaceCameraPlan {
    const READY_ONLY: Self = Self {
        warp: None,
        warp_settings: None,
        uses_warp: false,
    };

    pub fn from_track(
        track: &ResourceAsset,
        model_name: &str,
        config: Option<&Value>,
        sections: &[String],
    ) -> Result<Self, RuntimeError> {
        let source = track.track_data("warpCamera", -1, false, false)?;
        let warp: Value = serde_json::from_str(&source).map_err(|error| error.to_string())?;
        Self::from_projection(&warp, model_name, config, sections)
    }

    fn from_projection(
        warp: &Value,
        model_name: &str,
        config: Option<&Value>,
        sections: &[String],
    ) -> Result<Self, RuntimeError> {
        let uses_warp = sections.iter().any(|section| section == "warpnext");
        let filename = crate::race_environment::track_config_stem(model_name);
        let settings = match (uses_warp, config) {
            (true, Some(root)) => {
                track_config::run("warp", &json!({"root":root,"filename":filename}))?
            }
            _ => Value::Null,
        };
        let warp = if warp.is_null() {
            if uses_warp && settings["inType"] != "fairy" {
                return Err(RuntimeError::message(
                    "Ordinary warp requires authored warpnextcamera_cam",
                ));
            }
            None
        } else {
            if warp["className"] != "ReCamera" {
                return Err(RuntimeError::message("warpnextcamera_cam is not ReCamera"));
            }
            Some(AuthoredCamera::read(warp)?)
        };
        let warp_settings = serde_json::from_value(settings).map_err(|error| error.to_string())?;
        Ok(Self {
            warp,
            warp_settings,
            uses_warp,
        })
    }
}

impl BevyRenderer {
    /// Bind the authored opening camera for a course without a warp camera,
    /// such as Drift. The view owns the installed scene and its playback.
    pub fn map_authored_ready_camera(
        &mut self,
        view: u32,
        ready: &ResourceAsset,
        far: Option<f64>,
    ) -> Result<(), RuntimeError> {
        self.map_authored_race_cameras(
            view,
            &RaceCameraPlan::READY_ONLY,
            ready,
            0,
            |_| None,
            Some(drift_camera_far(far)),
            None,
        )
    }

    /// Ready uses a frozen source layout owned by this view. Warp borrows the
    /// admitted track scene so authored world-space camera ancestry stays live.
    /// The supplied lookup maps its Object47 IDs to nodes of that same scene.
    pub fn map_authored_race_cameras(
        &mut self,
        view: u32,
        plan: &RaceCameraPlan,
        ready: &ResourceAsset,
        track_scene: u32,
        track_node: impl Fn(u16) -> Option<u32>,
        far: Option<f64>,
        live_race: Option<u32>,
    ) -> Result<(), RuntimeError> {
        bind_authored_race_cameras(
            &mut *self.main_world()?,
            view,
            plan,
            ready,
            track_scene,
            track_node,
            far,
            live_race,
        )
    }
}

fn bind_authored_race_cameras(
    world: &mut bevy::prelude::World,
    view: u32,
    plan: &RaceCameraPlan,
    ready: &ResourceAsset,
    track_scene: u32,
    track_node: impl Fn(u16) -> Option<u32>,
    far: Option<f64>,
    live_race: Option<u32>,
) -> Result<(), RuntimeError> {
    let requirements: Value =
        serde_json::from_str(&ready.scene_requirements()?).map_err(|error| error.to_string())?;
    if requirements["rootKind"] != "node" {
        return Err(RuntimeError::message(
            "Ready camera resource is not a scene node",
        ));
    }
    let root = requirements["rootObject"]
        .as_u64()
        .and_then(|id| u16::try_from(id).ok())
        .ok_or_else(|| RuntimeError::message("Invalid ready camera root object"))?;
    let camera = AuthoredCamera::read(&requirements["authoredCamera"])?;
    let compiled = crate::asset_core_scene::compile(&ready.graph, &[root.into()])
        .map_err(RuntimeError::message)?;
    let node = compiled
        .objects
        .iter()
        .position(|&object| object == camera.object)
        .ok_or_else(|| RuntimeError::message("Ready camera is outside its authored scene"))?;
    let warp = plan
        .warp
        .as_ref()
        .map(|warp| {
            track_node(warp.object)
                .map(|node| warp.row(track_scene, node, None))
                .ok_or_else(|| {
                    RuntimeError::message("Warp camera is outside the admitted track scene")
                })
        })
        .transpose()?;
    let model = world_scene::get_model(world, view)
        .ok_or_else(|| RuntimeError::message("Stale race camera view"))?;
    let session = model.session;
    crate::simulation::validate(world, session)?;
    if model.instance.race_camera.ready.is_some() {
        return Err(RuntimeError::message("Ready camera already configured"));
    }
    if let Some(race) = live_race.filter(|_| plan.uses_warp) {
        crate::race_lifecycle::closed::validate_embedded_warp(world, session, race)?;
    }
    let ready_scene = compiled.install(world).map_err(RuntimeError::message)?;
    let mut rows = Vec::from(camera.row(ready_scene, node as u32, far));
    rows.extend(warp.into_iter().flatten());
    let result = world_scene::view_prepare::race_camera(world, view, &rows);
    if result.is_err() {
        core::scenes::dispose(world, ready_scene);
        return result;
    }
    let model = world_scene::get_native_model_mut(world, view).unwrap();
    model.instance.owned_scenes.push(ready_scene);
    model.instance.race_camera.default_far = far;
    if let Some(race) = live_race.filter(|_| plan.uses_warp) {
        crate::race_lifecycle::closed::configure_embedded_warp(
            world,
            session,
            race,
            plan.warp_settings.clone(),
            warp.is_some(),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_projection_keeps_the_classic_lens_and_fits_each_viewport_once() {
        let camera = [1., 2., 3., 0., 0., 0., 1., 90., 1., 101.];
        let standard = race_camera_projection(&camera, &[800., 600.]).unwrap();
        let wide = race_camera_projection(&camera, &[1600., 900.]).unwrap();
        let tall = race_camera_projection(&camera, &[600., 800.]).unwrap();
        let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-12);
        close(standard[0], 0.75);
        close(standard[5], 1.);
        close(wide[0], 0.5625);
        close(wide[5], standard[5]);
        close(tall[0], standard[0]);
        close(tall[5], 0.5625);
        assert_eq!(&wide[10..16], &standard[10..16]);
        assert_eq!(
            race_camera_projection(&camera, &[800., 600.]).unwrap(),
            standard
        );
        assert!(race_camera_projection(&camera[..9], &[800., 600.]).is_err());
        assert!(race_camera_projection(&camera, &[800., 0.]).is_err());
    }

    #[test]
    fn ready_only_uses_the_authored_camera_without_a_track_source() {
        use bevy::prelude::World;
        use openkart_resources::asset_graph::AssetGraph;
        use std::collections::BTreeMap;

        let mut world = World::new();
        world.init_resource::<crate::simulation::Owner>();
        crate::simulation::initialize(&mut world);
        world.init_resource::<crate::views::Handles>();
        world.init_resource::<crate::gpu_publication::Queue>();
        let session = crate::simulation::begin(&mut world).unwrap();
        let asset = |with_camera| {
            let mut node = json!({
                "kind":"node","className":"Relement","name":"fixture",
                "position":[0.,0.,0.],"scale":[1.,1.,1.],
                "transform":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]],
                "serializedBoundsOverride":0.,"cullingTraversalMode":0.,"nodeEnabled":1.,
                "bounds0":{"min":[0.,0.,0.],"max":[0.,0.,0.]},
                "slots":[null,null,null,null,null,null,null,null,null,null,null],
                "children":[]
            });
            if with_camera {
                node["className"] = json!("ReCamera");
                node["camera"] = json!({
                    "projectionMode":0, "fieldOfViewDegrees":75., "nearClip":1., "farClip":1000.
                });
            }
            ResourceAsset::from_graph(
                AssetGraph {
                    root: json!({"root":{"$objectValue":1}}),
                    objects: BTreeMap::from([(1, node)]).into(),
                    fields: Default::default(),
                    base: None,
                    road_records: Default::default(),
                },
                0,
            )
            .unwrap()
        };
        let ready = asset(true);
        let missing = asset(false);
        let bind = |world: &mut World, view, asset: &ResourceAsset, far| {
            bind_authored_race_cameras(
                world,
                view,
                &RaceCameraPlan::READY_ONLY,
                asset,
                0,
                |_| panic!("Ready-only does not resolve track nodes"),
                far,
                None,
            )
        };
        for (override_far, expected) in [(None, 1000.), (Some(250.), 1000.), (Some(4200.), 4200.)] {
            let view = crate::views::create_view(&mut world).unwrap();
            world_scene::create(&mut world, view, session, false).unwrap();
            assert!(bind(&mut world, view, &missing, override_far).is_err());
            let before = world_scene::get_model(&world, view).unwrap();
            assert!(
                before.instance.race_camera.ready.is_none()
                    && before.instance.owned_scenes.is_empty()
            );
            bind(&mut world, view, &ready, override_far).unwrap();
            let model = world_scene::get_model(&world, view).unwrap();
            let (scene, node, optics) = model.instance.race_camera.ready.unwrap();
            assert_eq!(optics, [75., 1., expected]);
            assert!(model.instance.race_camera.warp.is_none());
            assert_eq!(model.instance.owned_scenes, [scene]);
            assert!(bind(&mut world, view, &ready, override_far).is_err());
            world_scene::dispose(&mut world, view).unwrap();
            assert!(core::scenes::matrix(&world, scene, node).is_none());
        }
    }

    #[test]
    fn ordinary_warp_demands_authored_perspective_and_keeps_far_clip() {
        let route = ["warpnext".to_owned()];
        assert!(RaceCameraPlan::from_projection(&Value::Null, "track.1s", None, &route).is_err());
        let mut camera = json!({"className":"ReCamera", "object":7,"projectionMode":0,
            "animatedOptics":false,"fieldOfViewDegrees":70., "nearClip":1., "farClip":200.});
        let plan = RaceCameraPlan::from_projection(&camera, "track.1s", None, &route).unwrap();
        assert_eq!(plan.warp.unwrap().row(1, 2, None), [1., 2., 70., 1., 200.]);
        camera["animatedOptics"] = true.into();
        assert!(RaceCameraPlan::from_projection(&camera, "track.1s", None, &route).is_err());
        assert!(
            !RaceCameraPlan::from_projection(&Value::Null, "track.1s", None, &[])
                .unwrap()
                .uses_warp
        );
    }
}
