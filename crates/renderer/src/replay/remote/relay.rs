// Relay policy from main/293069b. The predictor, reconciliation and reciprocal
// impulse stay with the same resident Remote used by cameras, actors and contacts.
use super::{Basis, Remote, V};
use crate::replay::{error, safe};

#[derive(Clone)]
pub(in crate::replay) struct RelayPose {
    pub(in crate::replay) position: V,
    pub(in crate::replay) velocity: V,
    pub(in crate::replay) angular: V,
    pub(in crate::replay) rotation: Basis,
}
#[derive(Default)]
pub(super) struct Relay {
    pub(super) pose: Option<RelayPose>,
    pub(super) frame: Option<f64>,
    pub(super) pending: bool,
    pub(super) discontinuity: bool,
    pub(super) error: V,
    pub(super) received_at: Option<f64>,
    pub(super) revision: u64,
    pub(super) contact_at: Option<f64>,
}
impl Remote {
    pub(super) fn update_relay(
        &mut self,
        time: f64,
        locked: bool,
        bypass: bool,
    ) -> Result<(), String> {
        if !safe(time) || time < 0. {
            return Err(error("Invalid remote frame clock"));
        }
        let relay = self.relay.as_ref().unwrap();
        if relay.frame.is_some_and(|frame| time < frame) {
            return Err(error("Remote frame clock moved backwards"));
        }
        if self.snapshot.is_none() || time < self.tick {
            return Ok(());
        }
        let elapsed = relay.frame.map_or(0., |frame| (time - frame).min(200.));
        self.relay.as_mut().unwrap().frame = Some(time);
        if bypass {
            self.eligibility(time, locked, bypass);
            return Ok(());
        }
        self.integrate(time, locked, false)?;
        self.eligibility(time, locked, false);
        let mut target = RelayPose {
            position: self.position,
            velocity: self.velocity,
            angular: self.angular,
            rotation: self.rotation,
        };
        if locked
            || self
                .relay
                .as_ref()
                .unwrap()
                .received_at
                .is_none_or(|received| time - received > 500.)
        {
            target.velocity = [0.; 3];
            target.angular = [0.; 3];
        }
        let relay = self.relay.as_mut().unwrap();
        let snap = relay.pose.is_none()
            || locked
            || relay.discontinuity
            || relay.pending
                && relay.pose.as_ref().is_some_and(|p| {
                    openkart_simulation::app_runtime::hypot3(std::array::from_fn(|i| {
                        target.position[i] - p.position[i]
                    })) > 12.
                });
        if snap {
            if relay.pose.is_some() && !locked {
                relay.revision += 1;
            }
            relay.error = [0.; 3];
        } else if relay.pending && relay.contact_at.is_some_and(|at| time - at <= 100.) {
            let pose = relay.pose.as_ref().unwrap();
            relay.error = std::array::from_fn(|i| {
                pose.position[i] + pose.velocity[i] * elapsed / 1000. - target.position[i]
            });
        }
        relay.error = relay.error.map(|v| v * relay_exp(-elapsed / 60.));
        target.position = std::array::from_fn(|i| target.position[i] + relay.error[i]);
        relay.pose = Some(target);
        relay.pending = false;
        relay.discontinuity = false;
        Ok(())
    }
    pub(in crate::replay) fn relay_impulse(&mut self, linear: V, angular: V) -> Result<(), String> {
        if linear
            .iter()
            .chain(&angular)
            .any(|value| !value.is_finite())
        {
            return Err(error("Invalid relay contact impulse"));
        }
        if let Some(relay) = self.relay.as_mut() {
            relay.contact_at = relay.frame;
        }
        if let Some(pose) = self.relay.as_mut().and_then(|relay| relay.pose.as_mut()) {
            for i in 0..3 {
                self.velocity[i] += linear[i];
                pose.velocity[i] += linear[i];
                self.angular[i] += angular[i];
                pose.angular[i] += angular[i];
            }
        }
        Ok(())
    }
    pub(in crate::replay) fn relay_separate(&mut self, offset: V) -> Result<(), String> {
        if offset.iter().any(|value| !value.is_finite()) {
            return Err(error("Invalid relay separation"));
        }
        if let Some(relay) = self.relay.as_mut() {
            relay.contact_at = relay.frame;
        }
        if let Some(pose) = self.relay.as_mut().and_then(|relay| relay.pose.as_mut()) {
            for i in 0..3 {
                self.position[i] += offset[i];
                pose.position[i] += offset[i];
            }
        }
        Ok(())
    }
    pub(super) fn collision_weight(&self, time: f64) -> f64 {
        let Some(received) = self.relay.as_ref().and_then(|relay| relay.received_at) else {
            return 0.;
        };
        if self.snapshot.is_none()
            || !self.eligible
            || self.future
            || time < self.tick
            || time - self.tick > 2000.
        {
            return 0.;
        }
        ((1000. - (time - received)) / 500.).clamp(0., 1.)
    }
}
pub(super) fn relay_exp(value: f64) -> f64 {
    crate::number_math::exp(value)
}
// Three Quaternion.normalize/slerp use different Number orders from the KSV
// ghost normalizer. Preserve x/y/z/w normalization and w/x/y/z hemisphere dot.
pub(super) fn relay_normalize(q: [f64; 4]) -> [f64; 4] {
    let length = (q[1] * q[1] + q[2] * q[2] + q[3] * q[3] + q[0] * q[0]).sqrt();
    if length == 0. {
        [1., 0., 0., 0.]
    } else {
        let inverse = 1. / length;
        q.map(|value| value * inverse)
    }
}
pub(super) fn relay_slerp(a: [f64; 4], b: [f64; 4], t: f64) -> [f64; 4] {
    if t == 0. {
        return a;
    }
    if t == 1. {
        return b;
    }
    let cosine = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    let b = if cosine < 0. {
        b.map(|value| -value)
    } else {
        b
    };
    let cosine = cosine.abs();
    if cosine >= 1. {
        return a;
    }
    let sine_squared = 1. - cosine * cosine;
    if sine_squared <= f64::EPSILON {
        return relay_normalize(std::array::from_fn(|i| (1. - t) * a[i] + t * b[i]));
    }
    let sine = sine_squared.sqrt();
    let angle = crate::number_math::atan2(sine, cosine);
    let sin = crate::number_math::sin;
    let left = sin((1. - t) * angle) / sine;
    let right = sin(t * angle) / sine;
    std::array::from_fn(|i| a[i] * left + b[i] * right)
}
// PARITY-LOCK(relay-libm): preserve the f64 exp/hypot and existing ordered
// quaternion/slerp contract. Native libm/SIMD gains NOT_MEASURED; require delayed,
// rotating, teleport/lock/bypass, reciprocal-contact and independent frame A/B.

#[cfg(test)]
mod relay_tests {
    use super::*;
    use serde_json::{json, Value};
    fn payload(x: f64) -> Value {
        json!({"kind":"kinematic","position":[x,0.,0.],"quaternion":[1.,0.,0.,0.],"linearVelocity":[10.,0.,0.],"angularVelocity":[0.,0.,0.],"vector5C":[30000.,0.,0.],"vector68":[0.,0.,0.],"collision":{"active":true}})
    }
    #[test]
    fn delayed_snapshot_preserves_the_last_renderable_pose_and_caps_prediction() {
        let mut motion = Remote::new(&[100.]).unwrap();
        motion.command(9, &[], "").unwrap();
        motion.receive(payload(0.), 1000., 1050.).unwrap();
        motion.advance_frame(1050., false, false).unwrap();
        assert!((motion.pose().unwrap().0[0] - 0.5).abs() < 1e-6);
        assert_eq!(motion.snapshot.as_ref().unwrap().vector_5c, [0.; 3]);
        let prior = motion.state().position;
        motion.receive(payload(1.), 1060., 1061.).unwrap();
        motion.advance_frame(1055., false, false).unwrap();
        assert!(motion.pose().is_some());
        assert_eq!(motion.state().position, prior);
        assert!(motion.state().previous_tick.is_some());
        motion.advance_frame(1100., false, false).unwrap();
        motion.advance_frame(2000., false, false).unwrap();
        assert_eq!(motion.state().velocity, [0., 0., 0.]);
        assert_eq!(motion.collision_weight(2100.), 0.);
        motion.clear();
        assert!(motion.pose().is_none());
        motion.receive(payload(7.), 3000., 3000.).unwrap();
        motion.advance_frame(3000., false, false).unwrap();
        assert_eq!(motion.pose().unwrap().0, [7., 0., 0.]);
    }
    #[test]
    fn typed_motion_and_contacts_match_the_numeric_wire_operations() {
        let configured = || {
            let mut motion = Remote::new(&[100.]).unwrap();
            motion.command(9, &[], "").unwrap();
            motion.receive(payload(0.), 1000., 1000.).unwrap();
            motion
        };
        let mut native = configured();
        let mut public = configured();
        for (time, locked, bypass) in [
            (999., false, false),
            (1000., false, false),
            (1050., true, false),
            (1100., false, true),
        ] {
            native.advance_frame(time, locked, bypass).unwrap();
            public
                .command(1, &[time, locked as u8 as f64, bypass as u8 as f64], "")
                .unwrap();
            assert_eq!(json!(native.state()), public.command(2, &[], "").unwrap());
        }
        native
            .relay_impulse([7., 1., -2.], [0., 0.2, -0.1])
            .unwrap();
        public
            .command(10, &[7., 1., -2., 0., 0.2, -0.1], "")
            .unwrap();
        native.relay_separate([0., 2., -2.]).unwrap();
        public.command(12, &[0., 2., -2.], "").unwrap();
        assert_eq!(json!(native.state()), public.command(2, &[], "").unwrap());
    }

    #[test]
    fn relay_reciprocal_impulse_is_resident_and_separating_contacts_are_excluded() {
        let mut motion = Remote::new(&[100.]).unwrap();
        motion.command(9, &[], "").unwrap();
        motion.receive(payload(0.), 1000., 1000.).unwrap();
        motion.advance_frame(1000., false, false).unwrap();
        motion.relay_impulse([7., 0., 0.], [0., 0.2, 0.]).unwrap();
        assert_eq!(motion.state().velocity, [17., 0., 0.]);
        assert_eq!(motion.velocity, [17., 0., 0.]);
        assert_eq!(motion.collision_weight(1750.), 0.5);
        assert_eq!(motion.collision_weight(2100.), 0.);
        assert!(motion.relay_impulse([f64::NAN; 3], [0.; 3]).is_err());
    }
}

#[cfg(test)]
mod delayed_stream_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn source_latency_does_not_make_a_fresh_stream_non_colliding() {
        for lag in [0., 200., 400., 800., 1200.] {
            let mut remote = Remote::new(&[100.]).unwrap();
            remote.command(9, &[], "").unwrap();
            for frame in 0..16 {
                let time = 3000. + frame as f64 * 64.;
                let tick = time - lag;
                let packet = json!({"kind":"kinematic","position":[0.,0.,0.],"quaternion":[1.,0.,0.,0.],"linearVelocity":[40.,0.,0.],"angularVelocity":[0.,0.,0.],"vector5C":[0.,0.,0.],"vector68":[0.,0.,0.],"collision":{"active":true}});
                remote.receive(packet, tick, time).unwrap();
                remote.advance_frame(time, false, false).unwrap();
                assert_eq!(remote.collision_weight(time), 1.);
                assert_eq!(remote.state().velocity[0], 40.);
            }
            assert_eq!(remote.collision_weight(4460.), 1.);
            assert!(remote.collision_weight(4710.) > 0.);
            assert_eq!(remote.collision_weight(4960.), 0.);
        }
    }
}
