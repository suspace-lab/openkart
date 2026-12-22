//! Snapshot-safe poses for room traps. Collision uses the fixed
//! landing site and its normal, never the spinning presentation axes.
use super::*;
use crate::item_presentation::Mat4;

type Basis = [Point; 3];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MineMotion {
    launch: MineLaunch,
    release: Basis,
    axes: Basis,
    random: u32,
}

impl MineMotion {
    pub(super) fn new(launch: MineLaunch, anchor: &Mat4, id: u64) -> Self {
        let release = std::array::from_fn(|i| std::array::from_fn(|j| anchor[i * 4 + j]));
        // The client uses thread-local rand(). Seed a visual stream per cast
        // instead so skipped views and rollback never consume pickup rolls.
        Self {
            launch,
            release,
            axes: release,
            random: (id >> 32) as u32 ^ id as u32,
        }
    }

    pub(super) fn advance(&mut self, elapsed: u32, duration: u32) {
        self.random = self.random.wrapping_mul(214013).wrapping_add(2531011);
        let jitter = ((self.random >> 16) & 0x7fff) % 10;
        let angle = (elapsed as f32 / duration as f32) * 23. + jitter as f32 * 0.3;
        let (sin, cos) = f64::from(angle).sin_cos();
        let (sin, cos) = (sin as f32, cos as f32);
        // Post-multiply the current orientation by the local Y rotation.
        for i in 0..3 {
            let x = self.axes[0][i] as f32;
            let z = self.axes[2][i] as f32;
            self.axes[0][i] = (x * cos - z * sin).into();
            self.axes[2][i] = (x * sin + z * cos).into();
        }
    }

    fn settled(&self, normal: Point) -> Basis {
        if matches!(self.launch, MineLaunch::Center(_)) {
            return self.release;
        }
        // Both side mines use client +Y, independent of the kart heading.
        let right = unit_cross(normal, [0., 1., 0.]);
        [right, unit_cross(normal, right), normal]
    }
}

fn unit_cross(a: Point, b: Point) -> Point {
    let [x, y, z] = a.map(|v| v as f32);
    let [u, v, w] = b.map(|v| v as f32);
    let cross = [y * w - z * v, z * u - x * w, x * v - y * u];
    let length = cross.iter().map(|n| n * n).sum::<f32>().sqrt();
    if length == 0. {
        // Native zero-length normalization returns the all-ones vector.
        return [1.; 3];
    }
    cross.map(|n| (n / length).into())
}

fn pose(axes: Basis, point: Point) -> Mat4 {
    let mut m = identity_mat4();
    for (i, axis) in axes.iter().enumerate() {
        m[4 * i..4 * i + 3].copy_from_slice(axis);
    }
    m[12..15].copy_from_slice(&point);
    m
}

impl TrapSite {
    /// The large peel follows the route, independently of the kart heading.
    /// The ordinary peel copies the release frame.
    pub fn banana(point: Point, normal: Point, anchor: &Mat4, route: Option<Point>) -> Self {
        let axes = if let Some(forward) = route {
            let right = unit_cross(forward, normal);
            let up = unit_cross(right, forward);
            // A local half turn reverses the first two axes only.
            [right.map(|x| -x), forward.map(|x| -x), up]
        } else {
            std::array::from_fn(|i| std::array::from_fn(|j| anchor[i * 4 + j]))
        };
        Self {
            point,
            normal: axes[2],
            launch: None,
            fixed: Some(pose(axes, point)),
        }
    }
}

impl Cast {
    pub(super) fn mine_pose(&self, now: u32) -> Option<Mat4> {
        use crate::item_presentation::projectile::cubic_item_path;
        let motion = self.mine_launch.as_deref()?;
        let [x, y, z] = self.from;
        let end = [x, -z, y];
        if self.hit && self.phase == "set" {
            return Some(pose(motion.settled(self.mine_up?), end));
        }
        if self.hit || now >= self.impact {
            return None;
        }
        let t = (now - self.start) as f32 / (self.impact - self.start) as f32;
        let point = match motion.launch {
            MineLaunch::Center(up) => {
                let height = t.min(1. - t) * 3.8 * 1.7;
                std::array::from_fn(|i| f64::from(end[i] as f32 + up[i] as f32 * height))
            }
            MineLaunch::Side([a, b, c]) => {
                cubic_item_path([a, b, c, end], t.into(), (1. - t).into())
            }
        };
        Some(pose(motion.axes, point))
    }
}

#[test]
fn spin_accumulates_locally_then_resets_to_the_release_basis() {
    let release = [[0., 1., 0.], [-1., 0., 0.], [0., 0., 1.]];
    let mut mine = MineMotion::new(MineLaunch::Center(release[2]), &pose(release, [0.; 3]), 0);
    // First two 15-bit draws from state zero are 38 and 7719.
    mine.advance(0, 500);
    assert_eq!(mine.axes[1], release[1]);
    let mut replay = mine.clone();
    mine.advance(50, 500);
    replay.advance(50, 500);
    assert_eq!(mine, replay);
    let angle = 8.0_f64 * 0.3 + 0.1 * 23. + 9. * 0.3;
    assert!((mine.axes[0][1] - angle.cos()).abs() < 1e-6);
    assert!((mine.axes[0][2] + angle.sin()).abs() < 1e-6);
    assert_eq!(mine.settled([0., 0.6, 0.8]), release);
}

#[test]
fn side_mines_follow_the_surface_in_client_coordinates() {
    let mine = MineMotion::new(MineLaunch::Side([[0.; 3]; 3]), &identity_mat4(), 1);
    let normal = [0., 0.6, 0.8];
    let [right, tangent, up] = mine.settled(normal);
    assert_eq!(right, [-1., 0., 0.]);
    assert!((tangent[1] + 0.8).abs() < 1e-6);
    assert!((tangent[2] - 0.6).abs() < 1e-6);
    assert_eq!(up, normal);
    assert_eq!(mine.settled([0., 1., 0.])[0], [1.; 3]);
}
