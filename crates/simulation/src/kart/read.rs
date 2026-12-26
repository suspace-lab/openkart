//! Read-only physics dependencies for native observation systems. These queries
//! borrow the authoritative components in place; they never enter a thread-local
//! fallback scope, take the stable Boxes out of components, or consume event edges.
use super::{
    kart_word, layout::observation, mode_word, step_word, storage::Owner, BoosterHudEvent, Flag,
    KartColumns, RuntimeField, LEN,
};
use crate::{app_runtime::Result as NativeResult, kart::substep::StepColumns};
use bevy_ecs::{
    prelude::*,
    system::{SystemParam, SystemState},
    world::WorldId,
};

#[derive(SystemParam)]
pub struct PhysicsReadParams<'w, 's> {
    karts: Query<'w, 's, &'static KartColumns>,
    steps: Query<'w, 's, &'static StepColumns>,
    kart_owner: Option<Res<'w, Owner<KartColumns>>>,
    step_owner: Option<Res<'w, Owner<StepColumns>>>,
}
impl PhysicsReadParams<'_, '_> {
    pub fn read(&self) -> NativeResult<PhysicsRead<'_>> {
        let columns = self
            .karts
            .get(
                self.kart_owner
                    .as_deref()
                    .ok_or("Native observation kart owner rejected")?
                    .entity(),
            )
            .map_err(|_| "Native observation kart owner rejected")?;
        let step = self
            .steps
            .get(
                self.step_owner
                    .as_deref()
                    .ok_or("Native step owner rejected")?
                    .entity(),
            )
            .map_err(|_| "Native observation step owner rejected")?;
        PhysicsRead::from_columns(columns, step)
    }
}

impl<'a> PhysicsRead<'a> {
    pub(crate) fn from_columns(
        columns: &'a KartColumns,
        step: &'a StepColumns,
    ) -> NativeResult<Self> {
        let kart = columns
            .state
            .as_deref()
            .ok_or("Native observation kart phase active")?;
        let io = step.io().ok_or("Native observation step phase active")?;
        Ok(PhysicsRead {
            kart,
            step,
            numbers: &kart.values,
            flags: &kart.flags,
            mode: &kart.mode,
            booster_hud_event: kart.booster_hud_event,
            io,
        })
    }
}

impl PhysicsRead<'_> {
    pub fn drift_surface(&self) -> Option<crate::app_runtime::DriftSurface> {
        let step = self.step.state.as_deref()?;
        (!step.roads.is_empty()).then(|| crate::app_runtime::Drift::surface(self.kart, step))
    }
}
pub struct PhysicsRead<'a> {
    kart: &'a super::Kart,
    step: &'a StepColumns,
    numbers: &'a [f64; LEN],
    flags: &'a [u8; super::FLAG_LEN],
    mode: &'a [f64; 64],
    booster_hud_event: Option<BoosterHudEvent>,
    io: &'a [f64; 64],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChargerPresentation {
    pub active: bool,
    pub duration: f64,
}
pub struct SlotPresentation<'a> {
    pub items: &'a [f64],
    pub disabled: &'a [f64],
    pub window_visible: bool,
}

/// The resident Kart feedback used by the frame protocol and touch displays.
/// Reading it leaves input commands, timers and observation edges untouched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrivingFeedback {
    pub small_boost_ready: bool,
    pub small_boost_auto_safe: bool,
    pub secondary_supported: bool,
    pub secondary_charge: f64,
    pub secondary_active: bool,
}

impl DrivingFeedback {
    pub fn from_kart(numbers: &[f64; LEN], flags: &[u8; super::FLAG_LEN]) -> Self {
        let secondary_active = flags[Flag::InstantAccelerationActive as usize] != 0;
        let gauge_length = numbers[kart_word::INST_ACCEL_GAUGE_LENGTH];
        Self {
            small_boost_ready: numbers[RuntimeField::DriftLifecycleB50.word()] > 0.,
            small_boost_auto_safe: numbers[RuntimeField::PhysicsState.word()] == 0.
                && !secondary_active,
            secondary_supported: gauge_length > 0.,
            secondary_charge: if gauge_length as f32 <= 0. {
                0.
            } else {
                numbers[RuntimeField::InstantGauge.word()] / gauge_length
            },
            secondary_active,
        }
    }
}

#[derive(Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WheelSample {
    pub contact: bool,
    pub compression_ratio: Option<f64>,
    pub compression_delta: Option<f64>,
    pub delta_time_ms: Option<f64>,
    pub compression_rate_per_sec: Option<f64>,
    pub normal: Option<[f64; 3]>,
    pub contact_point: Option<[f64; 3]>,
    pub tilt_deg: Option<f64>,
}

#[derive(Default, Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WheelSnapshot {
    pub front_left: Option<WheelSample>,
    pub front_right: Option<WheelSample>,
    pub rear_left: Option<WheelSample>,
    pub rear_right: Option<WheelSample>,
    pub drift_duration_ms: Option<f64>,
    pub boost_remaining_ms: Option<f64>,
}

fn wheel_snapshot(a: &[f64; LEN], dt: f64) -> WheelSnapshot {
    if dt <= 0. {
        return WheelSnapshot::default();
    }
    // wheel_queries uses +right for even indices and +forward for the first pair.
    let wheel = |i: usize| {
        let contact = a[kart_word::HIT + i] != 0.;
        let hit = super::wheel_query(a, i).filter(|_| contact);
        if contact && hit.is_none() {
            return None;
        }
        let delta = contact.then_some(a[kart_word::CHANGE + i]);
        let normal = hit.map(|q| q.normal);
        Some(WheelSample {
            contact,
            compression_ratio: contact.then_some(a[kart_word::COMPRESSION + i]),
            compression_delta: delta,
            delta_time_ms: contact.then_some(dt * 1000.),
            compression_rate_per_sec: delta.map(|d| d / dt),
            normal,
            contact_point: hit.map(|q| q.point),
            tilt_deg: normal.and_then(|[x, y, z]| {
                let length = x.hypot(y).hypot(z);
                (length > 0.).then(|| (y / length).clamp(-1., 1.).acos().to_degrees())
            }),
        })
    };
    WheelSnapshot {
        front_left: wheel(1),
        front_right: wheel(0),
        rear_left: wheel(3),
        rear_right: wheel(2),
        drift_duration_ms: Some(a[kart_word::DRIFT_TIME] * 1000.),
        boost_remaining_ms: Some(a[kart_word::BOOST_SECONDS].max(0.) * 1000.),
    }
}

#[test]
fn wheels_use_existing_queries_and_the_physics_step_not_sample_interval() {
    let mut a = [0.; LEN];
    assert!(wheel_snapshot(&a, 0.).front_right.is_none());
    for i in 0..4 {
        a[kart_word::HIT + i] = 1.;
        a[kart_word::CHANGE + i] = -0.25;
        super::publish_wheel_query(
            &mut a,
            i,
            Some(super::WheelQuery {
                point: [i as f64, 0., 0.],
                normal: [1., 1., 0.],
                motion: [0.; 3],
            }),
        );
    }
    let s = wheel_snapshot(&a, 0.002);
    for (w, id) in [s.front_left, s.front_right, s.rear_left, s.rear_right]
        .into_iter()
        .zip([1., 0., 3., 2.])
    {
        let w = w.unwrap();
        assert_eq!(w.contact_point.unwrap()[0], id);
        assert!((w.tilt_deg.unwrap() - 45.).abs() < 1e-6);
        assert_eq!(w.compression_rate_per_sec, Some(-125.));
    }
    let s = wheel_snapshot(&[0.; LEN], 0.002);
    for w in [s.front_left, s.front_right, s.rear_left, s.rear_right].map(Option::unwrap) {
        assert!(
            !w.contact && w.normal.is_none() && w.contact_point.is_none() && w.tilt_deg.is_none()
        );
    }
}

impl PhysicsRead<'_> {
    pub fn wheel_snapshot(&self) -> WheelSnapshot {
        wheel_snapshot(
            self.numbers,
            self.step.state.as_ref().map_or(0., |step| step.dt),
        )
    }
    /// A compatibility observation may copy these arrays at its publication
    /// boundary. Native consumers should read the borrowed semantic fields.
    pub fn numbers(&self) -> &[f64; LEN] {
        self.numbers
    }
    pub fn flags(&self) -> &[u8; super::FLAG_LEN] {
        self.flags
    }
    pub fn io(&self) -> &[f64; 64] {
        self.io
    }

    /// Same boundary as the native physics phase, including latched wheel contacts.
    pub fn left_course(&self) -> bool {
        self.io[step_word::OFF_COURSE_CONTACT] != 0. || self.numbers[kart_word::POSITION_Y] < -5.
    }

    /// Drift state and the race's cumulative, debounced crash counter.
    /// Neither field requires acknowledging pending audio or motion effects.
    pub fn driving_events(&self) -> (bool, u32) {
        (
            self.numbers[kart_word::DRIFTING] != 0.,
            self.numbers[RuntimeField::ResultCrashCount.word()] as u32,
        )
    }

    pub fn driving_feedback(&self) -> DrivingFeedback {
        DrivingFeedback::from_kart(self.numbers, self.flags)
    }
    pub fn booster_hud_event(&self) -> Option<BoosterHudEvent> {
        self.booster_hud_event
    }

    pub fn team_nitro(&self) -> Option<(f64, u32)> {
        (self.numbers[kart_word::TEAM_BOOSTER] != 0.
            && self.numbers[kart_word::EXTERNAL_TEAM_GAUGE] != 0.)
            .then(|| {
                (
                    self.numbers[RuntimeField::TeamGaugeValue.word()],
                    crate::app_runtime::number_word(
                        self.numbers[RuntimeField::TeamGaugeSettledAtMs.word()],
                    ),
                )
            })
    }
    pub fn charger(&self) -> NativeResult<ChargerPresentation> {
        let mut duration = (((self.numbers[kart_word::CHARGER_SYSTEM_USE_TIME] as f32 as f64)
            * self.numbers[RuntimeField::ChargerDurationScale.word()])
            as f32 as f64)
            .max(1.)
            .trunc();
        if self.mode[mode_word::POLICY_ENABLED] != 0. && self.mode[mode_word::BOOST_POLICY] == 3. {
            duration = (duration * 1.5).trunc();
            if duration < 1. || duration > 2147483647. || !duration.is_finite() {
                return Err("Invalid projected charger duration");
            }
        }
        Ok(ChargerPresentation {
            active: self.flags[Flag::ChargerActive as usize] != 0,
            duration,
        })
    }
    pub fn slots(&self) -> NativeResult<SlotPresentation<'_>> {
        // Preserve the original numeric-to-usize conversion and subsequent
        // capacity check, including zero capacity and its empty row semantics.
        let count = self.numbers[kart_word::SPEED_SLOT_COUNT] as usize;
        if count > 5 {
            return Err("Invalid native slot capacity");
        }
        let items = &self.numbers[kart_word::SPEED_SLOTS..kart_word::SPEED_SLOTS + count];
        let disabled = &self.numbers[kart_word::SLOT_DISABLED..kart_word::SLOT_DISABLED + count];
        let end = self.numbers[RuntimeField::TeamSlotWindowEndMs.word()];
        Ok(SlotPresentation {
            items,
            disabled,
            window_visible: end != 0. && end - 1000. >= 0. && disabled.iter().any(|v| *v != 0.),
        })
    }
}

/// Cached SystemParam access for explicitly requested phases that have not yet become
/// ordinary Bevy systems. A context belongs to exactly one App World.
pub struct ReadContext {
    world: WorldId,
    state: SystemState<PhysicsReadParams<'static, 'static>>,
}
impl ReadContext {
    pub fn new(world: &mut World) -> Self {
        Self {
            world: world.id(),
            state: SystemState::new(world),
        }
    }
    pub fn read<R>(
        &mut self,
        world: &World,
        run: impl FnOnce(PhysicsRead<'_>) -> NativeResult<R>,
    ) -> NativeResult<R> {
        if world.id() != self.world {
            return Err("Foreign native observation World");
        }
        let params = self.state.get(world);
        run(params.read()?)
    }
}

/// Exact input sampled by the audio planner at its original consume phase.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioInput {
    pub speed: f64,
    pub collision: f64,
    pub steering: f64,
    pub state: f64,
    pub dual: f64,
    pub drifting: f64,
    pub triangle: f64,
    pub charger: u8,
    pub exceed: u8,
    pub animation: f64,
    pub landing: u8,
    pub landing_strength: f64,
}
#[derive(SystemParam)]
pub struct PhysicsAudioParams<'w, 's> {
    karts: Query<'w, 's, &'static mut KartColumns>,
    steps: Query<'w, 's, &'static StepColumns>,
    kart_owner: Option<Res<'w, Owner<KartColumns>>>,
    step_owner: Option<Res<'w, Owner<StepColumns>>>,
}
impl PhysicsAudioParams<'_, '_> {
    pub fn extract_and_acknowledge(&mut self) -> NativeResult<AudioInput> {
        self.extract(false)
    }

    fn extract(&mut self, placement_sounds: bool) -> NativeResult<AudioInput> {
        // Validate both selected owners before touching either component.
        let step = self
            .steps
            .get(
                self.step_owner
                    .as_deref()
                    .ok_or("Native audio step owner rejected")?
                    .entity(),
            )
            .map_err(|_| "Native audio step owner rejected")?;
        let io = step.io().ok_or("Native audio step phase active")?;
        let mut columns = self
            .karts
            .get_mut(
                self.kart_owner
                    .as_deref()
                    .ok_or("Native audio kart owner rejected")?
                    .entity(),
            )
            .map_err(|_| "Native audio kart owner rejected")?;
        let kart = columns
            .state
            .as_deref_mut()
            .ok_or("Native audio kart phase active")?;
        let velocity = kart.values[kart_word::VELOCITY..kart_word::ANGULAR]
            .try_into()
            .unwrap();
        let mut input = AudioInput {
            speed: 0.,
            collision: kart.values[RuntimeField::CollisionAudioStrength.word()],
            steering: kart.values[RuntimeField::SteeringCollisionAudioGain.word()],
            state: kart.values[RuntimeField::PhysicsState.word()],
            dual: kart.values[RuntimeField::DualBoosterState.word()],
            drifting: kart.values[kart_word::DRIFTING],
            triangle: if placement_sounds && io[step_word::PRIMARY_WHEEL_TRIANGLE] < 0. {
                step.placement_sound_index()
                    .map_or(-1., |index| index as f64)
            } else {
                io[step_word::PRIMARY_WHEEL_TRIANGLE]
            },
            charger: kart.flags[Flag::ChargerActive as usize],
            exceed: kart.flags[Flag::InstantAccelerationActive as usize],
            animation: kart.values[RuntimeField::AnimationSlot.word()],
            landing: kart.flags[Flag::LandingMotionTrigger as usize],
            landing_strength: kart.values[RuntimeField::LandingShockAudioStrength.word()],
        };
        // The original handler cleared these edges before calculating speed or
        // checking audio configuration. Keep that partial-failure boundary.
        kart.acknowledge(3);
        columns.access_revision = columns.access_revision.wrapping_add(1);
        input.speed = crate::dynamic::hypot(velocity);
        Ok(input)
    }
}
pub struct AudioContext {
    world: WorldId,
    state: SystemState<PhysicsAudioParams<'static, 'static>>,
}
impl AudioContext {
    pub fn new(world: &mut World) -> Self {
        Self {
            world: world.id(),
            state: SystemState::new(world),
        }
    }
    pub fn extract_and_acknowledge(&mut self, world: &mut World) -> NativeResult<AudioInput> {
        if world.id() != self.world {
            return Err("Foreign native audio World");
        }
        self.state.get_mut(world).extract_and_acknowledge()
    }

    /// Native hosts append placement sounds after the static and moving triangles.
    pub fn extract_with_placement_sounds(&mut self, world: &mut World) -> NativeResult<AudioInput> {
        if world.id() != self.world {
            return Err("Foreign native audio World");
        }
        self.state.get_mut(world).extract(true)
    }
}

// Deferred optimization (physics-read-projection): read-only observers borrow actual
// Kart/Step columns without TLS or component loans. Semantic field storage is
// still the ordered f64 arrays; a fully named numerical layout or
// native libm/SIMD is not yet measured. Preserve ABI pointers, signed zero/NaN,
// consumer sampling/ack phases, checkpoint and error semantics before replacing
// that layout. Native mutable simulation uses the separate explicit KernelParams contexts;
// the compatibility adapter retains its selected scope at compatibility seams.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_runtime as core;
    fn bits(values: &[f64]) -> Vec<u64> {
        values.iter().map(|v| v.to_bits()).collect()
    }
    #[test]
    fn garage_review_boundary_reads_current_contact_and_height() {
        let mut world = World::new();
        core::in_world(&mut world, core::prepare);
        let mut reader = ReadContext::new(&mut world);
        for (contact, height, expected) in [
            (1., 10., true),
            (0., 10., false),
            (0., -5., false),
            (0., -5.01, true),
        ] {
            core::in_world(&mut world, || {
                core::buffer(1, 0, 0, kart_word::POSITION_Y, 1, Some(&[height])).unwrap();
                core::buffer(2, 0, 0, step_word::OFF_COURSE_CONTACT, 1, Some(&[contact])).unwrap();
            });
            reader
                .read(&world, |read| {
                    assert_eq!(read.left_course(), expected);
                    Ok(())
                })
                .unwrap();
        }
    }

    #[test]
    fn xun_charger_duration_uses_enabled_policy_three() {
        let mut world = World::new();
        core::in_world(&mut world, || {
            core::prepare();
            core::buffer(
                1,
                0,
                0,
                kart_word::CHARGER_SYSTEM_USE_TIME,
                1,
                Some(&[3000.]),
            )
            .unwrap();
            core::buffer(
                1,
                0,
                0,
                RuntimeField::ChargerDurationScale.word(),
                1,
                Some(&[1.]),
            )
            .unwrap();
        });
        let mut read = ReadContext::new(&mut world);
        for (mode, expected) in [([0., 3.], 3000.), ([1., 2.], 3000.), ([1., 3.], 4500.)] {
            core::in_world(&mut world, || {
                core::buffer(1, 4, 0, 0, 2, Some(&mode)).unwrap();
            });
            read.read(&world, |physics| {
                assert_eq!(physics.charger()?.duration, expected);
                Ok(())
            })
            .unwrap();
        }
    }

    #[test]
    fn direct_queries_preserve_bits_authority_and_pure_reads() {
        let mut world = World::new();
        core::in_world(&mut world, || {
            core::prepare();
            let mut values = [0.; LEN];
            values[kart_word::POSITION] = -0.;
            values[kart_word::POSITION_Y] = f64::from_bits(0x7ff8_0000_0000_0001);
            values[RuntimeField::ChargerDurationScale.word()] = 0.75;
            values[kart_word::SPEED_SLOTS..243].copy_from_slice(&[0., 5., -1.]);
            values[kart_word::SLOT_DISABLED..248].copy_from_slice(&[0., -0., 1.]);
            values[kart_word::SPEED_SLOT_COUNT] = 3.;
            values[kart_word::CHARGER_SYSTEM_USE_TIME] = 1234.125;
            values[RuntimeField::TeamSlotWindowEndMs.word()] = 1000.;
            core::buffer(1, 0, 0, 0, LEN, Some(&values)).unwrap();
            core::buffer(1, 1, 0, 17, 1, Some(&[1.])).unwrap();
            core::buffer(1, 4, 0, 0, 2, Some(&[1., 3.])).unwrap();
            core::buffer(2, 0, 0, 0, 3, Some(&[-0., 11., 12.])).unwrap();
        });
        let mut context = ReadContext::new(&mut world);
        let columns = world.query::<&KartColumns>().single(&world).unwrap();
        let address = columns.values().unwrap().as_ptr();
        let revision = columns.access_revision();
        let expected = bits(columns.values().unwrap());
        for _ in 0..2 {
            context
                .read(&world, |read| {
                    assert_eq!(read.numbers().as_ptr(), address);
                    assert_eq!(bits(read.numbers()), expected);
                    assert_eq!(
                        read.io()[step_word::WHEEL_POSITION].to_bits(),
                        (-0f64).to_bits()
                    );
                    let slots = read.slots()?;
                    assert_eq!(slots.items, [0., 5., -1.]);
                    assert_eq!(bits(slots.disabled), bits(&[0., -0., 1.]));
                    assert!(slots.window_visible);
                    assert_eq!(
                        read.charger()?,
                        ChargerPresentation {
                            active: true,
                            duration: 1387.
                        }
                    );
                    Ok(())
                })
                .unwrap();
        }
        assert_eq!(
            world
                .query::<&KartColumns>()
                .single(&world)
                .unwrap()
                .access_revision(),
            revision
        );
        assert_eq!(
            context.read(&World::new(), |_| Ok(())),
            Err("Foreign native observation World")
        );
        let duplicate = world
            .spawn(KartColumns {
                state: Some(Box::new(super::super::fresh_kart())),
                access_revision: 0,
            })
            .id();
        assert_eq!(
            context.read(&world, |read| Ok(read.numbers().as_ptr())),
            Ok(address),
        );
        world.despawn(duplicate);
        core::in_world(&mut world, || {
            core::buffer(1, 0, 0, 308, 1, Some(&[6.])).unwrap()
        });
        assert_eq!(
            context.read(&world, |read| read.slots().map(|_| ())),
            Err("Invalid native slot capacity")
        );
    }
    #[test]
    fn direct_params_reject_active_loans_without_reviving_another_owner() {
        let mut world = World::new();
        core::in_world(&mut world, core::prepare);
        let entity = world
            .query::<(Entity, &KartColumns)>()
            .single(&world)
            .unwrap()
            .0;
        let mut context = ReadContext::new(&mut world);
        let value = world.get_mut::<KartColumns>(entity).unwrap().state.take();
        assert_eq!(
            context.read(&world, |_| Ok(())),
            Err("Native observation kart phase active")
        );
        world.get_mut::<KartColumns>(entity).unwrap().state = value;
        context.read(&world, |_| Ok(())).unwrap();
    }
    #[test]
    fn direct_audio_consumes_only_original_edges_and_rejects_missing_step_before_ack() {
        let mut world = World::new();
        let (before, expected_flags) = core::in_world(&mut world, || {
            core::prepare();
            let mut values = [0.; LEN];
            values[kart_word::VELOCITY..kart_word::ANGULAR].copy_from_slice(&[3., -0., 4.]);
            for (at, value) in [
                (67, 2.),
                (70, 4.),
                (82, 6.),
                (90, 0.75),
                (92, 0.25),
                (93, 0.5),
                (226, 1.),
            ] {
                values[at] = value;
            }
            core::buffer(1, 0, 0, 0, LEN, Some(&values)).unwrap();
            let mut flags = [0.; 36];
            for at in [6, 17, 22, 23, 26, 32, 34] {
                flags[at] = 1.;
            }
            core::buffer(1, 1, 0, 0, 35, Some(&flags[..35])).unwrap();
            core::buffer(2, 0, 0, 16, 1, Some(&[-1.])).unwrap();
            (values, flags)
        });
        let mut reader = ReadContext::new(&mut world);
        for _ in 0..2 {
            assert_eq!(
                reader.read(&world, |p| Ok(p.driving_events())).unwrap(),
                (true, 0)
            );
        }
        let mut context = AudioContext::new(&mut world);
        let input = context.extract_and_acknowledge(&mut world).unwrap();
        assert_eq!(
            input,
            AudioInput {
                speed: 5.,
                collision: 0.25,
                steering: 0.5,
                state: 2.,
                dual: 4.,
                drifting: 1.,
                triangle: -1.,
                charger: 1,
                exceed: 1,
                animation: 6.,
                landing: 1,
                landing_strength: 0.75
            }
        );
        let columns = world.query::<&KartColumns>().single(&world).unwrap();
        let mut expected = before;
        expected[92..94].fill(0.);
        assert_eq!(bits(columns.values().unwrap()), bits(&expected));
        assert_eq!(columns.flags().unwrap().map(f64::from), expected_flags);
        let next = context.extract_and_acknowledge(&mut world).unwrap();
        assert_eq!((next.collision, next.steering), (0., 0.));
        assert_eq!(
            context.extract_and_acknowledge(&mut World::new()),
            Err("Foreign native audio World")
        );
        core::in_world(&mut world, || {
            core::buffer(1, 0, 0, 92, 2, Some(&[7., 8.])).unwrap()
        });
        let step = world
            .query::<(Entity, &StepColumns)>()
            .single(&world)
            .unwrap()
            .0;
        world.despawn(step);
        assert_eq!(
            context.extract_and_acknowledge(&mut world),
            Err("Native audio step owner rejected")
        );
        assert_eq!(
            world
                .query::<&KartColumns>()
                .single(&world)
                .unwrap()
                .values()
                .unwrap()[92..94],
            [7., 8.]
        );
    }
}

/// Driving presentation consumes the two authored one-shot requests together.
/// Physics motion/audio edges remain available to their original consumers.
#[derive(SystemParam)]
pub struct DrivingFxParams<'w, 's> {
    karts: Query<'w, 's, &'static mut KartColumns>,
    steps: Query<'w, 's, &'static StepColumns>,
    kart_owner: Option<Res<'w, Owner<KartColumns>>>,
    step_owner: Option<Res<'w, Owner<StepColumns>>>,
}
pub struct DrivingFxInput {
    pub body: [f64; 18],
    pub grounded: bool,
    pub triangle: i32,
    pub crash: bool,
    pub landing: bool,
}
impl DrivingFxParams<'_, '_> {
    pub fn sample(&mut self, consume: bool) -> NativeResult<DrivingFxInput> {
        let step = self
            .steps
            .get(
                self.step_owner
                    .as_deref()
                    .ok_or("Native FX step owner rejected")?
                    .entity(),
            )
            .map_err(|_| "Native FX step owner rejected")?;
        let io = step.io().ok_or("Native FX step phase active")?;
        let mut columns = self
            .karts
            .get_mut(
                self.kart_owner
                    .as_deref()
                    .ok_or("Native FX kart owner rejected")?
                    .entity(),
            )
            .map_err(|_| "Native FX kart owner rejected")?;
        let kart = columns
            .state
            .as_deref_mut()
            .ok_or("Native FX kart phase active")?;
        let out = DrivingFxInput {
            body: kart.values[observation::BODY].try_into().unwrap(),
            grounded: kart.values[kart_word::GROUNDED] != 0.,
            triangle: io[step_word::PRIMARY_WHEEL_TRIANGLE] as i32,
            crash: kart.flags[Flag::StrongLateralCollision as usize] != 0,
            landing: kart.flags[Flag::ShockWaveRequest as usize] != 0,
        };
        if consume {
            kart.acknowledge(4 | 16);
            columns.access_revision = columns.access_revision.wrapping_add(1);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod driving_tests {
    use super::*;
    #[test]
    fn driving_requests_are_acknowledged_without_consuming_motion_or_audio() {
        let mut world = World::new();
        crate::app_runtime::in_world(&mut world, crate::app_runtime::prepare);
        let entity = world
            .query::<(Entity, &KartColumns)>()
            .single(&world)
            .unwrap()
            .0;
        {
            let mut columns = world.get_mut::<KartColumns>(entity).unwrap();
            let kart = columns.state.as_deref_mut().unwrap();
            for flag in [22, 23, 25, 26, 32, 34] {
                kart.flags[flag] = 1;
            }
            kart.values[RuntimeField::CollisionAudioStrength.word()] = 9.;
            kart.values[kart_word::GROUNDED] = 1.;
        }
        let mut state = SystemState::<DrivingFxParams>::new(&mut world);
        for consume in [false, true, false] {
            let frame = state.get_mut(&mut world).sample(consume).unwrap();
            assert_eq!(
                (frame.crash, frame.landing),
                if consume || (world.get::<KartColumns>(entity).unwrap().flags().unwrap()[26] != 0)
                {
                    (true, true)
                } else {
                    (false, false)
                }
            );
            assert!(frame.grounded);
        }
        let columns = world.get::<KartColumns>(entity).unwrap();
        let flags = columns.flags().unwrap();
        assert_eq!(
            [
                flags[Flag::LandingMotionTrigger as usize],
                flags[Flag::CollisionMotionHit as usize],
                flags[Flag::SpeedSlotReorderedEdge as usize]
            ],
            [1; 3]
        );
        assert_eq!(
            [
                flags[Flag::ShockWaveRequest as usize],
                flags[Flag::StrongLateralCollision as usize],
                flags[Flag::P3553CrashEffectRequest as usize]
            ],
            [0; 3]
        );
        assert_eq!(columns.values().unwrap()[92], 9.);
    }
}
