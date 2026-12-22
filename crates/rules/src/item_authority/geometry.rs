//! Request geometry sampled from the same resident Driver/road/route owners.
use crate::race_items::{MineLaunch, TrapSite};
use core::Kernel;
use openkart_simulation::{app_runtime as core, race_driver::DriverKernel};
use serde::Serialize;
type V = [f64; 3];
type Result<T> = core::Result<T>;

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

fn flatten_basis(basis: [V; 3]) -> [f64; 9] {
    std::array::from_fn(|i| basis[i / 3][i % 3])
}

fn f(v: f64) -> f64 {
    v as f32 as f64
}
fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| f(a[i] + b[i]))
}
fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| f(a[i] - b[i]))
}
fn scale(a: V, s: f64) -> V {
    a.map(|v| f(v * s))
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn length(a: V) -> f64 {
    f(f(dot(a, a)).sqrt())
}
fn unit(a: V) -> V {
    let n = length(a);
    a.map(|v| f(v / n))
}
fn cross(a: V, b: V) -> V {
    [
        f(a[1] * b[2] - a[2] * b[1]),
        f(a[2] * b[0] - a[0] * b[2]),
        f(a[0] * b[1] - a[1] * b[0]),
    ]
}
fn native(p: V) -> V {
    [p[0], -p[2], p[1]]
}
fn ray<K: Kernel>(k: &mut K, o: V, d: V) -> Result<Option<V>> {
    Ok(k.presentation_ray(o, d)?.map(|h| h.point))
}
// Project the kart and each lateral mine onto the road independently.
pub fn ground_item_point(
    p: V,
    mut road_ray: impl FnMut(V, V) -> Result<Option<V>>,
) -> Result<Option<V>> {
    road_ray([p[0], p[1] + 1., p[2]], [0., -100., 0.])
}
pub fn mine_placements(
    p: V,
    right: V,
    up: V,
    mut road_ray: impl FnMut(V, V) -> Result<Option<V>>,
) -> Result<[Option<V>; 3]> {
    let mut points = [None; 3];
    let Some(base) = ground_item_point(p, &mut road_ray)? else {
        return Ok(points);
    };
    for (point, offset) in points.iter_mut().zip([6., 0., -6.]) {
        let origin = std::array::from_fn(|i| base[i] + right[i] * offset + up[i] * 5.);
        *point = road_ray(origin, [0., -50., 0.])?.map(native);
    }
    Ok(points)
}
pub fn school_mine_placements(
    p: V,
    right: V,
    up: V,
    mut road_ray: impl FnMut(V, V) -> Result<Option<V>>,
) -> Result<[Option<V>; 3]> {
    let Some(base) = ground_item_point(p, &mut road_ray)? else {
        return Ok([None; 3]);
    };
    let left = road_ray(side_origin(base, right, up, 6., 5.), [0., -50., 0.])?.map(native);
    let right = road_ray(side_origin(base, right, up, -6., 5.), [0., -50., 0.])?.map(native);
    Ok([left, Some(native(base)), right])
}

fn side_origin(base: V, right: V, up: V, offset: f64, height: f64) -> V {
    std::array::from_fn(|i| f(base[i] + f(f(right[i] * offset) + f(up[i] * height))))
}

/// Room traps land on the road under the release pose. Side rays can
/// miss independently. Only a dry spread needs a center and launch arc.
pub fn room_mine_placements(
    p: V,
    right: V,
    up: V,
    water: bool,
    mut road_ray: impl FnMut(V, V) -> Result<Option<(V, V)>>,
) -> Result<Vec<TrapSite>> {
    let mut sites = Vec::with_capacity(if water { 2 } else { 3 });
    let down = [0., -100., 0.];
    let above = |p| add(p, [0., 1., 0.]);
    if water {
        for offset in [3., -3.] {
            if let Some((point, normal)) = road_ray(above(add(p, scale(right, offset))), down)? {
                sites.push(TrapSite {
                    fixed: None,
                    point: native(point),
                    normal: native(normal),
                    launch: None,
                });
            }
        }
        return Ok(sites);
    }
    let Some((base, _)) = road_ray(above(p), down)? else {
        return Ok(sites);
    };
    sites.push(TrapSite {
        fixed: None,
        point: native(base),
        normal: native(up),
        launch: Some(MineLaunch::Center(native(up))),
    });
    for offset in [6., -6.] {
        let origin = side_origin(base, right, up, offset, 5.);
        if let Some((point, normal)) = road_ray(origin, [0., -50., 0.])? {
            let control =
                |factor| native(side_origin(base, right, up, f(offset * f(factor)), f(3.8)));
            sites.push(TrapSite {
                fixed: None,
                point: native(point),
                normal: native(normal),
                launch: Some(MineLaunch::Side([native(base), control(0.3), control(0.7)])),
            });
        }
    }
    Ok(sites)
}

// Cloud items sample the current route frame, then apply the authored distance
// along its horizontal tangent.
pub fn cloud_position<K: Kernel>(kernel: &mut K, actor: u32, distance: f64) -> Result<Option<V>> {
    let Some(frame) = kernel.route(|route| route.sample_ahead(actor, 0., 0))? else {
        return Ok(None);
    };
    let forward = [frame[3], 0., frame[5]];
    if length(forward) == 0. {
        return Err("Cloud has no horizontal route direction");
    }
    Ok(Some(native(add(
        frame[..3].try_into().unwrap(),
        scale(unit(forward), distance),
    ))))
}
pub fn route<K: Kernel>(k: &mut K, actor: u32) -> Result<V> {
    route_ahead(k, actor, 200.)
}
pub fn route_ahead<K: Kernel>(k: &mut K, actor: u32, ahead: f64) -> Result<V> {
    let point = k
        .route(|r| r.sample_ahead(actor, ahead, 0))?
        .ok_or("Water bomb lacks a route sample")?;
    let p = native([point[0], point[1], point[2]]);
    if !p.iter().all(|v| v.is_finite()) {
        return Err("Invalid water bomb route endpoint");
    }
    Ok(p)
}
pub fn stage_route<K: Kernel>(kernel: &mut K, start: V, distance: f64) -> Result<V> {
    let point = kernel.route(|route| route.sample_from_start(start, distance))?;
    Ok(native([point[0], point[1], point[2]]))
}
fn contacts<K: Kernel>(k: &mut K, center: V, axes: [V; 3]) -> Result<Vec<V>> {
    let mut out = vec![];
    let mut box_values = [0.; 15];
    box_values[..3].copy_from_slice(&center);
    for i in 0..3 {
        box_values[3 + i * 3..6 + i * 3].copy_from_slice(&axes[i]);
    }
    box_values[12..].fill(0.5);
    let moving = k.physics(|p| Ok(p.io()[15]))?;
    if moving >= 0. {
        out.extend(
            k.dynamic_contacts(moving as u32, &box_values)?
                .into_iter()
                .map(|c| c.normal),
        );
    }
    out.extend(k.static_contacts(&box_values)?);
    Ok(out)
}
fn rolling<K: Kernel>(
    k: &mut K,
    p: V,
    back: V,
    basis: [V; 3],
    speed: f64,
    life: f64,
) -> Result<(V, [f64; 9])> {
    let mut position = sub(p, scale(back, 2.));
    let mut direction = unit([-back[0], 0., -back[2]]);
    let mut velocity = scale(direction, f(speed + 55.));
    let mut elapsed = 0.;
    let mut updated = false;
    while elapsed < life {
        let step = (life - elapsed).min(2.);
        elapsed += step;
        let old = position;
        let mut next = add(old, scale(velocity, f(step / 1000.)));
        let mut blocked = false;
        if let Some(hit) = ray(k, add(next, [0., 2., 0.]), [0., -4., 0.])? {
            next = hit;
            let heading = unit(sub(next, old));
            let right = unit(cross(heading, [0., 1., 0.]));
            let normal = unit(cross(right, heading));
            for normal in contacts(
                k,
                add(next, [0., f(0.5 + f(0.2)), 0.]),
                [right, heading, normal],
            )? {
                if dot(normal, heading) >= 0. || normal[1] >= f(0.65) {
                    continue;
                }
                blocked = true;
                let component = scale(normal, f(dot(velocity, normal)));
                velocity = sub(velocity, scale(component, 2.));
                let speed = f(length(velocity) * f(0.9));
                velocity[1] = 0.;
                velocity = scale(unit(velocity), speed);
            }
            if !blocked {
                position = next;
                direction = heading;
            }
        } else if ray(k, add(next, [0., 2., 0.]), [0., -30., 0.])?.is_some() {
            next[1] = f(next[1] - step / 1000. * length(velocity));
            direction = unit(sub(next, old));
            position = next;
        }
        updated = true;
        if old == position && !blocked {
            break;
        }
    }
    let end_basis = if updated {
        let direction = native(direction);
        let right = unit(cross(direction, [0., 0., 1.]));
        let normal = unit(cross(right, direction));
        [right, direction, normal]
    } else {
        basis
    };
    Ok((native(position), flatten_basis(end_basis)))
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

#[test]
fn room_mines_drop_only_the_sites_that_miss_the_road() -> Result<()> {
    let origin = [0., 2., 4.];
    let right = [1., 0., 0.];
    let up = [0., 1., 0.];
    let mut rays = vec![];
    let mut road = |o: V, d: V| {
        rays.push((o, d));
        Ok((o[0] <= 0.).then_some(([o[0], 1., o[2]], [0., 0.8, 0.6])))
    };
    let dry = room_mine_placements(origin, right, up, false, &mut road)?;
    assert_eq!(dry.len(), 2);
    assert_eq!(dry[0].point, [0., -4., 1.]);
    assert_eq!(dry[0].normal, [0., 0., 1.]);
    assert_eq!(dry[1].point, [-6., -4., 1.]);
    assert_eq!(dry[1].normal, [0., -0.6, 0.8]);
    let wet = room_mine_placements(origin, right, up, true, &mut road)?;
    assert_eq!(wet.len(), 1);
    assert_eq!(wet[0].point, [-3., -4., 1.]);
    let down = [0., -100., 0.];
    let short = [0., -50., 0.];
    assert_eq!(
        rays,
        [
            ([0., 3., 4.], down),
            ([6., 6., 4.], short),
            ([-6., 6., 4.], short),
            ([3., 3., 4.], down),
            ([-3., 3., 4.], down)
        ]
    );
    let mut misses = 0;
    let none = room_mine_placements(origin, right, up, false, |_, _| {
        misses += 1;
        Ok(None)
    })?;
    assert!(none.is_empty());
    assert_eq!(misses, 1);
    Ok(())
}
