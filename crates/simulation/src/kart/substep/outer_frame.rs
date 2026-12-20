//! Complete per-frame KartUpdate arithmetic, including synchronous continuations.
//! This module updates kart state only and never calls back into the app or
//! gameplay logic.
use super::*;
type Result<T> = std::result::Result<T, &'static str>;

/// Borrowed synchronous mode hook over the legacy frame layout.
pub struct ModeFrame<'a> {
    pub stage: u32,
    pub values: &'a mut [f64],
    pub flags: &'a mut [u8],
    pub mode: &'a mut [f64],
    pub packet: &'a mut [f64],
    pub io: &'a [f64],
}

use super::frame_word::{self, HEADER_WORDS as HEADER};
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn shadow(rect: [f64; 4], matrix: [f64; 16]) -> Result<Option<[f32; 12]>> {
    STEP.with(|cell| {
        shadow_with(rect, matrix, false, |origin, direction, walls| {
            cell.borrow().ray(origin, direction, walls)
        })
    })
}
#[cfg(feature = "app-world")]
pub(super) fn shadow_with(
    rect: [f64; 4],
    matrix: [f64; 16],
    contact_only: bool,
    mut ray: impl FnMut(V, V, bool) -> std::result::Result<Option<Hit>, i32>,
) -> Result<Option<[f32; 12]>> {
    let distance = |a: V, b: V| {
        let d = sub(a, b);
        f(f(d[0] * d[0]) + f(f(d[1] * d[1]) + f(d[2] * d[2])))
    };
    let mut near_road = !contact_only;
    let mut points = [[0.; 3]; 4];
    for i in 0..4 {
        let x = rect[if i & 1 == 0 { 0 } else { 2 }];
        let y = rect[if i < 2 { 1 } else { 3 }];
        let point = |scale: f64, z: f64| -> V {
            let x = f(x * scale);
            let y = f(y * scale);
            std::array::from_fn(|axis| {
                f(
                    f(f(f(matrix[axis] * x) + f(matrix[axis + 4] * y)) + f(matrix[axis + 8] * z))
                        + matrix[axis + 12],
                )
            })
        };
        let start = point(f(0.8240000009536743), f(0.5));
        let end = point(f(0.20000000298023224), f(-20.));
        let Some(hit) =
            ray(start, sub(end, start), false).map_err(|_| "Native shadow ray rejected")?
        else {
            return Ok(None);
        };
        // The contact decal needs support within the one-meter wheel probe
        // reach. Keep the long projection rays for the authored footprint.
        near_road = near_road || distance(start, hit.point) <= 1.0;
        points[i] = std::array::from_fn(|axis| {
            f(hit.point[axis] + f(hit.normal[axis] * f(0.02500000037252903)))
        });
    }
    if !near_road
        || distance(points[0], points[2]) > f(25.)
        || distance(points[1], points[3]) > f(25.)
    {
        return Ok(None);
    }
    let center: V = std::array::from_fn(|i| {
        f(f(f(f(points[0][i] + points[1][i]) + points[2][i]) + points[3][i]) * f(0.25))
    });
    Ok(Some(std::array::from_fn(|i| {
        f(center[i % 3] + f(f(points[i / 3][i % 3] - center[i % 3]) * f(1.25))) as f32
    })))
}

const RESTORE: [[f64; 4]; 7] = [
    [0., 0.9, 0.9, 1.4],
    [100., 1.4, 1., 0.6],
    [200., 0.7, 1., 1.3],
    [300., 1.1, 1., 0.9],
    [400., 0.8, 1., 1.2],
    [500., 1.2, 1., 0.8],
    [600., 1.2, 1.2, 1.2],
];
const SCALE: [[f64; 4]; 9] = [
    [0., 1., 1., 1.],
    [400., 7., 7., 7.],
    [500., 9., 7., 5.],
    [600., 5., 7., 9.],
    [700., 8., 7., 6.],
    [800., 6., 7., 8.],
    [850., 7.5, 7., 6.5],
    [900., 7., 7., 7.],
    [950., 7., 7., 7.],
];

fn mode(p: &[f64]) -> f64 {
    if p[frame_word::VISUAL_Y] == f(0.2) {
        3.
    } else if p[frame_word::VISUAL_X] == f(0.2) {
        2.
    } else if p[frame_word::VISUAL_Z] == f(0.2) {
        1.
    } else {
        0.
    }
}
fn prepare(s: &mut Step, k: &mut Kart, p: &[f64]) {
    k.values[kart_word::THROTTLE..kart_word::CONTROL_END]
        .copy_from_slice(&p[frame_word::THROTTLE..frame_word::COLLISION_X]);
    k.values[kart_word::SUSPENSION_SPRING..C + 6]
        .copy_from_slice(&p[frame_word::SUSPENSION_SPRING..frame_word::BOOSTER_HELD]);
    k.values[kart_word::BOOSTER_HELD..kart_word::EXTERNAL_TEAM_GAUGE]
        .copy_from_slice(&p[frame_word::BOOSTER_HELD..frame_word::TEAM_QUEUE_COUNT]);
    k.values[kart_word::TEAM_QUEUE_COUNT..kart_word::TEAM_QUEUE_END]
        .copy_from_slice(&p[frame_word::TEAM_QUEUE_COUNT..frame_word::VISUAL_X]);
    let unscaled = p[frame_word::COLLISION_X] == 1.
        && p[frame_word::COLLISION_Y] == 1.
        && p[frame_word::COLLISION_HEIGHT] == 1.;
    s.io[step_word::WHEEL_POSITION] = f(if unscaled {
        p[frame_word::WHEEL_POSITION]
    } else {
        f(p[frame_word::WHEEL_POSITION]) * f(p[frame_word::COLLISION_Y])
    });
    s.io[step_word::COLLISION_SCALE_X..step_word::PRESS_MODE]
        .copy_from_slice(&p[frame_word::COLLISION_X..frame_word::WHEEL_POSITION]);
    s.io[step_word::PRESS_MODE] = mode(p);
}
fn effect(events: &mut Vec<f64>, kind: f64, now: f64, values: [f64; 4]) {
    events.extend([
        kind,
        now,
        values[kart_word::POSITION],
        values[kart_word::POSITION_Y],
        values[kart_word::POSITION_Z],
        values[kart_word::VELOCITY],
    ]);
}
pub(crate) fn press(s: &mut Step, k: &mut Kart, p: &mut [f64], status: i32, events: &mut Vec<f64>) {
    let direction = if status == 3 { 2. } else { 1. };
    k.set(RuntimeField::PressState, direction);
    p[frame_word::VISUAL_X..frame_word::HAS_TRANSITION_ANCHOR].copy_from_slice(
        &if direction == 1. {
            [f(1.2), f(1.2), f(0.2)]
        } else {
            [f(0.2), f(1.2), f(1.2)]
        },
    );
    effect(
        events,
        1.,
        k.n(RuntimeField::CurrentUpdateMs),
        [direction, 0., 0., 0.],
    );
    effect(events, 2., k.n(RuntimeField::CurrentUpdateMs), [0.; 4]);
    k.set(
        RuntimeField::ObstacleSuppressionRemainingMs,
        if status == 1 { 500. } else { 2000. },
    );
    if status == 1 {
        k.flags[Flag::PressProtected1C0 as usize] = 1;
        k.values[VELOCITY..ANGULAR + 3].fill(0.);
        k.set(RuntimeField::CollisionResponseMagnitudeB6C, 0.);
        k.flags[Flag::ObstacleSuppressionLatch as usize] = 1;
    } else {
        k.flags[Flag::AutomaticResetRequest as usize] = 1;
    }
    prepare(s, k, p);
}
fn scales(k: &mut Kart, p: &mut [f64], events: &mut Vec<f64>) {
    let now = uint(p[frame_word::TIME]);
    if p[frame_word::SCALE_RESET_PENDING] != 0. {
        p[frame_word::SCALE_RESET_PENDING] = 0.;
        effect(events, 3., now as f64, [0.; 4]);
    }
    if k.n(RuntimeField::EventScaleMode) == 1. {
        if k.n(RuntimeField::EventScaleAnchorMs) == 0. {
            k.set(RuntimeField::EventScaleAnchorMs, now as f64);
            k.set(RuntimeField::EventScaleDurationMs, 950.);
            let start: [f64; 3] = p[frame_word::PRIMARY_SCALE..frame_word::SECONDARY_SCALE]
                .try_into()
                .unwrap();
            p[frame_word::START_SCALE..frame_word::SCALE_RESET_PENDING].copy_from_slice(&start);
            p[frame_word::SECONDARY_SCALE..frame_word::TARGET_SCALE].copy_from_slice(&start);
            effect(
                events,
                4.,
                now as f64,
                [
                    start[0],
                    start[1],
                    start[2],
                    (p[frame_word::TARGET_SCALE] * 100.).round(),
                ],
            );
        }
        let unsigned = now.wrapping_sub(uint(k.n(RuntimeField::EventScaleAnchorMs)));
        let elapsed = if unsigned > 950 {
            950.
        } else {
            max(0., now as f64 - k.n(RuntimeField::EventScaleAnchorMs))
        };
        let start = p[frame_word::START_SCALE..frame_word::SCALE_RESET_PENDING]
            .try_into()
            .unwrap();
        let target = p[frame_word::TARGET_SCALE..frame_word::START_SCALE]
            .try_into()
            .unwrap();
        p[frame_word::PRIMARY_SCALE..frame_word::SECONDARY_SCALE]
            .copy_from_slice(&event_scale(start, target, elapsed));
        let fraction = f(f(elapsed.min(600.)) / f(600.));
        let inverse = f(f(1.) - fraction);
        for axis in 0..3 {
            p[frame_word::SECONDARY_SCALE + axis] =
                f(f(p[frame_word::TARGET_SCALE + axis] * fraction)
                    + f(p[frame_word::START_SCALE + axis] * inverse));
        }
        if unsigned > 950 {
            k.set(RuntimeField::EventScaleAnchorMs, 0.);
            k.set(RuntimeField::EventScaleMode, 0.);
        }
    }
    if k.flag(Flag::VisualScaleRestorePending)
        || p[frame_word::HAS_TRANSITION_ANCHOR] != 0. && p[frame_word::TRANSITION_ANCHOR_MS] == 0.
    {
        k.flags[Flag::VisualScaleRestorePending as usize] = 0;
        p[frame_word::HAS_TRANSITION_ANCHOR] = 1.;
        p[frame_word::TRANSITION_ANCHOR_MS] = now as f64;
        effect(events, 1., now as f64, [0.; 4]);
    }
    if p[frame_word::HAS_TRANSITION_ANCHOR] == 0. {
        return;
    }
    let elapsed = min(
        600.,
        max(0., now as f64 - p[frame_word::TRANSITION_ANCHOR_MS]),
    );
    p[frame_word::VISUAL_X..frame_word::HAS_TRANSITION_ANCHOR]
        .copy_from_slice(&flatten_restore(elapsed));
    if p[frame_word::VISUAL_X..frame_word::HAS_TRANSITION_ANCHOR]
        .iter()
        .all(|x| *x >= 1.)
    {
        p[frame_word::VISUAL_X..frame_word::HAS_TRANSITION_ANCHOR].fill(1.);
        p[frame_word::HAS_TRANSITION_ANCHOR] = 0.;
        p[frame_word::TRANSITION_ANCHOR_MS] = 0.;
    }
}

/// Packet: 38 scalar frame inputs, then five scalars per rail/event definition.
/// The old compatibility shell supplies this packet until its consumers retire;
/// every substep continuation below runs synchronously in this native scope.
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn advance(packet: &[f64]) -> Result<Vec<f64>> {
    advance_with_policy(packet, |_| Ok(()))
}
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn advance_with_policy(
    packet: &[f64],
    policy: impl FnMut(ModeFrame<'_>) -> Result<()>,
) -> Result<Vec<f64>> {
    validate(packet)?;
    super::native::with_outer_phase(|phase| {
        let (step, kart) = phase.parts();
        advance_in(
            step,
            kart,
            &mut environment::LegacyEnvironment,
            packet,
            policy,
        )
        .map(FrameOutput::into_wire)
    })
}
#[cfg(all(test, not(feature = "app-world")))]
pub(crate) fn advance(packet: &[f64]) -> Result<Vec<f64>> {
    validate(packet)?;
    STEP.with(|step| {
        KART.with(|kart| {
            advance_in(
                &mut step.borrow_mut(),
                &mut kart.borrow_mut(),
                &mut environment::LegacyEnvironment,
                packet,
                |_| Ok(()),
            )
            .map(FrameOutput::into_wire)
        })
    })
}
pub(crate) fn validate(packet: &[f64]) -> Result<()> {
    if packet.len() < HEADER || packet.iter().any(|v| !v.is_finite()) {
        return Err("Invalid outer frame packet");
    }
    let rails = packet[frame_word::RAIL_ROWS] as usize;
    let definitions = packet[frame_word::EVENT_ROWS] as usize;
    if rails > 100001
        || definitions > 512
        || packet[frame_word::RAIL_ROWS] != rails as f64
        || packet[frame_word::EVENT_ROWS] != definitions as f64
        || packet.len() != HEADER + (rails + definitions) * 5
        || packet[frame_word::TIME] < 0.
        || packet[frame_word::TIME] > u32::MAX as f64
        || packet[frame_word::TIME].fract() != 0.
        || packet[frame_word::COLLISION_X..frame_word::WHEEL_POSITION]
            .iter()
            .any(|v| *v <= 0.)
    {
        return Err("Invalid outer frame configuration");
    }
    let event_table = &packet[HEADER + rails * 5..];
    for row in event_table.chunks_exact(5) {
        if row[1] != 0. && ![60., 100., 180., 320.].contains(&row[2])
            || row[3] != 0. && ![1., 1.5, 2., 3., 3.2, 5., 9.].contains(&row[4])
        {
            return Err("Unsupported native event effect");
        }
    }
    Ok(())
}
/// Fixed-size results stay inline. Only frames that emit events need storage
/// for the variable-length tail. Compatibility callers still receive one vector.
#[cfg_attr(
    not(feature = "app-world"),
    allow(dead_code, reason = "Standalone sessions consume only the persistent header")
)]
pub struct FrameOutput {
    pub header: [f64; HEADER],
    pub elapsed: f64,
    pub commands: u32,
    pub events: Vec<f64>,
}

#[cfg(any(test, feature = "app-world"))]
impl FrameOutput {
    pub(crate) fn into_wire(self) -> Vec<f64> {
        let mut words = Vec::with_capacity(HEADER + 3 + self.events.len());
        words.extend(self.header);
        words.extend([
            self.elapsed,
            self.commands as f64,
            self.events.len() as f64 / 6.,
        ]);
        words.extend(self.events);
        words
    }

    #[cfg(feature = "app-world")]
    pub(crate) fn from_wire(words: &[f64]) -> Result<Self> {
        let Some((header, tail)) = words.split_first_chunk::<HEADER>() else {
            return Err("Incomplete outer frame header");
        };
        let [elapsed, commands, _, events @ ..] = tail else {
            return Err("Incomplete outer frame result");
        };
        Ok(Self {
            header: *header,
            elapsed: *elapsed,
            commands: *commands as u32,
            events: events.to_vec(),
        })
    }
}

#[cfg(all(test, feature = "app-world"))]
#[test]
fn typed_frame_round_trips_header_commands_and_event_rows() {
    let mut words: Vec<_> = (0..HEADER).map(|v| v as f64).collect();
    words.extend([16., 3., 2., 1., -0., 2., 0., 0., 0., 4., 3., 2., 1., 0., 0.]);
    let result = FrameOutput::from_wire(&words).unwrap();
    assert_eq!(result.commands, 3);
    assert_eq!(result.events.len(), 12);
    let wire = result.into_wire();
    assert_eq!(wire.len(), words.len());
    for (a, b) in wire.iter().zip(&words) {
        assert_eq!(a.to_bits(), b.to_bits());
    }
}

pub(crate) fn advance_in(
    mut s: &mut Step,
    mut k: &mut Kart,
    environment: &mut impl environment::StepEnvironment,
    packet: &[f64],
    mut policy: impl FnMut(ModeFrame<'_>) -> Result<()>,
) -> Result<FrameOutput> {
    let rails = packet[frame_word::RAIL_ROWS] as usize;
    let rail_table = &packet[HEADER..HEADER + rails * 5];
    let event_table = &packet[HEADER + rails * 5..];

    if ![1., 2., 3.].contains(&k.values[kart_word::SPEED_SLOT_COUNT]) {
        return Err("Invalid native inventory");
    }
    let mut p: [f64; HEADER] = packet[..HEADER].try_into().unwrap();
    let mut events = Vec::new();
    prepare(&mut s, &mut k, &p);
    s.io[step_word::SEAMLESS_BOOST_STARTED] = 0.;
    s.io[step_word::SUBSTEP_COUNT] = 0.;
    s.io[step_word::ROUTE_SAMPLE_REQUESTED] = 0.;
    s.io[step_word::RAIL_FRAME_PRODUCED] = 0.;
    s.io[step_word::OFF_COURSE_CONTACT] = 0.;
    k.clock(uint(p[frame_word::TIME]));
    let elapsed = k.values[kart_word::ELAPSED_MS];
    k.set(RuntimeField::CurrentUpdateMs, p[frame_word::TIME]);
    k.set(
        RuntimeField::CurrentReverseSnapshot,
        f(p[frame_word::REVERSE]),
    );
    let accel = k.n(RuntimeField::LiveForwardAccel);
    let drag = k.n(RuntimeField::LiveDragFactor);
    if k.values[GROUNDED] != 0.
        && s.road(s.io[step_word::PREVIOUS_ROAD_SURFACE] as usize).kind == 13.
    {
        k.set(RuntimeField::LiveForwardAccel, f(6000.));
        k.set(RuntimeField::LiveDragFactor, f(0.5));
    }
    k.flags[Flag::CollisionMotionHit as usize] = 0;
    k.set(RuntimeField::CollisionMotionStrength, 0.);
    k.flags[Flag::P3553CrashEffectRequest as usize] = 0;
    k.flags[Flag::LandingMotionTrigger as usize] = 0;
    k.set(RuntimeField::LandingShockAudioStrength, 0.);
    let now = uint(p[frame_word::TIME]);
    k.event_gravity(now);
    k.instant_wall(now);
    s.io[step_word::MAX_RESPONSE_MAGNITUDE] = 0.;
    s.io[step_word::SAVED_POSITION_COUNT] = 0.;
    let position = v(&k.values, kart_word::POSITION);
    s.frame_positions[..3].copy_from_slice(&position);
    let result = (|| {
        if k.flag(Flag::FullPhysicsBypass)
            || k.mode[mode_word::POLICY_ENABLED] != 0.
                && k.mode[mode_word::MODE_CONTACT_POLICY] != 0.
                && k.mode[mode_word::MODE_FREEZE_PHYSICS] != 0.
        {
            s.io[step_word::GROUND_BOOST_ACTIVE] = 0.;
            if s.io[step_word::GROUND_BOOST_REQUEST] != 0. {
                s.io[step_word::GROUND_BOOST_REQUEST] = 0.;
                s.io[step_word::GROUND_BOOST_RESULT_READY] = 1.;
                s.io[step_word::GROUND_BOOST_ACCEPTED] = 0.;
            }
            k.values[VELOCITY..ANGULAR + 3].fill(0.);
            for offset in [FORCE, TORQUE, STAGED_FORCE, STAGED_TORQUE] {
                put(&mut k.values, offset, [0.; 3]);
            }
            k.state_timer(elapsed);
            let mut remaining = elapsed;
            while k.flag(Flag::FullPhysicsBypass) && remaining > 0. {
                let slice = remaining.min(2.);
                k.refill(f(f(slice) * f(0.001)), now);
                remaining -= slice;
            }
        } else {
            if k.n(RuntimeField::ObstacleSuppressionRemainingMs) > 0. {
                let remaining = max(
                    0.,
                    k.n(RuntimeField::ObstacleSuppressionRemainingMs) - max(0., elapsed.trunc()),
                );
                k.set(RuntimeField::ObstacleSuppressionRemainingMs, remaining);
                if remaining == 0. {
                    if !k.flag(Flag::RaceMotionLocked) {
                        k.flags[Flag::PressProtected1C0 as usize] = 0;
                    }
                    k.set(RuntimeField::PressState, 0.);
                    k.flags[Flag::ObstacleSuppressionLatch as usize] = 0;
                    if mode(&p) != 0. {
                        k.flags[Flag::VisualScaleRestorePending as usize] = 1;
                    }
                    effect(&mut events, 2., now as f64, [1., 0., 0., 0.]);
                }
            }
            let mut remaining = elapsed;
            while remaining > 0. {
                let slice = remaining.min(2.);
                s.begin_in(environment, &mut k, f(f(slice) * f(0.001)))
                    .map_err(|_| "Native substep begin rejected")?;
                loop {
                    let status = s
                        .resume_in(environment, &mut k)
                        .map_err(|_| "Native substep continuation rejected")?;
                    match status {
                        0 => break,
                        1..=3 => press(&mut s, &mut k, &mut p, status, &mut events),
                        10 => {
                            let row = rail_table
                                .chunks_exact(5)
                                .find(|row| row[0] == s.io[step_word::RAIL_SURFACE])
                                .ok_or("Unregistered native rail configuration")?;
                            k.values[kart_word::RAIL_MIN_SPEED..kart_word::CLASSIC_PHYSICS]
                                .copy_from_slice(&row[1..5]);
                            s.io[step_word::RAIL_CONFIG_APPLIED] = 1.;
                        }
                        20 => {
                            for index in 0..s.io[step_word::EVENT_COUNT] as usize {
                                let input = s.event_inputs.get(index);
                                let code = input.status as u32;
                                if code == 0 {
                                    continue;
                                }
                                let id = input.id;
                                let row = event_table
                                    .chunks_exact(5)
                                    .find(|row| row[0] == id)
                                    .ok_or("Unregistered native event configuration")?;
                                if row[1] != 0. {
                                    p[frame_word::TARGET_SCALE..frame_word::START_SCALE]
                                        .fill(f(f(row[2]) / f(100.)));
                                    k.set(RuntimeField::EventScaleAnchorMs, 0.);
                                    k.set(RuntimeField::EventScaleMode, 1.);
                                }
                                if row[3] != 0. {
                                    for axis in 0..3 {
                                        k.values[VELOCITY + axis] =
                                            f(f(k.values[VELOCITY + axis]) / 4.);
                                        k.values[ANGULAR + axis] =
                                            f(f(k.values[ANGULAR + axis]) / 5.);
                                    }
                                    k.set(RuntimeField::GravityDivisor, f(row[4]));
                                }
                                if code & 2 != 0 {
                                    effect(&mut events, 5., now as f64, [id, 0., 0., 0.]);
                                }
                            }
                        }
                        _ => return Err("Unknown native substep continuation"),
                    }
                }
                {
                    let Kart {
                        values,
                        flags,
                        mode,
                        ..
                    } = &mut *k;
                    policy(ModeFrame {
                        stage: 0,
                        values,
                        flags,
                        mode,
                        packet: &mut p,
                        io: &s.io,
                    })?;
                }
                while k.mode[mode_word::QUEUED_BOOSTERS] > 0. {
                    k.mode[mode_word::QUEUED_BOOSTERS] -= 1.;
                    k.grant_booster();
                }
                s.io[step_word::SAVED_POSITION_COUNT] += 1.;
                let offset = s.io[step_word::SAVED_POSITION_COUNT] as usize * 3;
                s.frame_positions[offset..offset + 3]
                    .copy_from_slice(&k.values[..kart_word::VELOCITY]);
                s.io[step_word::MAX_RESPONSE_MAGNITUDE] = max(
                    s.io[step_word::MAX_RESPONSE_MAGNITUDE],
                    k.n(RuntimeField::CollisionResponseMagnitudeB6C),
                );
                k.set(
                    RuntimeField::LandingShockAudioStrength,
                    s.io[step_word::MAX_RESPONSE_MAGNITUDE],
                );
                remaining -= slice;
            }
        }
        k.set(RuntimeField::LiveForwardAccel, accel);
        k.set(RuntimeField::LiveDragFactor, drag);
        {
            let Kart {
                values,
                flags,
                mode,
                ..
            } = &mut *k;
            policy(ModeFrame {
                stage: 1,
                values,
                flags,
                mode,
                packet: &mut p,
                io: &s.io,
            })?;
        }
        if k.mode[mode_word::POLICY_ENABLED] == 0. || k.mode[mode_word::MODE_CONTACT_POLICY] == 0. {
            scales(&mut k, &mut p, &mut events);
        }
        if k.flag(Flag::FullPhysicsBypass) {
            k.values[kart_word::GAUGE_RATIO] = k.gauge_ratio();
            k.values[kart_word::DRIFT_ENERGY] = k.n(RuntimeField::PendingGauge);
        }
        let commands = k.finish_frame(p[frame_word::TIME]);
        // The final presentation sync publishes these
        // after frame-tail rules, including special bcharge surfaces.
        k.values[kart_word::GAUGE_RATIO] = k.gauge_ratio();
        k.values[kart_word::DRIFT_ENERGY] = k.n(RuntimeField::PendingGauge);
        Ok(FrameOutput {
            header: p,
            elapsed,
            commands,
            events,
        })
    })();
    if result.is_err() {
        s.busy = false;
        s.frame_active = false;
        s.accept_pending = false;
    }
    result
}

/// Shared local and remote event growth curve.
pub fn event_scale(start: [f64; 3], target: [f64; 3], elapsed: f64) -> [f64; 3] {
    if elapsed >= 950. {
        return target;
    }
    // Preserve the staged f32 interpolation order across the growth curve.
    let mut index = 0;
    while index + 1 < SCALE.len() && elapsed > SCALE[index + 1][0] {
        index += 1;
    }
    let from = SCALE[index];
    let to = SCALE[(index + 1).min(SCALE.len() - 1)];
    let fraction = f(f(elapsed - from[0]) / f(to[0] - from[0]));
    let inverse = f(f(1.) - fraction);
    std::array::from_fn(|axis| {
        let step = f(f(target[axis] - start[axis]) / f(7.));
        let a = f(f(step * f(from[axis + 1])) + start[axis]);
        let b = f(f(step * f(to[axis + 1])) + start[axis]);
        f(f(b * fraction) + f(a * inverse))
    })
}
/// Shared press restoration curve; caller owns clamping and anchor lifecycle.
pub fn flatten_restore(elapsed: f64) -> [f64; 3] {
    let mut index = 0;
    while index + 1 < RESTORE.len() && elapsed > RESTORE[index + 1][0] {
        index += 1;
    }
    let from = RESTORE[index];
    let to = RESTORE[(index + 1).min(RESTORE.len() - 1)];
    let interval = to[0] - from[0];
    let fraction = if interval == 0. {
        0.
    } else {
        f(f(elapsed - from[0]) / f(interval))
    };
    let inverse = f(1. - fraction);
    std::array::from_fn(|axis| f(f(f(to[axis + 1]) * fraction) + f(f(from[axis + 1]) * inverse)))
}
