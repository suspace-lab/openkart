//! The same actor and Follow packets as live driving, sourced only from KSV.
use crate::host::ghost::GhostSample;

#[derive(Debug, PartialEq)]
pub(crate) struct ChaseFrame {
    pub camera: [f64; 36],
    pub actors: Vec<f64>,
    pub rigid: ([f64; 16], bool),
}

// KSV columns are right, back, up in client Z-up space. GhostSampler already
// returns velocity in world space. Do not rotate it a second time.
fn world([x, y, z]: [f64; 3]) -> [f64; 3] {
    [x, z, -y]
}

impl ChaseFrame {
    pub(super) fn new(target: &GhostSample, count: usize) -> Self {
        let [right, back, up] = target.basis.map(world);
        let mut camera = [0.; 36];
        camera[..3].copy_from_slice(&world(target.position));
        camera[3..6].copy_from_slice(&right);
        camera[6..9].copy_from_slice(&back.map(|x| -x));
        camera[9..12].copy_from_slice(&up);
        camera[12..15].copy_from_slice(&target.velocity);
        camera[16] = 1.; // No suspension telemetry in a KSV.
        camera[20..23].copy_from_slice(&up);
        camera[24] = target.animation_state as f64;
        camera[25] = f64::from(target.status & 32768 != 0);
        camera[27..30].fill(1.);
        camera[33] = 1.; // Race lens and viewport fit.
        Self {
            camera,
            rigid: (
                openkart_rules::ghost_pose::plain_ghost_matrix(target.position, target.basis),
                target.visible,
            ),
            actors: Vec::with_capacity(count * 64),
        }
    }

    pub(super) fn push(&mut self, sample: &GhostSample) {
        let [right, back, up] = sample.basis.map(world);
        let mut actor = [0.; 64];
        actor[0] = sample.forward_speed;
        actor[1] = sample.raw_steer;
        actor[2] = f64::from(sample.status & 128 != 0); // drifting
        actor[3] = sample.animation_state as f64;
        actor[4] = f64::from(sample.status & 32768 != 0);
        actor[9] = openkart_replay::ksv::motion_request(sample.status).map_or(0., f64::from);
        actor[12..15].copy_from_slice(&right);
        actor[16..19].copy_from_slice(&up);
        actor[20..23].copy_from_slice(&back.map(|x| -x));
        actor[24..27].copy_from_slice(&world(sample.position));
        actor[27] = 1.;
        actor[28..31].copy_from_slice(&sample.velocity);
        actor[31..35].fill(0.5);
        actor[35] = sample.wheel_steer;
        actor[38..41].fill(1.);
        actor[41] = f64::from(sample.visible);
        actor[42] = match sample.status & (4096 | 8192) {
            4096 => 1.,
            8192 => 3.,
            _ => 0.,
        };
        actor[43] = actor[3];
        actor[44] = sample.speed_kmh;
        actor[46] = 1.;
        actor[48] = actor[4];
        self.actors.extend(actor);
    }
}
