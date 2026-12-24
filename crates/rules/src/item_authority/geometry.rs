//! Build the client use request from the current driver pose.
use crate::race_items::geometry::{
    flatten_basis, length, mine_placements, native, ray, rolling, route,
};
use crate::race_items::Point as V;
use openkart_simulation::{
    app_runtime::{Kernel, Result},
    race_driver::DriverKernel,
};
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UseRequest<'a> {
    action: &'static str,
    target_id: &'a str,
    #[serde(flatten)]
    geometry: RequestGeometry,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct RequestGeometry {
    #[serde(skip_serializing_if = "Option::is_none")]
    position: Option<V>,
    #[serde(skip_serializing_if = "Option::is_none")]
    placements: Option<Vec<Option<V>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    placement_basis: Option<[f64; 9]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rolling: Option<[f64; 13]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rolling_end: Option<[f64; 9]>,
}

pub(super) fn request<'a, K: Kernel>(
    driver: &mut DriverKernel<'_, K>,
    item: i32,
    life: f64,
    radius: f64,
    target_id: &'a str,
) -> Result<UseRequest<'a>> {
    let values = driver.kernel().buffer(1, 0, 0, 0, 18, None)?;
    let p: V = values[0..3].try_into().unwrap();
    let right: V = values[9..12].try_into().unwrap();
    let forward: V = values[12..15].try_into().unwrap();
    let up: V = values[15..18].try_into().unwrap();
    let basis = [native(right), native(forward.map(|v| -v)), native(up)];
    let mut geometry = RequestGeometry::default();
    if [0, 1, 43, 8, 25].contains(&item) {
        let half = driver.kernel().buffer(1, 0, 0, 258, 1, None)?[0];
        let offset = half * driver.frame_collision_shape()[1] + radius;
        if !offset.is_finite() || offset <= 0. {
            return Err("Invalid rear footprint");
        }
        geometry.position = Some(native(std::array::from_fn(|i| p[i] - forward[i] * offset)));
    }
    if [17, 45].contains(&item) {
        let points = mine_placements(p, right, up, |origin, direction| {
            ray(driver.kernel(), origin, direction)
        })?;
        geometry.placements = Some(points.to_vec());
    }
    if item == 37 {
        let mut points = vec![];
        for offset in [3., -3.] {
            points.push(
                ray(
                    driver.kernel(),
                    [
                        p[0] + right[0] * offset,
                        p[1] + right[1] * offset + 1.,
                        p[2] + right[2] * offset,
                    ],
                    [0., -100., 0.],
                )?
                .map(native),
            );
        }
        geometry.placements = Some(points);
    }
    if item == 46 {
        geometry.placements = Some(vec![ray(
            driver.kernel(),
            [p[0], p[1] + 1., p[2]],
            [0., -100., 0.],
        )?
        .map(native)]);
        geometry.placement_basis = Some(flatten_basis(basis));
    }
    if [9, 20, 27, 34, 44, 47].contains(&item) {
        let actor = driver.actor;
        geometry.position = Some(route(driver.kernel(), actor)?);
    }
    if [19, 22, 29].contains(&item) {
        let speed = length(native(values[3..6].try_into().unwrap()));
        let mut source = [0.; 13];
        source[..3].copy_from_slice(&native(p));
        source[3..12].copy_from_slice(&flatten_basis(basis));
        source[12] = speed;
        let (position, end) = rolling(driver.kernel(), p, forward.map(|v| -v), basis, speed, life)?;
        geometry.rolling = Some(source);
        geometry.rolling_end = Some(end);
        geometry.position = Some(position);
    }
    Ok(UseRequest {
        action: "use",
        target_id,
        geometry,
    })
}
