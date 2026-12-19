use super::*;

fn classic_tan(angle: f64) -> f64 {
    crate::number_math::tan(angle)
}
/// Existing ClassicAction authored camera; no host view/projection DTO.
pub fn classic_prepare(
    world: &mut World,
    view: u32,
    time: f64,
    scene: u32,
    node: u32,
    values: &[f64],
) -> Result<(), RuntimeError> {
    if !time.is_finite() {
        return Err(error("ClassicAction finite frame time"));
    }
    // Original Scene PRS uses Math.trunc(time)>>>0. A pending RAF may precede
    // the stage's performance.now origin; preserve that signed clock wrap.
    let frame_time = core::number_word(time) as f64;
    let (values, actors) = match values.get(6) {
        Some(4.) if values.len() > 8 => (&values[..8], Some(&values[8..])),
        Some(5.) if values.len() > 20 => (&values[..20], Some(&values[20..])),
        _ => (values, None),
    };
    let projection_mode = values.get(6..);
    let valid_aspect = |aspect: f64| (aspect as f32).is_finite() && aspect as f32 > 0.;
    let (authored_aspect, fixed_pose) = match projection_mode {
        Some([] | [1.]) => (None, None),
        Some([4., aspect]) if actors.is_some() && valid_aspect(*aspect) => (Some(*aspect), None),
        Some([2., aspect]) if valid_aspect(*aspect) => (Some(*aspect), None),
        Some([3., aspect, pose @ ..]) if valid_aspect(*aspect) && pose.len() == 12 => {
            (Some(*aspect), Some(pose))
        }
        Some([5., aspect, pose @ ..])
            if actors.is_some() && valid_aspect(*aspect) && pose.len() == 12 =>
        {
            (Some(*aspect), Some(pose))
        }
        _ => return Err(error("ClassicAction camera projection mode")),
    };
    if values.len() < 6
        || values.iter().any(|v| !v.is_finite())
        || ![0., 1.].contains(&values[0])
        || values[1] <= 0.
        || values[1] >= 180.
        || values[2] <= 0.
        || values[3] <= values[2]
        || values[4..6].iter().any(|v| *v <= 0. || *v > 4096.)
        || fixed_pose.is_some() && values[0] != 0.
    {
        return Err(error("ClassicAction camera binding"));
    }
    let model = get_model(world, view).ok_or_else(|| error("Stale ClassicAction view"))?;
    simulation::validate(world, model.session)?;
    if model.instance.sources.is_empty()
        || model.instance.sources[0].retired
        || model.instance.sources[0].scene != scene
        || match actors {
            Some(_) => !model.instance.role.is_hud_portrait() || model.instance.actors.is_empty(),
            None => model.instance.sources.len() != 1 || !model.instance.actors.is_empty(),
        }
    {
        return Err(error("Foreign ClassicAction scene"));
    }
    let parent = model.instance.sources[0].parent;
    let entity = world
        .get_resource::<core::SceneIndex>()
        .and_then(|index| index.entity(scene))
        .ok_or_else(|| error("Stale ClassicAction camera node"))?;
    // Extract the authored view only after the camera and all of its ancestors
    // have the requested PRS sample. The later frame owns the one full scene
    // publication/callback pass; calling frame here would advance it twice.
    let matrix = if let Some(pose) = fixed_pose {
        // A RenderPanel can set the camera world transform on its scenario.
        // Its row-major affine source uses the same axes as the scene camera.
        [
            pose[0], pose[4], pose[8], 0., pose[1], pose[5], pose[9], 0., pose[2], pose[6],
            pose[10], 0., pose[3], pose[7], pose[11], 1.,
        ]
    } else {
        world
            .get_mut::<core::SceneColumns>(entity)
            .ok_or_else(|| error("Stale ClassicAction camera node"))?
            .instance()
            .sample_with_parent(node, frame_time, parent)
            .map_err(error)?
    };
    let camera = if values.len() == 7 {
        let tangent = classic_tan(crate::authored_panel_camera::half_angle(values[1]));
        let (view_matrix, projection) =
            crate::authored_panel_camera::mirror(&matrix, &values[..6], tangent).map_err(error)?;
        crate::hud_scene::panel(view_matrix, projection)
    } else {
        let f = |v: f64| v as f32 as f64;
        let axis = |offset: usize, sign: f64| {
            [
                f(sign * matrix[offset]),
                f(sign * matrix[offset + 1]),
                f(sign * matrix[offset + 2]),
                f(-sign
                    * (matrix[offset] * matrix[12]
                        + matrix[offset + 1] * matrix[13]
                        + matrix[offset + 2] * matrix[14])),
            ]
        };
        let view_matrix = [axis(0, -1.), axis(8, 1.), axis(4, -1.)].concat();
        let tangent = classic_tan(f(values[1] * f(0.008726639673113823)));
        let near = f(values[2]);
        let far = f(values[3]);
        // Original clips are fixed at 4:3. A persistent scene can instead
        // supply its logical window aspect, independent of GPU buffer size.
        let vertical_ratio = authored_aspect.map_or(f(0.75), |aspect| f(1. / f(aspect)));
        let projection = if values[0] == 0. {
            let width = f(tangent);
            let height = f(width * vertical_ratio);
            let depth = f(far / f(far - near));
            [
                f(1. / width),
                0.,
                0.,
                0.,
                0.,
                f(1. / height),
                0.,
                0.,
                0.,
                0.,
                depth,
                f(-f(depth * near)),
                0.,
                0.,
                1.,
                0.,
            ]
        } else {
            let size = tangent * f(323.22100830078125);
            let width = f(size);
            let height = f(size * vertical_ratio);
            [
                f(2. / width),
                0.,
                0.,
                0.,
                0.,
                f(2. / height),
                0.,
                0.,
                0.,
                0.,
                f(1. / f(far - near)),
                f(near / f(near - far)),
                0.,
                0.,
                0.,
                1.,
            ]
        };
        crate::hud_scene::panel(view_matrix.try_into().unwrap(), projection)
    };
    // The room and its foreground actors use the same camera and frame publication.
    let model = get_model_mut(world, view).unwrap();
    model.instance.role = model.instance.role.as_hud_scene();
    if let Some(inputs) = actors {
        return view_prepare::actor_prepare(
            world,
            view,
            frame_time,
            &camera,
            inputs,
            &values[4..6],
        );
    }
    model.view.viewport.copy_from_slice(&values[4..6]);
    frame(world, view, frame_time, &camera)?;
    activate_prepared_world(world, view).map_err(error)?;
    Ok(())
}
// PARITY-LOCK(classic-action-projection): keep the original ClassicAction
// f32/Number expression order and V8 tangent. Alternative projection libraries
// have NOT_MEASURED gains; validate both existing modes, camera animation,
// signed-zero, reset/resize, visible image and CPU/GPU A/B before replacement.
