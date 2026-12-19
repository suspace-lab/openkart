mod grounding;
mod relay;
mod smoothing;
mod snapshot;
use super::{error, input, number, safe, Answer};
use crate::actor_math::f;
use openkart_simulation::kart_basis::{basis, integrate, quaternion};
pub(super) use relay::RelayPose;
use relay::{relay_normalize, Relay};
use serde::Serialize;
use serde_json::{json, Value};
pub(super) use smoothing::DisplayOptions;
use smoothing::{Display, DisplayFrame, Quality};
use snapshot::vector;
pub(super) use snapshot::MotionCollision;
pub(super) use snapshot::Snapshot;
type V = [f64; 3];
type Basis = [V; 3];

#[derive(Serialize)]
struct Axis {
    x: f64,
    y: f64,
    z: f64,
}

impl From<V> for Axis {
    fn from([x, y, z]: V) -> Self {
        Self { x, y, z }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RemoteState<'a> {
    snapshot: Option<&'a Snapshot>,
    snapshot_tick: f64,
    previous_tick: Option<f64>,
    eligible: bool,
    future_tick_invalid: bool,
    snapshot_age_display: f64,
    contact_revision: Option<u64>,
    position: V,
    velocity: V,
    angular: V,
    rotation: [Axis; 3],
}

#[derive(Clone, Copy)]
struct PresentationSeed {
    position: V,
    basis: Basis,
}

fn named_axis(wire: &Value) -> Result<V, String> {
    Ok([number(wire, "x")?, number(wire, "y")?, number(wire, "z")?])
}

impl PresentationSeed {
    fn from_wire(wire: &Value) -> Result<Self, String> {
        let mut body = [0.; 18];
        for (i, key) in ["position", "right", "forward", "up"].iter().enumerate() {
            let offset = if i == 0 { 0 } else { 6 + i * 3 };
            body[offset..offset + 3].copy_from_slice(&named_axis(&wire[key])?);
        }
        if body.iter().any(|value| !value.is_finite()) {
            return Err(error("Invalid remote presentation seed"));
        }
        Ok(Self {
            position: [body[0], f(-body[2]), body[1]],
            basis: openkart_simulation::kart_basis::body_basis(&body),
        })
    }
}

struct DisplayOverride {
    position: V,
    rotation: Result<Basis, String>,
}

impl DisplayOverride {
    fn from_wire(wire: &Value) -> Result<Self, String> {
        let position = &wire["position"];
        let position = [
            number(position, "x")?,
            -number(position, "z")?,
            number(position, "y")?,
        ];
        let rotation = (|| {
            let rows = wire["rotation"]
                .as_array()
                .ok_or_else(|| error("Invalid display rotation"))?;
            let mut basis = [[0.; 3]; 3];
            for (target, row) in basis.iter_mut().zip(rows) {
                *target = named_axis(row)?;
            }
            Ok(basis)
        })();
        Ok(Self { position, rotation })
    }

    fn apply(self, pose: &mut RelayPose) -> Result<[f64; 4], String> {
        // The public setter publishes position even if its rotation is rejected.
        pose.position = self.position;
        pose.rotation = self.rotation?;
        Ok(relay_normalize(quaternion(pose.rotation)))
    }
}

pub(in crate::replay) fn array<const N: usize>(v: &Value) -> Result<[f64; N], String> {
    let a = v
        .as_array()
        .ok_or_else(|| error("Invalid remote motion snapshot"))?;
    if a.len() != N {
        return Err(error("Invalid remote motion snapshot"));
    }
    let mut out = [0.; N];
    for i in 0..N {
        out[i] = a[i]
            .as_f64()
            .ok_or_else(|| error("Invalid remote motion snapshot"))?;
    }
    Ok(out)
}
fn multiply(m: Basis, v: V) -> V {
    m.map(|r| f(f(f(r[0] * v[0]) + f(r[1] * v[1])) + f(r[2] * v[2])))
}
fn cross(a: V, b: V) -> V {
    [
        f(f(a[1] * b[2]) - f(a[2] * b[1])),
        f(f(a[2] * b[0]) - f(a[0] * b[2])),
        f(f(a[0] * b[1]) - f(a[1] * b[0])),
    ]
}
fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| f(a[i] + b[i]))
}
fn scale(a: V, b: f64) -> V {
    a.map(|v| f(v * b))
}
pub(in crate::replay) struct Contact {
    pub pose: RelayPose,
    pub revision: Option<u64>,
    pub collision: MotionCollision,
    pub confidence: f64,
}

pub(in crate::replay) struct Remote {
    display_locked: bool,
    mass: f64,
    inertia: Basis,
    snapshot: Option<Snapshot>,
    tick: f64,
    previous: Option<f64>,
    eligible: bool,
    future: bool,
    age: f64,
    position: V,
    velocity: V,
    angular: V,
    rotation: Basis,
    seed: Option<PresentationSeed>,
    relay: Option<Relay>,
    max_extrapolation: f64,
    adaptive: bool,
    quality: Quality,
    display: Display,
    anchor: u64,
    last_contact: Option<f64>,
}
impl Remote {
    pub(in crate::replay) fn new(a: &[f64]) -> Result<Self, String> {
        let defaults;
        let a = if a.len() == 1 {
            let mass = f(a[0]);
            let inverse = f(12. / mass);
            defaults = [mass, inverse, 0., 0., 0., inverse, 0., 0., 0., inverse];
            &defaults[..]
        } else {
            a
        };
        if a.len() != 10
            || !f(a[0]).is_finite()
            || f(a[0]) <= 0.
            || !f(1. / a[0]).is_finite()
            || a[1..].iter().any(|v| !f(*v).is_finite())
        {
            return Err(error("Invalid remote motion parameters"));
        }
        Ok(Self {
            display_locked: false,
            mass: a[0],
            inertia: [
                a[1..4].try_into().unwrap(),
                a[4..7].try_into().unwrap(),
                a[7..10].try_into().unwrap(),
            ],
            snapshot: None,
            tick: 0.,
            previous: None,
            eligible: true,
            future: false,
            age: 0.,
            position: [0.; 3],
            velocity: [0.; 3],
            angular: [0.; 3],
            rotation: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            seed: None,
            relay: None,
            max_extrapolation: 600.,
            adaptive: false,
            quality: Quality::default(),
            display: Display::default(),
            anchor: 0,
            last_contact: None,
        })
    }
    pub(in crate::replay) fn camera(&self) -> Option<([f64; 3], [[f64; 3]; 3], [f64; 3])> {
        let (p, b) = self.pose()?;
        Some((
            p,
            b,
            if self.previous.is_some()
                || self
                    .relay
                    .as_ref()
                    .and_then(|relay| relay.pose.as_ref())
                    .is_some()
            {
                self.display
                    .pose
                    .as_ref()
                    .or_else(|| self.relay.as_ref().and_then(|relay| relay.pose.as_ref()))
                    .map_or(self.velocity, |pose| pose.velocity)
            } else {
                [0.; 3]
            },
        ))
    }
    pub(in crate::replay) fn snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }
    pub(in crate::replay) fn pose(&self) -> Option<([f64; 3], [[f64; 3]; 3])> {
        if self.previous.is_none()
            && self
                .relay
                .as_ref()
                .and_then(|relay| relay.pose.as_ref())
                .is_none()
        {
            let seed = self.seed?;
            return Some((
                seed.position,
                std::array::from_fn(|i| std::array::from_fn(|j| seed.basis[j][i])),
            ));
        }
        let pose = self
            .display
            .pose
            .as_ref()
            .or_else(|| self.relay.as_ref().and_then(|relay| relay.pose.as_ref()));
        let rotation = pose.map_or(self.rotation, |pose| pose.rotation);
        Some((
            pose.map_or(self.position, |pose| pose.position),
            std::array::from_fn(|i| std::array::from_fn(|j| rotation[j][i])),
        ))
    }
    fn clear(&mut self) {
        if let Some(relay) = self.relay.as_ref() {
            self.relay = Some(Relay {
                revision: relay.revision + 1,
                ..Relay::default()
            });
        }
        self.display = Display::default();
        self.snapshot = None;
        self.tick = 0.;
        self.previous = None;
        self.eligible = true;
        self.future = false;
        self.age = 0.;
    }
    pub(in crate::replay) fn contact(&self, time: f64, relay: bool) -> Option<Contact> {
        let confidence = if relay {
            self.collision_weight(time)
        } else {
            1.
        };
        let relay = self.relay.as_ref();
        let relay_pose = relay.and_then(|relay| relay.pose.as_ref());
        if !confidence.is_finite()
            || confidence <= 0.
            || !self.eligible
            || self.previous.is_none() && relay_pose.is_none()
        {
            return None;
        }
        let collision = self
            .snapshot
            .as_ref()
            .filter(|snapshot| snapshot.is_kinematic())?
            .collision
            .as_ref()?;
        Some(Contact {
            pose: self.contact_pose(),
            revision: relay.map(|relay| relay.revision),
            collision: *collision,
            confidence,
        })
    }

    fn contact_pose(&self) -> RelayPose {
        let pose = self.relay.as_ref().and_then(|relay| relay.pose.as_ref());
        RelayPose {
            position: pose.map_or(self.position, |pose| pose.position),
            velocity: pose.map_or(self.velocity, |pose| pose.velocity),
            angular: pose.map_or(self.angular, |pose| pose.angular),
            rotation: pose.map_or(self.rotation, |pose| pose.rotation),
        }
    }

    pub(super) fn previous_contact_tick(&self) -> Option<f64> {
        self.previous.or_else(|| {
            self.relay
                .as_ref()
                .and_then(|relay| relay.pose.as_ref().and(relay.frame))
        })
    }

    pub(super) fn observation_pose(&self) -> Option<RelayPose> {
        self.previous_contact_tick().map(|_| self.contact_pose())
    }

    pub(super) fn display_pose(&self) -> Option<&RelayPose> {
        self.display.pose.as_ref()
    }

    pub(super) fn eligible(&self) -> bool {
        self.eligible
    }

    fn state(&self) -> RemoteState<'_> {
        let RelayPose {
            position,
            rotation,
            velocity,
            angular,
        } = self.contact_pose();
        RemoteState {
            snapshot: self.snapshot.as_ref(),
            snapshot_tick: self.tick,
            previous_tick: self.previous_contact_tick(),
            eligible: self.eligible,
            future_tick_invalid: self.future,
            snapshot_age_display: self.age,
            contact_revision: self.relay.as_ref().map(|relay| relay.revision),
            position,
            velocity,
            angular,
            rotation: rotation.map(Axis::from),
        }
    }
    #[cfg(test)]
    fn receive(&mut self, payload: Value, tick: f64, received: f64) -> Result<bool, String> {
        self.receive_snapshot(Snapshot::from_wire(&payload), tick, received)
    }
    pub(super) fn receive_snapshot(
        &mut self,
        payload: Result<Snapshot, String>,
        tick: f64,
        received: f64,
    ) -> Result<bool, String> {
        if !safe(tick) || tick <= 0. || !safe(received) || received <= 0. {
            return Err(error("Invalid remote clock"));
        }
        let mut payload = payload?;
        let signed = ((received - tick) as i64 as u32) as i32;
        self.future = signed < -2000;
        self.eligible = payload.eligible();
        let limited = tick.min(received);
        if self.snapshot.is_some() && limited <= self.tick {
            return Ok(false);
        }
        if let Some(relay) = self.relay.as_mut() {
            relay.discontinuity |= self.snapshot.as_ref().is_some_and(|previous| {
                previous.is_kinematic()
                    && payload.is_kinematic()
                    && previous.reset_started_at != payload.reset_started_at
            });
            relay.received_at = Some(received);
            relay.pending = true;
            payload.vector_5c.clear();
            payload.vector_5c.resize(3, 0.);
            payload.vector_68.clear();
            payload.vector_68.resize(3, 0.);
        }
        self.quality.receive(tick, received);
        self.anchor += 1;
        self.snapshot = Some(payload);
        self.tick = limited;
        self.age = 0.;
        self.previous = None;
        Ok(true)
    }
    fn eligibility(&mut self, time: f64, locked: bool, bypass: bool) {
        if self.snapshot.is_none() {
            self.age = 0.;
            if !locked {
                self.eligible = false;
            }
            return;
        }
        let age = (((time - self.tick) % 4294967296.) + 4294967296.) % 4294967296.;
        if self.age != 0. {
            if age > 5000. {
                self.age = 0.;
            }
        } else if time <= self.tick {
            self.age = 1.;
        } else if age <= 5000. {
            self.age = age;
        }
        if !bypass {
            self.eligible = (age <= 5000. && !self.future && self.eligible) || locked;
        }
    }
    pub(in crate::replay) fn advance_frame(
        &mut self,
        time: f64,
        locked: bool,
        bypass: bool,
    ) -> Result<(), String> {
        self.display_locked = locked;
        if self.adaptive {
            self.max_extrapolation = self
                .quality
                .prediction(self.snapshot.as_ref(), self.relay.is_some());
        }
        if self.snapshot.is_some() && time - self.tick > self.max_extrapolation {
            self.quality.exhausted += 1;
        }
        if self.relay.is_some() {
            self.update_relay(time, locked, bypass)
        } else {
            self.integrate(time, locked, bypass)
        }
    }
    fn integrate(&mut self, time: f64, locked: bool, bypass: bool) -> Result<(), String> {
        if !safe(time) || time < 0. {
            return Err(error("Invalid remote frame clock"));
        }
        // A network callback can run after this rAF timestamp was captured.
        // Defer a newly received snapshot until the simulation reaches its tick.
        if self.snapshot.is_some() && self.previous.is_none() && time < self.tick {
            return Ok(());
        }
        self.eligibility(time, locked, bypass);
        if let Some(snapshot) = &self.snapshot {
            if time < self.previous.unwrap_or(self.tick) {
                return Err(error("Remote frame clock moved backwards"));
            }
            if bypass {
                self.previous = Some(time);
                return Ok(());
            }
            let reanchored = self.previous.is_none();
            if reanchored {
                self.position = vector(&snapshot.position)?;
                self.velocity = vector(&snapshot.linear_velocity)?;
                self.angular = vector(&snapshot.angular_velocity)?;
                self.rotation = basis(snapshot.quaternion);
                self.previous = Some(self.tick);
            }
            if locked {
                self.position = vector(&snapshot.position)?;
                self.rotation = basis(snapshot.quaternion);
            } else {
                let force = vector(&snapshot.vector_5c)?;
                let torque = vector(&snapshot.vector_68)?;
                let mut remaining = (time - self.previous.unwrap())
                    .min(if reanchored {
                        self.max_extrapolation
                    } else {
                        200.
                    })
                    .min(self.tick + self.max_extrapolation - self.previous.unwrap())
                    .max(0.);
                while remaining > 0. {
                    let step = remaining.min(10.);
                    remaining -= step;
                    let delta = f(f(step) * f(0.001));
                    self.velocity =
                        add(self.velocity, scale(force.map(|v| f(v / self.mass)), delta));
                    let gyroscopic = cross(self.angular, multiply(self.inertia, self.angular));
                    let torque = std::array::from_fn(|i| f(torque[i] - gyroscopic[i]));
                    self.angular = add(self.angular, scale(multiply(self.inertia, torque), delta));
                    self.position = add(self.position, scale(self.velocity, delta));
                    self.rotation =
                        basis(integrate(quaternion(self.rotation), self.angular, delta));
                    if self
                        .position
                        .iter()
                        .chain(self.velocity.iter())
                        .chain(self.angular.iter())
                        .chain(self.rotation.iter().flatten())
                        .any(|v| !v.is_finite())
                    {
                        self.clear();
                        return Err(error("Remote motion overflow"));
                    }
                }
            }
            self.previous = Some(time);
        }
        Ok(())
    }
    pub(in crate::replay) fn set_contact_time(&mut self, time: Option<f64>) {
        self.last_contact = time;
    }
    pub(super) fn record_sequence(&mut self, sequence: u32) {
        self.quality.sequence(sequence);
    }

    pub(in crate::replay) fn command(&mut self, op: u32, a: &[f64], text: &str) -> Answer {
        match op {
            21 => {
                if a.len() != 4 {
                    return Err(error("Invalid motion quaternion"));
                }
                Ok(json!(basis([a[3], a[0], a[1], a[2]]).map(Axis::from)))
            }
            0 => {
                if a.len() != 2 {
                    return Err(error("Invalid remote clock"));
                }
                let payload = Snapshot::from_wire(&input(text)?);
                Ok(json!(self.receive_snapshot(payload, a[0], a[1])?))
            }
            1 => {
                if a.len() != 3 {
                    return Err(error("Invalid remote frame clock"));
                }
                self.advance_frame(a[0], a[1] != 0., a[2] != 0.)
                    .map(|()| Value::Null)
            }
            2 => Ok(json!(self.state())),
            3 => {
                self.clear();
                Ok(Value::Null)
            }
            4 => {
                if a.len() != 3 {
                    return Err(error("Invalid remote frame clock"));
                }
                self.eligibility(a[0], a[1] != 0., a[2] != 0.);
                Ok(Value::Null)
            }
            5 => {
                let snapshot = self
                    .snapshot
                    .as_ref()
                    .ok_or_else(|| error("Missing remote snapshot"))?;
                self.rotation = basis(snapshot.quaternion);
                Ok(Value::Null)
            }
            8 => Ok(json!({"mass":self.mass,"inertia":self.inertia.map(Axis::from)})),
            9 => {
                self.adaptive = true;
                self.relay = Some(Relay::default());
                Ok(Value::Null)
            }
            10 => {
                let words: &[f64; 6] = a
                    .try_into()
                    .map_err(|_| error("Invalid relay contact impulse"))?;
                let [x, y, z, ax, ay, az] = *words;
                self.relay_impulse([x, y, z], [ax, ay, az])
                    .map(|()| Value::Null)
            }
            11 => Ok(json!(
                self.collision_weight(a.first().copied().unwrap_or(0.))
            )),
            12 => self
                .relay_separate(
                    a.try_into()
                        .map_err(|_| error("Invalid relay separation"))?,
                )
                .map(|()| Value::Null),
            14 => {
                if let Some(sequence) = a.first() {
                    self.record_sequence(*sequence as u32);
                }
                Ok(json!(self.quality.report()))
            }
            15 => {
                if let Some(value) = a.first() {
                    self.adaptive = false;
                    self.max_extrapolation = *value;
                }
                Ok(json!(self.max_extrapolation))
            }
            16 => {
                let frame = DisplayFrame::from_words(a)?;
                let display = self
                    .advance_display(frame)?
                    .then(|| self.display_state())
                    .flatten();
                Ok(json!(display))
            }
            17 => Ok(json!(self.display_state())),
            18 => {
                let v = input(text)?;
                if let Some(pose) = self.display.pose.as_mut() {
                    let edit = DisplayOverride::from_wire(&v)?;
                    self.display.rotation = Some(edit.apply(pose)?);
                }
                Ok(Value::Null)
            }
            20 => {
                self.set_contact_time(a.first().copied());
                Ok(Value::Null)
            }
            19 => {
                self.adaptive = a.first().copied().unwrap_or(1.) != 0.;
                Ok(Value::Null)
            }
            13 => Ok(json!(self.relay.as_ref().map_or(0, |relay| relay.revision))),
            7 => {
                let pose = input(text)?;
                self.seed = Some(PresentationSeed::from_wire(&pose)?);
                Ok(Value::Null)
            }
            _ => Err(error("Invalid remote motion operation")),
        }
    }
}
// PARITY-LOCK(remote-ordered-integration): reuse kart_basis and explicit legacy
// rounding/substeps instead of Bevy physics/SIMD. Gains NOT_MEASURED; verify forces,
// clocks, eligibility, collision, overflow, locks and independent CPU/GPU A/B first.

#[cfg(test)]
mod deferral {
    use super::{DisplayFrame, Remote};
    use serde_json::{json, Value};

    #[test]
    fn typed_presentation_edits_preserve_wire_validation_and_partial_updates() {
        let mut remote = Remote::new(&[120.]).unwrap();
        assert_eq!(remote.command(18, &[], "{}").unwrap(), Value::Null);
        assert_eq!(
            remote.command(18, &[], "{").unwrap_err(),
            "invalid replay JSON",
        );
        let seed = json!({
            "position":{"x":1.,"y":2.,"z":3.},"right":{"x":1.,"y":0.,"z":0.},
            "forward":{"x":0.,"y":1.,"z":0.},"up":{"x":0.,"y":0.,"z":1.}
        });
        assert_eq!(
            remote.command(7, &[], &seed.to_string()).unwrap(),
            Value::Null
        );
        assert_eq!(remote.pose().unwrap().0, [1., -3., 2.]);
        assert_eq!(
            remote.command(0, &[0., 1000.], "{}").unwrap_err(),
            "Invalid remote clock",
        );
        assert_eq!(
            remote.command(0, &[1000., 1000.], "{}").unwrap_err(),
            "Invalid remote motion snapshot",
        );
        let packet = json!({"kind":"kinematic","collision":{"active":true},
            "position":[1.,2.,3.],"quaternion":[1.,0.,0.,0.],"linearVelocity":[0.,0.,0.],
            "angularVelocity":[0.,0.,0.],"vector5C":[0.,0.,0.],"vector68":[0.,0.,0.]});
        assert_eq!(
            remote
                .command(0, &[1000., 1000.], &packet.to_string())
                .unwrap(),
            true
        );
        remote.advance_frame(1000., false, false).unwrap();
        let prior = remote.command(16, &[1000., 0., 0., 2.], "").unwrap();
        assert_eq!(
            remote
                .command(
                    18,
                    &[],
                    r#"{"position":{"x":9,"y":8,"z":7},"rotation":false}"#
                )
                .unwrap_err(),
            "Invalid display rotation",
        );
        let partial = remote.command(17, &[], "").unwrap();
        assert_eq!(partial["position"], json!([9., -7., 8.]));
        assert_eq!(partial["rotation"], prior["rotation"]);
        assert_eq!(
            remote
                .command(18, &[], r#"{"position":{"x":1,"y":2},"rotation":false}"#)
                .unwrap_err(),
            "Invalid numeric field",
        );
        assert_eq!(remote.command(17, &[], "").unwrap(), partial);
        remote
            .command(
                18,
                &[],
                r#"{"position":{"x":1,"y":2,"z":0},"rotation":[{"x":1,"y":0,"z":0}]}"#,
            )
            .unwrap();
        let applied = remote.command(17, &[], "").unwrap();
        assert_eq!(
            applied["position"][1].as_f64().unwrap().to_bits(),
            (-0.0f64).to_bits()
        );
        assert_eq!(applied["rotation"][1], json!({"x":0.,"y":0.,"z":0.}));
    }

    #[test]
    fn native_display_steps_keep_remote_command_replies_and_clocks() {
        let packet = json!({"kind":"kinematic","collision":{"active":true},
            "position":[1.,2.,3.],"quaternion":[1.,0.,0.,0.],"linearVelocity":[0.,0.,0.],
            "angularVelocity":[0.,0.,0.],"vector5C":[0.,0.,0.],"vector68":[0.,0.,0.]});
        let mut native = Remote::new(&[120.]).unwrap();
        let mut bridge = Remote::new(&[120.]).unwrap();
        let initial = [1000., 0., 0., 2.];
        assert!(!native
            .advance_display(DisplayFrame::from_words(&initial).unwrap())
            .unwrap());
        assert_eq!(bridge.command(16, &initial, "").unwrap(), Value::Null);
        for remote in [&mut native, &mut bridge] {
            remote.receive(packet.clone(), 1000., 1050.).unwrap();
            remote.advance_frame(1000., false, false).unwrap();
        }
        let rotation = json!([
            {"x":1.0,"y":0.0,"z":0.0},
            {"x":0.0,"y":1.0,"z":0.0},
            {"x":0.0,"y":0.0,"z":1.0}
        ]);
        let expected = json!({
            "position":[1.0,2.0,3.0],"velocity":[0.0,0.0,0.0],
            "angularVelocity":[0.0,0.0,0.0],"rotation":rotation
        });
        assert!(native
            .advance_display(DisplayFrame::from_words(&initial).unwrap())
            .unwrap());
        assert_eq!(bridge.command(16, &initial, "").unwrap(), expected);
        assert_eq!(json!(native.display_state()), expected);
        assert_eq!(bridge.command(17, &[], "").unwrap(), expected);
        assert_eq!(bridge.command(2, &[], "").unwrap()["rotation"], rotation);
        assert_eq!(bridge.command(8, &[], "").unwrap()["mass"], 120.0);
        assert_eq!(bridge.command(21, &[0., 0., 0., 1.], "").unwrap(), rotation);
        for words in [[1000., 99., 1., 0.], [1064., 1., 0., -1.]] {
            assert!(native
                .advance_display(DisplayFrame::from_words(&words).unwrap())
                .unwrap());
            assert_eq!(
                bridge.command(16, &words, "").unwrap(),
                json!(native.display_state())
            );
        }
        assert_eq!(
            bridge.command(16, &[1063., 0., 0., 1.], "").unwrap_err(),
            "Remote presentation clock moved backwards",
        );
        assert_eq!(
            bridge.command(16, &[0.; 3], "").unwrap_err(),
            "Invalid remote presentation frame",
        );

        bridge.command(14, &[u32::MAX as f64], "").unwrap();
        let quality = bridge.command(14, &[2.], "").unwrap();
        assert_eq!(
            quality,
            json!({
                "receipts":1,"sequenceGaps":2,"ageP50":50.0,"ageP95":50.0,"ageP99":50.0,
                "gapP50":0.0,"gapP95":0.0,"gapP99":0.0,"predictionMs":150.0,
                "correctionP95":0.0,"displayOffsetP95":0.0,"corrections":0,"snaps":0,"exhaustedFrames":0
            })
        );
    }

    #[test]
    fn a_snapshot_waits_for_its_tick_before_seeding_the_pose() {
        let mut remote = Remote::new(&[100.]).unwrap();
        let payload = json!({"kind":"kinematic","collision":{"active":true},
            "position":[1.,2.,3.],"quaternion":[0.,0.,0.,1.],"linearVelocity":[0.,0.,0.],
            "angularVelocity":[0.,0.,0.],"vector5C":[0.,0.,0.],"vector68":[0.,0.,0.]});
        assert!(remote.receive(payload, 1000., 1000.).unwrap());
        remote.advance_frame(999., false, false).unwrap();
        assert!(
            remote.previous.is_none(),
            "an earlier frame clock must not seed or fail"
        );
        remote.advance_frame(1000., false, false).unwrap();
        assert_eq!(remote.previous, Some(1000.));
        assert_eq!(remote.position, [1., 2., 3.]);
    }
}
