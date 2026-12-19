//! Pure authored minimap projection, marker basis, and smoothing math.

use crate::display::Rect;

fn f(v: f64) -> f64 {
    v as f32 as f64
}

fn neg(v: f64) -> f64 {
    if v == 0.0 {
        0.0
    } else {
        f(-v)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quat {
    pub w: f64,
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimapSource {
    pub canvas_width: f64,
    pub canvas_height: f64,
    pub center_x: f64,
    pub center_y: f64,
    pub scale: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimapBody {
    pub position: Vec3,
    pub right: Vec3,
    pub forward: Vec3,
    pub up: Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimapSmoothing {
    pub orientation: Quat,
    pub tick_ms: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimapFrame {
    pub smoothing: MinimapSmoothing,
    pub marker_matrix: [f64; 16],
    pub view: [f64; 12],
}

pub const MINIMAP_PROJECTION_XY: f64 = 1.0000011920928955;
pub const MINIMAP_MARKER_DISTANCE: f64 = 96.0;
pub const MINIMAP_MARKER_FACTOR: f64 = 1.0;

pub fn minimap_projection_depth() -> f64 {
    f(f(800.0) / f(799.0))
}

/// Exact authored minimap projection matrix (`minimapProjection`).
pub fn minimap_projection() -> [f64; 16] {
    let d = minimap_projection_depth();
    [
        MINIMAP_PROJECTION_XY,
        0.0,
        0.0,
        0.0,
        0.0,
        MINIMAP_PROJECTION_XY,
        0.0,
        0.0,
        0.0,
        0.0,
        d,
        f(-d),
        0.0,
        0.0,
        1.0,
        0.0,
    ]
}

pub fn normalize(v: Vec3) -> Vec3 {
    let length = f((f(f(v.x * v.x) + f(v.y * v.y)) + f(v.z * v.z)).sqrt());
    if length == 0.0 {
        v
    } else {
        Vec3::new(f(v.x / length), f(v.y / length), f(v.z / length))
    }
}

pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(
        f(f(a.y * b.z) - f(a.z * b.y)),
        f(f(a.z * b.x) - f(a.x * b.z)),
        f(f(a.x * b.y) - f(a.y * b.x)),
    )
}

pub fn subtract(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(f(a.x - b.x), f(a.y - b.y), f(a.z - b.z))
}

pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(f(a.x + b.x), f(a.y + b.y), f(a.z + b.z))
}

pub fn scale(v: Vec3, s: f64) -> Vec3 {
    Vec3::new(f(v.x * s), f(v.y * s), f(v.z * s))
}

pub fn dot(a: Vec3, b: Vec3) -> f64 {
    f(f(f(a.x * b.x) + f(a.y * b.y)) + f(a.z * b.z))
}

pub fn planar_direction(v: Vec3) -> Vec3 {
    normalize(Vec3::new(neg(v.x), neg(v.y), 0.0))
}

pub fn to_client(v: Vec3) -> Vec3 {
    Vec3::new(f(v.x), f(-v.z), f(v.y))
}

/// `followBodyBasis` returns rows for each client axis column.
pub fn follow_body_basis(body: &MinimapBody) -> [Vec3; 3] {
    let right = to_client(body.right);
    let forward = to_client(body.forward);
    let back = Vec3::new(neg(forward.x), neg(forward.y), neg(forward.z));
    let up = to_client(body.up);
    [
        Vec3::new(right.x, back.x, up.x),
        Vec3::new(right.y, back.y, up.y),
        Vec3::new(right.z, back.z, up.z),
    ]
}

pub fn follow_basis_column(basis: &[Vec3; 3], index: usize) -> Vec3 {
    let axis = |v: &Vec3| match index {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    };
    Vec3::new(axis(&basis[0]), axis(&basis[1]), axis(&basis[2]))
}

pub fn follow_quaternion(basis: &[Vec3; 3]) -> Quat {
    let m00 = basis[0].x;
    let m10 = basis[1].x;
    let m20 = basis[2].x;
    let m01 = basis[0].y;
    let m11 = basis[1].y;
    let m21 = basis[2].y;
    let m02 = basis[0].z;
    let m12 = basis[1].z;
    let m22 = basis[2].z;
    let trace = f(f(m00 + m11) + m22);
    if trace > 0.0 {
        let root = f(f(trace + f(1.0)).sqrt());
        let scale = f(f(0.5) / root);
        return Quat {
            w: f(root * f(0.5)),
            x: f(f(m12 - m21) * scale),
            y: f(f(m20 - m02) * scale),
            z: f(f(m01 - m10) * scale),
        };
    }
    let diagonal = [m00, m11, m22];
    let mut i = 0;
    if diagonal[1] > diagonal[i] {
        i = 1;
    }
    if diagonal[2] > diagonal[i] {
        i = 2;
    }
    let j = (i + 1) % 3;
    let k = (j + 1) % 3;
    let matrix = [[m00, m10, m20], [m01, m11, m21], [m02, m12, m22]];
    let root = f(f(f(f(diagonal[i] - diagonal[j]) - diagonal[k]) + f(1.0)).sqrt());
    let scale = f(f(0.5) / root);
    let mut q = [0.0; 3];
    q[i] = f(root * f(0.5));
    q[j] = f(f(matrix[j][i] + matrix[i][j]) * scale);
    q[k] = f(f(matrix[k][i] + matrix[i][k]) * scale);
    Quat {
        w: f(f(matrix[k][j] - matrix[j][k]) * scale),
        x: q[0],
        y: q[1],
        z: q[2],
    }
}

pub fn quaternion_basis(q: Quat) -> [Vec3; 3] {
    let (xx, yy, zz) = (f(q.x * q.x), f(q.y * q.y), f(q.z * q.z));
    let (xy, xz, yz) = (f(q.x * q.y), f(q.x * q.z), f(q.y * q.z));
    let (wx, wy, wz) = (f(q.w * q.x), f(q.w * q.y), f(q.w * q.z));
    let two = f(2.0);
    [
        Vec3::new(
            f(f(1.0) - f(two * f(yy + zz))),
            f(two * f(xy + wz)),
            f(two * f(xz - wy)),
        ),
        Vec3::new(
            f(two * f(xy - wz)),
            f(f(1.0) - f(two * f(xx + zz))),
            f(two * f(yz + wx)),
        ),
        Vec3::new(
            f(two * f(xz + wy)),
            f(two * f(yz - wx)),
            f(f(1.0) - f(two * f(xx + yy))),
        ),
    ]
}

pub fn quaternion_dot(a: Quat, b: Quat) -> f64 {
    f(f(f(f(a.x * b.x) + f(a.w * b.w)) + f(a.y * b.y)) + f(a.z * b.z))
}

pub fn scale_quat(q: Quat, s: f64) -> Quat {
    Quat {
        w: f(q.w * s),
        x: f(q.x * s),
        y: f(q.y * s),
        z: f(q.z * s),
    }
}

pub fn interpolate_quaternion(a: Quat, b: Quat, t: f64) -> Quat {
    const CURVE_A: f64 = f32::from_bits(0x3f52a2d1) as f64;
    const CURVE_B: f64 = f32::from_bits(0x3f15e2d1) as f64;
    const NORM_CENTER: f64 = f32::from_bits(0x3f758559) as f64;
    const NORM_SLOPE: f64 = f32::from_bits(0xbf0852f1) as f64;
    const NORM_OFFSET: f64 = f32::from_bits(0x3f82be63) as f64;
    const NORM_FIRST: f64 = f32::from_bits(0x3f6a4b55) as f64;
    const NORM_SECOND: f64 = f32::from_bits(0x3f26f151) as f64;
    let dot = quaternion_dot(b, a);
    let curve = f(f(1.0) - f(dot * CURVE_A));
    let weight = f(f(curve * curve) * CURVE_B);
    let shape = |x: f64| f(f(f(f(f(f(x + x) - f(3.0)) * f(weight * x)) + f(1.0)) + weight) * x);
    let fraction = if t > f(0.5) {
        f(f(1.0) - shape(f(f(1.0) - t)))
    } else {
        shape(t)
    };
    let mut q = Quat {
        w: f(f(f(b.w - a.w) * fraction) + a.w),
        x: f(f(f(b.x - a.x) * fraction) + a.x),
        y: f(f(f(b.y - a.y) * fraction) + a.y),
        z: f(f(f(b.z - a.z) * fraction) + a.z),
    };
    let norm = f(f(f(f(q.w * q.w) + f(q.x * q.x)) + f(q.y * q.y)) + f(q.z * q.z));
    let refine = |x: f64| f(f(f(f(f(x * x) * norm) - NORM_CENTER) * NORM_SLOPE) + NORM_OFFSET);
    let mut scale = f(f(f(norm - NORM_CENTER) * NORM_SLOPE) + NORM_OFFSET);
    if norm <= NORM_FIRST {
        scale = f(scale * refine(scale));
        if norm <= NORM_SECOND {
            scale = f(scale * refine(scale));
        }
    }
    q = scale_quat(q, scale);
    q
}

pub fn marker_scale(distance: f64, marker_factor: f64) -> Result<f64, String> {
    if !distance.is_finite()
        || distance <= 0.0
        || !marker_factor.is_finite()
        || marker_factor <= 0.0
    {
        return Err("Minimap marker scale must be positive".into());
    }
    Ok(f(f(distance / f(96.0)) * f(marker_factor)))
}

pub fn marker_depth(participant_index: usize) -> Result<f64, String> {
    if participant_index > 8 {
        return Err("Minimap marker participant index out of range".into());
    }
    Ok(f(f(10.0) - f(f(participant_index as f64) * f(0.1))))
}

pub fn marker_render_order(participant_index: usize) -> Result<u32, String> {
    if participant_index > 8 {
        return Err("Minimap marker participant index out of range".into());
    }
    Ok((9 - participant_index) as u32)
}

/// Port of `updateMinimapFrame`: smoothed orientation, marker world matrix and
/// the planar view matrix used by the minimap scene camera.
pub fn update_minimap_frame(
    previous: Option<MinimapSmoothing>,
    time_ms: f64,
    source: &MinimapSource,
    body: &MinimapBody,
    depth: f64,
) -> Result<MinimapFrame, String> {
    if !time_ms.is_finite()
        || time_ms < 0.0
        || !source.canvas_width.is_finite()
        || !source.canvas_height.is_finite()
        || !source.scale.is_finite()
        || source.scale <= 0.0
    {
        return Err("Invalid minimap frame input".into());
    }
    let tick = time_ms.trunc() as u32;
    let basis = follow_body_basis(body);
    update_client_frame(
        previous,
        tick,
        source,
        to_client(body.position),
        basis,
        depth,
    )
}

/// Prepare the retained scene from its already converted client-space pose.
pub fn update_client_frame(
    previous: Option<MinimapSmoothing>,
    tick: u32,
    source: &MinimapSource,
    position: Vec3,
    basis: [Vec3; 3],
    depth: f64,
) -> Result<MinimapFrame, String> {
    let target = follow_quaternion(&basis);
    let mut orientation = previous.map_or(target, |p| p.orientation);
    if let Some(prev) = previous {
        if quaternion_dot(orientation, target) < 0.0 {
            orientation = scale_quat(orientation, f(-1.0));
        }
        let elapsed = tick.wrapping_sub(prev.tick_ms);
        let fraction = 1.0_f64.min(f(f(f64::from(elapsed)) / f(1500.0)));
        orientation = interpolate_quaternion(orientation, target, fraction);
    }
    let map_position = Vec3::new(
        f(f(source.canvas_width * 0.5) + f(position.x - source.center_x)),
        f(f(source.canvas_height * 0.5) + f(position.y - source.center_y)),
        0.0,
    );
    let forward = planar_direction(follow_basis_column(&basis, 1));
    let right = normalize(cross(forward, Vec3::new(0.0, 0.0, 1.0)));
    let up = normalize(cross(right, forward));
    let factor = marker_scale(MINIMAP_MARKER_DISTANCE, MINIMAP_MARKER_FACTOR)?;
    let right = scale(right, factor);
    let forward = scale(forward, factor);
    let up = scale(up, factor);
    let marker_matrix = [
        right.x,
        right.y,
        right.z,
        0.0,
        forward.x,
        forward.y,
        forward.z,
        0.0,
        up.x,
        up.y,
        up.z,
        0.0,
        map_position.x,
        map_position.y,
        depth,
        1.0,
    ];
    let smooth_basis = quaternion_basis(orientation);
    let smooth_forward = planar_direction(follow_basis_column(&smooth_basis, 1));
    let vertical = Vec3::new(
        0.0,
        0.0,
        if follow_basis_column(&basis, 2).z < 0.0 {
            -1.0
        } else {
            1.0
        },
    );
    let view_back = normalize(subtract(vertical, smooth_forward));
    let view_right = normalize(cross(view_back, smooth_forward));
    let view_up = normalize(cross(view_right, view_back));
    let eye = add(map_position, scale(view_back, 96.0));
    let view = [
        neg(view_right.x),
        neg(view_right.y),
        neg(view_right.z),
        dot(view_right, eye),
        view_up.x,
        view_up.y,
        view_up.z,
        neg(dot(view_up, eye)),
        neg(view_back.x),
        neg(view_back.y),
        neg(view_back.z),
        dot(view_back, eye),
    ];
    Ok(MinimapFrame {
        smoothing: MinimapSmoothing {
            orientation,
            tick_ms: tick,
        },
        marker_matrix,
        view,
    })
}

/// Authored minimap bounds fallback used when a pack omits an explicit rect.
pub fn default_minimap_bounds(logical: [f64; 2]) -> Rect {
    let base = crate::display::BASE_WIDTH;
    let x = 576.0 * logical[0] / base;
    let y = 209.0 * logical[1] / crate::display::BASE_HEIGHT;
    let w = 192.0 * logical[0] / base;
    let h = 192.0 * logical[1] / crate::display::BASE_HEIGHT;
    Rect::new(x, y, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body() -> MinimapBody {
        MinimapBody {
            position: Vec3::new(10.0, 20.0, 0.0),
            right: Vec3::new(1.0, 0.0, 0.0),
            forward: Vec3::new(0.0, 0.0, 1.0),
            up: Vec3::new(0.0, 1.0, 0.0),
        }
    }

    #[test]
    fn marker_frame_places_and_rotates_local_marker_from_body_pose() {
        let source = MinimapSource {
            canvas_width: 256.23,
            canvas_height: 256.23,
            center_x: 128.115,
            center_y: 128.115,
            scale: 1.0,
        };
        let frame = update_minimap_frame(None, 0.0, &source, &body(), 10.0).unwrap();
        // World (x=10, y=20, z=0) converts to client (x=10, y=0, z=20).
        assert!((frame.marker_matrix[12] - (128.115 + 10.0 - 128.115)).abs() < 1e-4);
        // Client y = -world z = 0, so map y = 128.115 - 128.115 = 0.
        assert!(frame.marker_matrix[13].abs() < 1e-4);
        assert_eq!(frame.marker_matrix[15], 1.0);
        // Forward world +Z -> client +Y, planar (0,-1); marker forward column
        // points to map -Y.
        assert!(frame.marker_matrix[5] < -0.99);
        let rotated = update_minimap_frame(
            Some(frame.smoothing),
            1500.0,
            &source,
            &MinimapBody {
                forward: Vec3::new(1.5, 0.0, 1.5),
                ..body()
            },
            10.0,
        )
        .unwrap();
        assert_ne!(rotated.marker_matrix, frame.marker_matrix);
        assert_eq!(rotated.smoothing.tick_ms, 1500);
    }

    #[test]
    fn projection_and_marker_helpers_match_authored_constants() {
        let projection = minimap_projection();
        assert_eq!(projection[0], 1.0000011920928955);
        assert_eq!(projection[5], 1.0000011920928955);
        assert_eq!(projection[14], 1.0);
        assert_eq!(marker_depth(0).unwrap(), 10.0);
        assert!((marker_depth(2).unwrap() - 9.8).abs() < 1e-5);
        assert_eq!(marker_render_order(0).unwrap(), 9);
        assert_eq!(marker_render_order(8).unwrap(), 1);
        assert!(marker_depth(9).is_err());
        assert_eq!(marker_scale(96.0, 1.0).unwrap(), 1.0);
        assert!(marker_scale(0.0, 1.0).is_err());
    }

    #[test]
    fn smoothing_keeps_orientation_length_and_tick() {
        let source = MinimapSource {
            canvas_width: 192.0,
            canvas_height: 192.0,
            center_x: 96.0,
            center_y: 96.0,
            scale: 1.54,
        };
        let first = update_minimap_frame(None, 100.0, &source, &body(), 10.0).unwrap();
        let second = update_minimap_frame(
            Some(first.smoothing),
            400.0,
            &source,
            &MinimapBody {
                forward: Vec3::new(0.0, 0.0, -1.0),
                ..body()
            },
            10.0,
        )
        .unwrap();
        let q = second.smoothing.orientation;
        let norm = (q.w * q.w + q.x * q.x + q.y * q.y + q.z * q.z).sqrt();
        assert!((norm - 1.0).abs() < 5e-3, "{norm}");
        assert_eq!(second.smoothing.tick_ms, 400);
        assert!(update_minimap_frame(None, -1.0, &source, &body(), 10.0).is_err());
    }
}
