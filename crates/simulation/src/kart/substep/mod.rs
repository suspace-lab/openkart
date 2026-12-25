//! Simulation ABI2: bounded frames and feature substeps, same kernels/queries.
//! Suspend at authored configuration/effect/listener seams; all state is owned locally.
use super::*;
use std::sync::Arc;
#[cfg(feature = "app-world")]
pub(crate) mod drift_frame;
pub(crate) mod environment;
pub(crate) mod frame_word;
#[cfg(feature = "app-world")]
pub(crate) mod native;
pub(crate) mod outer_frame;
#[cfg(any(feature = "app-world", not(feature = "bevy-ecs")))]
pub(crate) mod practice;
#[derive(Clone, Copy, Default)]
struct EventInputs {
    words: [f64; 32],
}

struct EventInput {
    id: f64,
    duration: f64,
    present: f64,
    status: f64,
}
#[cfg(feature = "app-world")]
pub(crate) struct EventContact {
    pub id: u32,
    pub duration: f64,
    pub has_effect: bool,
}

impl EventInputs {
    fn get(&self, index: usize) -> EventInput {
        let [id, duration, present, status] = self.words.as_chunks::<4>().0[index];
        EventInput {
            id,
            duration,
            present,
            status,
        }
    }

    #[cfg(feature = "app-world")]
    fn replace_prefix(
        &mut self,
        contacts: impl ExactSizeIterator<Item = EventContact>,
    ) -> crate::app_runtime::Result<()> {
        let rows = self.words.as_chunks_mut::<4>().0;
        if contacts.len() > rows.len() {
            return Err("Buffer range rejected");
        }
        for (row, contact) in rows.iter_mut().zip(contacts) {
            *row = [
                contact.id as f64,
                contact.duration,
                u8::from(contact.has_effect) as f64,
                0.,
            ];
        }
        Ok(())
    }

    fn publish_status(&mut self, index: usize, status: i32) {
        self.words.as_chunks_mut::<4>().0[index][3] = status as f64;
    }
}

const TRIANGLE_DESCRIPTOR_WORDS: usize = 4;

#[derive(Clone, Copy)]
struct RoadDescriptor {
    kind: f64,
    strength: f64,
    blocks_ground_boost: bool,
    rail: bool,
    forward_only: f64,
    valid: f64,
    target: V,
    drag: f64,
    off_course: bool,
}
impl RoadDescriptor {
    fn from_wire(row: [f64; 12]) -> Self {
        let [kind, strength, special, rail, forward_only, valid, x, y, z, drag, off_course, _] =
            row;
        Self {
            kind,
            strength,
            blocks_ground_boost: special != 0.,
            rail: rail != 0.,
            forward_only,
            valid,
            target: [x, y, z],
            drag,
            off_course: off_course != 0.,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TriangleDescriptor {
    pub surface: f64,
    pub auxiliary: V,
}

impl TriangleDescriptor {
    fn from_wire([surface, x, y, z]: [f64; TRIANGLE_DESCRIPTOR_WORDS]) -> Self {
        Self {
            surface,
            auxiliary: [x, y, z],
        }
    }

    #[cfg(test)]
    pub(crate) fn wire(self) -> [f64; TRIANGLE_DESCRIPTOR_WORDS] {
        let [x, y, z] = self.auxiliary;
        [self.surface, x, y, z]
    }
}

#[derive(Clone)]
pub struct Step {
    pub(crate) io: [f64; 64],
    frame_positions: [f64; 1503],
    frame_active: bool,
    remaining_ms: f64,
    pub(crate) triangles: Arc<Vec<f64>>,
    owned_moving_triangles: Arc<[TriangleDescriptor]>,
    pub(crate) roads: Arc<Vec<f64>>,
    configured: bool,
    busy: bool,
    obstacle_count: usize,
    primary_placement: Option<usize>,
    contacts: Vec<[f64; 8]>,
    cursor: usize,
    positive: bool,
    negative: bool,
    pub(super) dt: f64,
    last_lateral: f64,
    full: bool,
    phase: u32,
    primary: Vec<V>,
    primary_count: usize,
    primary_cursor: usize,
    primary_last: f64,
    pending_motion: V,
    pending_press: u32,
    accept_pending: bool,
    event_inputs: EventInputs,
}
#[cfg(feature = "app-world")]
impl Default for Step {
    fn default() -> Self {
        fresh_step()
    }
}
pub(crate) fn fresh_step() -> Step {
    Step {
        io: [0.0; 64],
        frame_positions: [0.0; 1503],
        frame_active: false,
        remaining_ms: 0.0,
        triangles: Arc::default(),
        owned_moving_triangles: Arc::default(),
        roads: Arc::default(),
        configured: false,
        busy: false,
        obstacle_count: 0,
        primary_placement: None,
        contacts: Vec::new(),
        cursor: 0,
        positive: false,
        negative: false,
        dt: 0.0,
        last_lateral: 0.0,
        full: false,
        phase: 0,
        primary: Vec::new(),
        primary_count: 0,
        primary_cursor: 0,
        primary_last: 0.0,
        pending_motion: [0.0; 3],
        pending_press: 0,
        accept_pending: false,
        event_inputs: EventInputs::default(),
    }
}
#[cfg(feature = "app-world")]
#[derive(bevy_ecs::prelude::Component)]
pub struct StepColumns {
    pub(crate) state: Option<Box<Step>>,
    access_revision: u64,
}
#[cfg(feature = "app-world")]
impl super::storage::Columns for StepColumns {
    type State = Step;
    fn new(value: Box<Step>) -> Self {
        Self {
            state: Some(value),
            access_revision: 0,
        }
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    fn state(&self) -> &Option<Box<Step>> {
        &self.state
    }
    fn state_mut(&mut self) -> &mut Option<Box<Step>> {
        &mut self.state
    }
    fn written(&mut self) {
        self.access_revision = self.access_revision.wrapping_add(1);
    }
}
#[cfg(feature = "app-world")]
impl StepColumns {
    pub(crate) fn triangles(&self) -> Option<&[f64]> {
        self.state.as_ref().map(|step| step.triangles.as_slice())
    }
    pub(crate) fn presentation_ray(
        &self,
        origin: V,
        direction: V,
        stationary: impl FnMut(V, V, bool) -> Result<Option<(usize, f64, V)>, i32>,
        dynamic: impl FnMut(u32, V, V, bool, bool) -> Result<Option<(usize, f64, V, V)>, i32>,
    ) -> crate::app_runtime::Result<Option<native::PresentationHit>> {
        let step = self
            .state
            .as_ref()
            .ok_or("Native display ray phase active")?;
        step.ray_with(origin, direction, false, stationary, dynamic)
            .map(|hit| {
                hit.map(|h| native::PresentationHit {
                    point: h.point,
                    normal: h.normal,
                    velocity: h.motion,
                    obstacle: h.id < 0,
                })
            })
            .map_err(|_| "Native display ray rejected")
    }
    pub(crate) fn placement_sound_index(&self) -> Option<usize> {
        let step = self.state.as_ref()?;
        Some(
            step.static_descriptor_count()
                + step.owned_moving_triangles.len()
                + step.primary_placement?,
        )
    }

    pub fn io(&self) -> Option<&[f64; 64]> {
        self.state.as_ref().map(|value| &value.io)
    }
    pub fn access_revision(&self) -> u64 {
        self.access_revision
    }
    pub fn phase_active(&self) -> bool {
        self.state.is_none()
    }
}
#[cfg(feature = "app-world")]
pub(crate) static STEP: super::storage::Primary<StepColumns> = super::storage::Primary::new();
#[cfg(not(feature = "app-world"))]
thread_local! {static STEP:OwnerCell<Step>=OwnerCell::new(fresh_step());}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn simulation_abi_version() -> u32 {
    super::super::prepare_ecs_domains();
    2
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn simulation_configure(triangles: u32, roads: u32, obstacles: u32) -> i32 {
    STEP.with(|s| s.borrow_mut().configure(triangles, roads, obstacles))
}

impl Step {
    #[cfg(feature = "app-world")]
    pub(crate) fn configure_vehicle_fork(&mut self, actor: u32) -> crate::app_runtime::Result<()> {
        if !self.configured || self.busy || self.frame_active || self.accept_pending {
            return Err("Native vehicle fork requires a completed frame");
        }
        self.io[step_word::ROUTE_ACTOR] = actor as f64;
        Ok(())
    }

    pub(crate) fn configure(&mut self, triangles: u32, roads: u32, obstacles: u32) -> i32 {
        if self.configured
            || triangles == 0
            || triangles > 100000
            || roads == 0
            || roads > 100001
            || obstacles > 131072
        {
            return -1;
        }
        self.triangles = Arc::new(vec![0.; triangles as usize * 4]);
        self.roads = Arc::new(vec![0.; roads as usize * 12]);
        self.contacts = vec![[0.; 8]; obstacles as usize];
        self.primary = vec![[0.; 3]; triangles as usize];
        self.configured = true;
        0
    }
}
#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn simulation_ptr(kind: u32) -> usize {
    STEP.with(|s| {
        let s = s.borrow();
        match kind {
            0 => s.io.as_ptr() as usize,
            1 => s.triangles.as_ptr() as usize,
            2 => s.roads.as_ptr() as usize,
            3 => s.frame_positions.as_ptr() as usize,
            4 => s.event_inputs.words.as_ptr() as usize,
            _ => 0,
        }
    })
}
#[derive(Clone, Copy)]
struct Hit {
    obstacle_triangle: Option<usize>,
    id: i32,
    point: V,
    normal: V,
    motion: V,
}
impl Step {
    fn ray_in(
        &self,
        environment: &mut impl environment::StepEnvironment,
        o: V,
        d: V,
        w: bool,
    ) -> Result<Option<Hit>, i32> {
        let stationary = environment.static_ray(o, d, w)?;
        self.select_ray(o, d, w, stationary, |h, o, d, w, l| {
            environment.dynamic_ray(h, o, d, w, l)
        })
    }

    #[cfg(feature = "app-world")]
    #[cfg(any(test, feature = "test-fixtures"))]
    fn ray(&self, origin: V, direction: V, walls: bool) -> Result<Option<Hit>, i32> {
        self.ray_with(
            origin,
            direction,
            walls,
            super::super::simulation_ray,
            super::super::dynamic::simulation_ray,
        )
    }
    #[cfg(feature = "app-world")]
    fn ray_with(
        &self,
        origin: V,
        direction: V,
        walls: bool,
        mut static_ray: impl FnMut(V, V, bool) -> Result<Option<(usize, f64, V)>, i32>,
        dynamic_ray: impl FnMut(u32, V, V, bool, bool) -> Result<Option<(usize, f64, V, V)>, i32>,
    ) -> Result<Option<Hit>, i32> {
        self.select_ray(
            origin,
            direction,
            walls,
            static_ray(origin, direction, walls)?,
            dynamic_ray,
        )
    }

    #[inline]
    fn select_ray(
        &self,
        origin: V,
        direction: V,
        walls: bool,
        stationary: Option<(usize, f64, V)>,
        mut dynamic_ray: impl FnMut(u32, V, V, bool, bool) -> Result<Option<(usize, f64, V, V)>, i32>,
    ) -> Result<Option<Hit>, i32> {
        let moving = if self.io[step_word::MOVING_ROAD] >= 0.0 {
            dynamic_ray(
                self.io[step_word::MOVING_ROAD] as u32,
                origin,
                direction,
                walls,
                true,
            )?
        } else {
            None
        };
        let mut selected =
            stationary.map(|(id, fraction, normal)| (fraction, id as i32, normal, [0.0; 3]));
        if let Some((id, fraction, normal, motion)) = moving {
            if selected.is_none() || fraction <= selected.unwrap().0 {
                selected = Some((
                    fraction,
                    self.io[step_word::STATIC_TRIANGLE_COUNT] as i32 + id as i32,
                    normal,
                    motion,
                ));
            }
        }
        let mut obstacle_triangle = None;
        if self.io[step_word::OBSTACLE_SNAPSHOT] >= 0.0 {
            if let Some((triangle, fraction, normal, motion)) = dynamic_ray(
                self.io[step_word::OBSTACLE_SNAPSHOT] as u32,
                origin,
                direction,
                walls,
                false,
            )? {
                if selected.is_none() || fraction < selected.unwrap().0 {
                    obstacle_triangle = Some(triangle);
                    selected = Some((fraction, -1, normal, motion));
                }
            }
        }
        Ok(selected.map(|(fraction, id, normal, motion)| Hit {
            obstacle_triangle,
            id,
            normal,
            motion,
            point: add(origin, scale(direction, fraction)),
        }))
    }
    #[inline]
    fn triangle_descriptor(&self, id: usize) -> TriangleDescriptor {
        let static_rows = self.triangles.as_chunks::<TRIANGLE_DESCRIPTOR_WORDS>().0;
        if let Some(words) = static_rows.get(id) {
            TriangleDescriptor::from_wire(*words)
        } else {
            self.owned_moving_triangles[id - static_rows.len()]
        }
    }

    fn static_descriptor_count(&self) -> usize {
        self.triangles.len() / TRIANGLE_DESCRIPTOR_WORDS
    }

    #[cfg(any(feature = "app-world", not(feature = "bevy-ecs")))]
    pub(crate) fn install_owned_collision(
        &mut self,
        moving_triangles: Arc<[TriangleDescriptor]>,
        obstacles: usize,
    ) {
        let triangle_count = self.static_descriptor_count() + moving_triangles.len();
        self.primary.resize(triangle_count, [0.; 3]);
        self.contacts.resize(obstacles, [0.; 8]);
        self.owned_moving_triangles = moving_triangles;
        self.primary_cursor = 0;
        self.primary_count = 0;
        self.obstacle_count = 0;
        for word in [
            step_word::PRIMARY_WHEEL_TRIANGLE,
            step_word::RAIL_WHEEL_TRIANGLE,
        ] {
            if self.io[word] >= triangle_count as f64 {
                self.io[word] = -1.;
            }
        }
    }

    #[inline]
    fn road_id(&self, id: i32) -> usize {
        if id < 0 {
            0
        } else {
            self.triangle_descriptor(id as usize).surface as usize
        }
    }
    #[inline]
    fn road(&self, id: usize) -> RoadDescriptor {
        RoadDescriptor::from_wire(self.roads.as_chunks::<12>().0[id])
    }
    #[inline]
    fn aux(&self, id: i32) -> V {
        if id < 0 {
            [0.0, 1.0, 0.0]
        } else {
            self.triangle_descriptor(id as usize).auxiliary
        }
    }
    fn sample_in(
        &self,
        environment: &mut impl environment::StepEnvironment,
        k: &Kart,
        look: f64,
        refresh: bool,
    ) -> Result<crate::track::SampledFrame, i32> {
        if self.io[step_word::ROUTE_ACTOR] < 0.0 {
            return Err(-50);
        }
        let actor = self.io[step_word::ROUTE_ACTOR] as u32;
        if refresh {
            environment.route_query(
                4,
                actor,
                &[
                    0.0,
                    k.values[kart_word::POSITION],
                    k.values[kart_word::POSITION_Y],
                    k.values[kart_word::POSITION_Z],
                ],
            )?;
        }
        environment
            .route_query(1, actor, &[look, 0.0])
            .map(crate::track::SampledFrame::from_query_reply)
    }
    fn produce_frame_in(
        &mut self,
        environment: &mut impl environment::StepEnvironment,
        k: &mut Kart,
        dt: f64,
    ) -> Result<bool, i32> {
        let sample = self.sample_in(environment, k, 1.0, true)?;
        self.io[step_word::ROUTE_SAMPLE_REQUESTED] = 1.0;
        if !sample.found {
            return Err(-51);
        }
        put(&mut k.values, kart_word::RAIL_POINT, sample.position);
        if !environment.route_rail(sample.section) {
            k.request_mode(true, 6.0);
            return Ok(false);
        }
        put(&mut k.values, kart_word::CONTACT_MOTION, sample.forward);
        put(&mut k.values, kart_word::CONTACT_AUX, sample.up);
        let ok = k.rail_frame(dt);
        if ok {
            self.io[step_word::RAIL_FRAME_PRODUCED] = 1.0;
            self.io[step_word::RAIL_FRAME_ACCEPTED] = 1.0;
        }
        Ok(ok)
    }
    fn capture_in(
        &mut self,
        environment: &mut impl environment::StepEnvironment,
        k: &mut Kart,
        dt: f64,
    ) -> Result<bool, i32> {
        if k.n(RuntimeField::MotionMode) != 1.0 {
            return Ok(false);
        }
        let id = if k.values[GROUNDED] != 0.0 {
            if self.io[step_word::RAIL_WHEEL_TRIANGLE] >= 0.0 {
                self.road_id(self.io[step_word::RAIL_WHEEL_TRIANGLE] as i32)
            } else {
                self.road_id(self.io[step_word::PRIMARY_WHEEL_TRIANGLE] as i32)
            }
        } else {
            let offset = scale(v(&k.values, UP), 0.5);
            self.ray_in(
                environment,
                add(v(&k.values, kart_word::POSITION), offset),
                scale(offset, f(-2.0)),
                true,
            )?
            .map_or(0, |h| self.road_id(h.id))
        };
        if !k.capture_rail_timer(dt, self.road(id).rail) {
            return Ok(false);
        }
        if self.io[step_word::RAIL_CONFIGURED] == 0.0 {
            return Err(-55);
        }
        let sample = self.sample_in(environment, k, 0.0, false)?;
        if sample.found
            && length(sub(v(&k.values, kart_word::POSITION), sample.position))
                < self.io[step_word::RAIL_CAPTURE_DISTANCE]
            && sample.position[1] < f(k.values[kart_word::POSITION_Y] + f(1.0))
            && self.produce_frame_in(environment, k, 0.0)?
        {
            self.io[step_word::RAIL_SURFACE] = id as f64;
            self.accept_pending = true;
            return Ok(true);
        }
        Ok(false)
    }
    fn return_standard_in(
        &mut self,
        environment: &mut impl environment::StepEnvironment,
        k: &mut Kart,
        dt: f64,
    ) -> Result<(), i32> {
        if k.n(RuntimeField::MotionMode) != 5.0 && k.n(RuntimeField::MotionMode) != 6.0 {
            return Ok(());
        }
        let id = if k.values[GROUNDED] != 0.0 {
            self.road_id(self.io[step_word::PRIMARY_WHEEL_TRIANGLE] as i32)
        } else {
            let offset = scale(v(&k.values, UP), 0.5);
            self.ray_in(
                environment,
                add(v(&k.values, kart_word::POSITION), offset),
                scale(offset, f(-2.0)),
                false,
            )?
            .map_or(0, |h| self.road_id(h.id))
        };
        if id == 0 || self.road(id).rail {
            return Ok(());
        }
        k.set(
            RuntimeField::RailReturnTimer,
            f(k.n(RuntimeField::RailReturnTimer) - dt),
        );
        if k.n(RuntimeField::RailReturnTimer) < 0.0 {
            if k.n(RuntimeField::MotionMode) == 5.0 {
                if self.io[step_word::ROUTE_ACTOR] < 0.0 {
                    return Err(-50);
                }
                let q = environment.route_query(
                    3,
                    self.io[step_word::ROUTE_ACTOR] as u32,
                    &[
                        0.0,
                        k.values[kart_word::POSITION],
                        k.values[kart_word::POSITION_Y],
                        k.values[kart_word::POSITION_Z],
                    ],
                )?;
                self.io[step_word::ROUTE_SAMPLE_REQUESTED] = 1.0;
                if q[22] != 0.0 {
                    k.flags[Flag::RailResetRequest as usize] = 1;
                }
            }
            k.set(RuntimeField::MotionMode, 0.0);
        }
        Ok(())
    }
    fn special_contacts_in(
        &mut self,
        environment: &mut impl environment::StepEnvironment,
        k: &mut Kart,
    ) -> Result<(), i32> {
        // MR and HW test the same ray. A miss only resets gravity and the
        // contact flag, so the second policy can reuse the first surface.
        k.special_probe();
        let hit = self.ray_in(
            environment,
            v(&k.values, kart_word::NORMAL),
            v(&k.values, kart_word::CONTACT_MOTION),
            true,
        )?;
        let surface = hit.map_or_else(
            || self.io[step_word::PREVIOUS_ROAD_SURFACE] as usize,
            |hit| self.road_id(hit.id),
        );
        let kind = self.road(surface).kind;
        let hw_disabled = k.values[kart_word::CLASSIC_PHYSICS] != 0.
            || k.values[kart_word::HW_CONTACT_DISABLED] != 0.;
        if hw_disabled {
            k.flags[Flag::HwContact as usize] = 0;
        }
        let hw = kind != 3.;
        if hw {
            k.special_miss(false);
            if hw_disabled {
                return Ok(());
            }
            if kind != 4. {
                k.special_miss(true);
                return Ok(());
            }
        }
        let count = k.special_begin(hw, if hw { f(-10.0) } else { f(-2.0) }) as usize;
        for i in 0..count {
            let hit = self.ray_in(
                environment,
                v(&k.special_queries, i * 6),
                v(&k.special_queries, i * 6 + 3),
                true,
            )?;
            k.special_hits[i * 4] = if hit.is_some() { 1.0 } else { 0.0 };
            if let Some(hit) = hit {
                put(&mut k.special_hits, i * 4 + 1, hit.normal);
            }
        }
        k.special_finish(hw);
        Ok(())
    }
    pub(crate) fn begin_in(
        &mut self,
        environment: &mut impl environment::StepEnvironment,
        k: &mut Kart,
        dt: f64,
    ) -> Result<(), i32> {
        if !self.configured
            || self.busy
            || !(dt > 0.0 && dt <= f(0.0020000000949949026))
            || !(0.0..=6.0).contains(&k.n(RuntimeField::MotionMode))
            || ![1.0, 2.0, 3.0].contains(&k.values[kart_word::SPEED_SLOT_COUNT])
        {
            return Err(-30);
        }
        self.dt = dt;
        self.full = k.n(RuntimeField::MotionMode) == 2.0 || k.n(RuntimeField::MotionMode) == 3.0;
        self.io[step_word::SUBSTEP_COUNT] += 1.0;
        self.io[step_word::PRIMARY_RESPONSE_HIT..step_word::COLLISION_RESULTS_END].fill(0.0);
        self.positive = false;
        self.negative = false;
        self.last_lateral = 0.0;
        self.primary_last = 0.0;
        k.state_timer((dt * 1000.0).round());
        k.drift_timers(dt);
        if self.io[step_word::SEAMLESS_BOOST_REQUEST] != 0.0
            && k.normal_booster_with_charger(false) != 0
        {
            self.io[step_word::SEAMLESS_BOOST_REQUEST] = 0.0;
            self.io[step_word::SEAMLESS_BOOST_STARTED] = 1.0;
        }
        self.special_contacts_in(environment, k)?;
        k.rebuild();
        k.values[kart_word::PREVIOUS_CONTACT] = if k.flag(Flag::ContactWorking) {
            1.0
        } else {
            0.0
        };
        self.primary_placement = None;
        self.io[step_word::PRIMARY_WHEEL_TRIANGLE] = -1.0;
        self.io[step_word::RAIL_WHEEL_TRIANGLE] = -1.0;
        self.io[step_word::OBSTACLE_WHEEL_HIT] = 0.0;
        self.io[step_word::WHEEL_AUXILIARY..step_word::SEAMLESS_BOOST_STARTED]
            .copy_from_slice(&[0.0, 1.0, 0.0]);
        let queries = super::super::wheel_queries(
            v(&k.values, kart_word::POSITION),
            v(&k.values, RIGHT),
            v(&k.values, FORWARD),
            v(&k.values, UP),
            k.values[kart_word::HALF_WIDTH],
            k.values[kart_word::HALF_LENGTH],
            self.io[step_word::WHEEL_POSITION],
        );
        let special = k.flag(Flag::MrContact) || k.flag(Flag::HwContact);
        let walls = if special { !self.full } else { self.full };
        let stationary_only =
            self.io[step_word::MOVING_ROAD] < 0. && self.io[step_word::OBSTACLE_SNAPSHOT] < 0.;
        let mut primary_surface = 0;
        for (wheel, (origin, direction)) in queries.into_iter().enumerate() {
            let hit = if stationary_only {
                environment
                    .static_ray(origin, direction, walls)?
                    .map(|(id, fraction, normal)| Hit {
                        obstacle_triangle: None,
                        id: id as i32,
                        point: add(origin, scale(direction, fraction)),
                        normal,
                        motion: [0.; 3],
                    })
            } else {
                self.ray_in(environment, origin, direction, walls)?
            };
            publish_wheel_query(
                &mut k.values,
                wheel,
                hit.map(|hit| WheelQuery {
                    point: hit.point,
                    normal: hit.normal,
                    motion: hit.motion,
                }),
            );
            if let Some(hit) = hit {
                self.io[step_word::OBSTACLE_WHEEL_HIT] = if hit.id < 0 { 1.0 } else { 0.0 };
                let surface = self.road_id(hit.id);
                let road = self.road(surface);
                if road.off_course {
                    self.io[step_word::OFF_COURSE_CONTACT] = 1.0;
                }
                if self.io[step_word::RAIL_WHEEL_TRIANGLE] < 0.0 && road.rail {
                    self.io[step_word::RAIL_WHEEL_TRIANGLE] = hit.id as f64;
                }
                if primary_surface == 0 {
                    primary_surface = surface;
                    self.io[step_word::PRIMARY_WHEEL_TRIANGLE] = hit.id as f64;
                    self.primary_placement = hit.obstacle_triangle.and_then(|triangle| {
                        environment
                            .placement(self.io[step_word::OBSTACLE_SNAPSHOT] as u32, triangle)
                    });
                    let aux = self.aux(hit.id);
                    self.io[step_word::WHEEL_AUXILIARY..step_word::SEAMLESS_BOOST_STARTED]
                        .copy_from_slice(&aux);
                }
            }
        }
        k.wheels(self.io[step_word::PRESS_MODE] == 1.0);
        if k.n(RuntimeField::MotionMode) == 0.0 && self.io[step_word::RAIL_WHEEL_TRIANGLE] >= 0.0 {
            k.enter_rail();
        }
        if self.road(primary_surface).kind == 1.0 {
            k.flags[Flag::RailResetRequest as usize] = 1;
        }
        self.busy = true;
        self.phase = 1;
        Ok(())
    }
    pub(crate) fn resume_in(
        &mut self,
        environment: &mut impl environment::StepEnvironment,
        k: &mut Kart,
    ) -> Result<i32, i32> {
        if !self.busy {
            return Err(-31);
        }
        if self.accept_pending {
            k.rail_accepted();
            self.accept_pending = false;
        }
        loop {
            match self.phase {
                1 => {
                    if self.full {
                        if self.produce_frame_in(environment, k, self.dt)? {
                            if self.io[step_word::RAIL_CONFIG_APPLIED] == 0.0 {
                                return Err(-52);
                            }
                            k.rail_force(self.dt);
                        } else if self.io[step_word::RAIL_FRAME_ACCEPTED] == 0.0 {
                            return Err(-53);
                        }
                    }
                    self.phase = 2;
                }
                2 => {
                    let road =
                        self.road(self.road_id(self.io[step_word::PRIMARY_WHEEL_TRIANGLE] as i32));
                    let grounded = k.values[GROUNDED] != 0.0
                        || k.flag(Flag::MrContact)
                        || k.flag(Flag::HwContact);
                    k.values[kart_word::SLIP_MODE_DRAG] = if road.kind == 9.0 {
                        2.0
                    } else if road.kind == 10.0 {
                        1.0
                    } else {
                        0.0
                    };
                    k.values[kart_word::ADDED_ACCELERATION] = if k.mode[mode_word::POLICY_ENABLED]
                        != 0.
                        && k.mode[mode_word::MODE_CONTACT_POLICY] != 0.
                    {
                        k.mode[mode_word::MODE_FORCE_CONTACT]
                    } else {
                        0.
                    };
                    k.values[kart_word::SURFACE_KIND] = 0.0;
                    if grounded {
                        if !self.full {
                            k.ground_forces(self.dt);
                        }
                        let kind = match road.kind as u32 {
                            5 => 1,
                            6 => 2,
                            2 => 3,
                            7 => 4,
                            8 => 5,
                            _ => 0,
                        };
                        k.values[kart_word::NORMAL_Y] = road.strength;
                        k.values[kart_word::NORMAL_Z] = road.forward_only;
                        k.values[kart_word::CONTACT_AUX] = road.valid;
                        let target = if kind == 1 || kind == 2 || kind == 5 {
                            road.target
                        } else {
                            v(&self.io, step_word::WHEEL_AUXILIARY)
                        };
                        put(&mut k.values, kart_word::CONTACT_MOTION, target);
                        k.road_consumers(self.dt, kind);
                        if road.kind == 11.0 {
                            k.booster_charge();
                        }
                    } else if !self.full {
                        k.air();
                        k.flags[Flag::ActiveDrift as usize] = 0;
                        k.flags[Flag::OneSubstepDrift as usize] = 0;
                        k.flags[Flag::TriggerPhase as usize] = 0;
                        k.set(RuntimeField::SteeringEnvelope, 0.0);
                    }
                    k.tachometer_inc(self.full);
                    let accepted = k.values[GROUNDED] != 0.0
                        && k.n(RuntimeField::MotionMode) == 0.0
                        && !k.flag(Flag::RaceMotionLocked)
                        && !k.flag(Flag::FullPhysicsBypass)
                        && !k.flag(Flag::PressProtected1C0)
                        && k.n(RuntimeField::PressState) == 0.0
                        && self.io[step_word::PRESS_MODE] == 0.0
                        && !k.flag(Flag::MrContact)
                        && !k.flag(Flag::HwContact)
                        && self.io[step_word::RAIL_WHEEL_TRIANGLE] < 0.0
                        && road.kind == 0.0
                        && !road.blocks_ground_boost
                        && !road.rail;
                    if self.io[step_word::GROUND_BOOST_REQUEST] != 0.0 {
                        self.io[step_word::GROUND_BOOST_REQUEST] = 0.0;
                        self.io[step_word::GROUND_BOOST_RESULT_READY] = 1.0;
                        self.io[step_word::GROUND_BOOST_ACCEPTED] =
                            if accepted { 1.0 } else { 0.0 };
                        if accepted {
                            self.io[step_word::GROUND_BOOST_ACTIVE] = 1.0;
                            self.io[step_word::GROUND_BOOST_STRENGTH] =
                                self.io[step_word::REQUESTED_GROUND_BOOST_STRENGTH];
                            self.io[step_word::GROUND_BOOST_MS] =
                                self.io[step_word::REQUESTED_GROUND_BOOST_MS];
                        }
                    }
                    if !accepted {
                        self.io[step_word::GROUND_BOOST_ACTIVE] = 0.0;
                    }
                    if self.io[step_word::GROUND_BOOST_ACTIVE] != 0.0 {
                        k.boost_surface(
                            self.io[step_word::GROUND_BOOST_STRENGTH],
                            v(&k.values, FORWARD),
                        );
                        self.io[step_word::GROUND_BOOST_MS] =
                            max(0.0, self.io[step_word::GROUND_BOOST_MS] - self.dt * 1000.0);
                        if self.io[step_word::GROUND_BOOST_MS] == 0.0 {
                            self.io[step_word::GROUND_BOOST_ACTIVE] = 0.0;
                        }
                    }
                    k.values[kart_word::SURFACE_DRAG] = road.drag;
                    k.drag(self.full);
                    self.phase = 3;
                }
                3 => {
                    self.phase = 4;
                    if !self.full {
                        if self.capture_in(environment, k, self.dt)? {
                            return Ok(10);
                        }
                        self.return_standard_in(environment, k, self.dt)?;
                    }
                }
                4 => {
                    k.velocity(self.dt);
                    k.instant_gauge(self.dt);
                    k.drift_gauge(self.dt, self.full);
                    k.speed_gauge(self.dt, self.full);
                    k.drift_infinite_update(self.dt);
                    k.refill(self.dt, uint(k.n(RuntimeField::CurrentUpdateMs)));
                    if self.full {
                        k.full3d(self.dt);
                        k.end_substep(self.dt, true);
                        self.busy = false;
                        return Ok(0);
                    }
                    k.values[kart_word::CONTACT_MOTION] = self.io[step_word::COLLISION_SCALE_X];
                    k.values[kart_word::CONTACT_MOTION_Y] = self.io[step_word::COLLISION_SCALE_Y];
                    k.collision_box(self.io[step_word::COLLISION_HEIGHT], 1);
                    let box_values: [f64; 15] = k.values
                        [kart_word::COLLISION_BOX..kart_word::COLLISION_BOX_END]
                        .try_into()
                        .unwrap();
                    self.primary_count = if self.io[step_word::MOVING_ROAD] >= 0.0 {
                        environment.dynamic_normals(
                            self.io[step_word::MOVING_ROAD] as u32,
                            &box_values,
                            &mut self.primary,
                        )?
                    } else {
                        0
                    };
                    self.primary_count += environment
                        .static_normals(&box_values, &mut self.primary[self.primary_count..])?;
                    self.primary_cursor = 0;
                    self.phase = 5;
                }
                5 => {
                    if self.primary_cursor < self.primary_count {
                        let normal = self.primary[self.primary_cursor];
                        self.primary_cursor += 1;
                        put(&mut k.values, kart_word::NORMAL, normal);
                        let kind = k.collision();
                        if kind != 0 {
                            self.io[step_word::PRIMARY_RESPONSE_HIT] = 1.0;
                            if kind == 2 {
                                self.io[step_word::PRIMARY_LOW_HIT] = 1.0;
                                self.primary_last = k.values[kart_word::CONTACT_NORMAL_SPEED];
                            } else if self.capture_in(environment, k, 0.0)? {
                                return Ok(10);
                            }
                        }
                    } else {
                        self.phase = 6;
                    }
                }
                6 => {
                    if self.primary_last > f(10.0) {
                        k.flags[Flag::P3553CrashEffectRequest as usize] = 1;
                    }
                    k.reset_timer(
                        RuntimeField::AutomaticResetLowCollisionTime,
                        self.io[step_word::PRIMARY_RESPONSE_HIT] == 0.0
                            || self.io[step_word::PRIMARY_LOW_HIT] == 0.0,
                        self.dt,
                        1.0,
                    );
                    k.reset_timer(
                        RuntimeField::AutomaticResetHighCollisionTime,
                        self.io[step_word::PRIMARY_RESPONSE_HIT] == 0.0
                            || self.io[step_word::PRIMARY_LOW_HIT] != 0.0,
                        self.dt,
                        1.0,
                    );
                    self.obstacle_count = 0;
                    self.cursor = 0;
                    if !k.flag(Flag::ObstacleSuppressionLatch)
                        && self.io[step_word::OBSTACLE_SNAPSHOT] >= 0.0
                    {
                        k.values[kart_word::CONTACT_MOTION] = self.io[step_word::COLLISION_SCALE_X];
                        k.values[kart_word::CONTACT_MOTION_Y] =
                            self.io[step_word::COLLISION_SCALE_Y];
                        k.collision_box(self.io[step_word::COLLISION_HEIGHT], 2);
                        self.obstacle_count = environment.contact_records(
                            self.io[step_word::OBSTACLE_SNAPSHOT] as u32,
                            &k.values[kart_word::COLLISION_BOX..kart_word::COLLISION_BOX_END],
                            &mut self.contacts,
                        )?;
                    }
                    self.phase = 7;
                }
                7 => {
                    if self.cursor == self.obstacle_count {
                        self.phase = 9;
                        continue;
                    }
                    let [nx, ny, nz, vx, vy, vz, velocity_factor, press] =
                        self.contacts[self.cursor];
                    self.cursor += 1;
                    let normal = [nx, ny, nz];
                    let motion = [vx, vy, vz];
                    put(&mut k.values, kart_word::NORMAL, normal);
                    put(&mut k.values, kart_word::CONTACT_MOTION, motion);
                    k.values[kart_word::CONTACT_AUX] = velocity_factor;
                    let kind = k.obstacle();
                    if kind != 0 {
                        self.io[step_word::OBSTACLE_RESPONSE_HIT] = 1.0;
                        if kind == 2 {
                            self.io[step_word::OBSTACLE_LOW_HIT] = 1.0;
                            self.last_lateral = k.values[kart_word::CONTACT_NORMAL_SPEED];
                        }
                    }
                    self.pending_motion = scale(motion, f(velocity_factor));
                    self.pending_press = press as u32;
                    self.phase = 8;
                    if kind == 1 && self.capture_in(environment, k, 0.0)? {
                        return Ok(10);
                    }
                }
                8 => {
                    self.phase = 7;
                    let motion = self.pending_motion;
                    let mut command = 0;
                    if self.pending_press == 1 {
                        command = 1;
                    }
                    if self.pending_press == 2 {
                        if motion[2] > 0.0 && motion[0] == 0.0 && motion[1] == 0.0
                            || motion[0] < 0.0 && motion[2] == 0.0 && motion[1] == 0.0
                        {
                            self.positive = true;
                        }
                        if motion[2] < 0.0 && motion[0] == 0.0 && motion[1] == 0.0
                            || motion[0] > 0.0 && motion[2] == 0.0 && motion[1] == 0.0
                        {
                            self.negative = true;
                        }
                        if motion[1] < -50.0 && motion[0] < f(0.01) && motion[2] == 0.0 {
                            if self.io[step_word::PRESS_MODE] == 0.0 {
                                command = 2;
                            }
                        } else if (motion[0].abs() > 0.0 || motion[2].abs() > 0.0)
                            && self.positive
                            && self.negative
                            && self.io[step_word::PRESS_MODE] == 0.0
                        {
                            command = 3;
                        }
                    }
                    if command != 0 {
                        return Ok(command);
                    }
                }
                9 => {
                    if self.last_lateral > f(10.0) {
                        k.flags[Flag::P3553CrashEffectRequest as usize] = 1;
                    }
                    k.reset_timer(
                        RuntimeField::AutomaticResetObstacleTime,
                        self.io[step_word::OBSTACLE_RESPONSE_HIT] == 0.0,
                        self.dt,
                        f(0.4),
                    );
                    self.phase = 10;
                    if self.io[step_word::EVENT_COUNT] > 0.0 {
                        k.values[kart_word::CONTACT_MOTION] = self.io[step_word::COLLISION_SCALE_X];
                        k.values[kart_word::CONTACT_MOTION_Y] =
                            self.io[step_word::COLLISION_SCALE_Y];
                        k.collision_box(self.io[step_word::COLLISION_HEIGHT], 2);
                        let mut hit = false;
                        for i in 0..self.io[step_word::EVENT_COUNT] as usize {
                            let input = self.event_inputs.get(i);
                            let result = environment.event(
                                input.id as u32,
                                &k.values[kart_word::COLLISION_BOX..kart_word::COLLISION_BOX_END],
                                uint(k.n(RuntimeField::CurrentUpdateMs)) as f64,
                                input.duration,
                                input.present,
                            );
                            if result < 0 {
                                return Err(result);
                            }
                            self.event_inputs.publish_status(i, result);
                            hit |= result != 0;
                        }
                        if hit {
                            return Ok(20);
                        }
                    }
                }
                10 => {
                    let mask = k.recovery_queries();
                    let mut hits = 0;
                    for i in 0..4 {
                        if mask & (1 << i) != 0
                            && self
                                .ray_in(
                                    environment,
                                    v(&k.special_queries, i * 6),
                                    v(&k.special_queries, i * 6 + 3),
                                    false,
                                )?
                                .is_some()
                        {
                            hits += 1;
                        }
                    }
                    if mask != 0 {
                        k.recovery_finish(hits);
                    }
                    k.slip_alignment(
                        self.road(self.road_id(self.io[step_word::PRIMARY_WHEEL_TRIANGLE] as i32))
                            .kind
                            == 9.0,
                    );
                    k.orientation(
                        self.dt,
                        (if k.flag(Flag::FreeOrientationLatch)
                            || k.n(RuntimeField::MotionMode) == 4.0
                            || k.n(RuntimeField::MotionMode) == 6.0
                        {
                            1
                        } else {
                            0
                        }) | (if self.io[step_word::PRESS_MODE] == 1.0 {
                            2
                        } else {
                            0
                        }),
                    );
                    if k.flag(Flag::CollisionMotionHit)
                        || self.io[step_word::OBSTACLE_RESPONSE_HIT] != 0.0
                    {
                        k.begin_wall();
                        k.begin_instant_wall(uint(k.n(RuntimeField::CurrentUpdateMs)));
                    }
                    k.end_substep(self.dt, false);
                    self.busy = false;
                    return Ok(0);
                }
                _ => return Err(-54),
            }
        }
    }
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn simulation_step(delta: f64, resume: u32) -> i32 {
    STEP.with(|step| {
        KART.with(|kart| {
            step.borrow_mut().step_in(
                &mut environment::LegacyEnvironment,
                &mut kart.borrow_mut(),
                delta,
                resume,
            )
        })
    })
}

#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn simulation_cancel() {
    STEP.with(|step| step.borrow_mut().cancel());
}

#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn simulation_dispose() {
    STEP.with(|step| step.borrow_mut().dispose());
}

impl Step {
    pub(crate) fn step_in(
        &mut self,
        environment: &mut impl environment::StepEnvironment,
        kart: &mut Kart,
        delta: f64,
        resume: u32,
    ) -> i32 {
        let result = if resume == 0 {
            self.begin_in(environment, kart, delta)
                .and_then(|_| self.resume_in(environment, kart))
        } else {
            self.resume_in(environment, kart)
        };
        match result {
            Ok(code) => code,
            Err(code) => {
                self.busy = false;
                code
            }
        }
    }

    pub(crate) fn cancel(&mut self) {
        self.busy = false;
        self.accept_pending = false;
        self.frame_active = false;
    }

    pub(crate) fn dispose(&mut self) {
        self.cancel();
        self.configured = false;
        self.triangles = Arc::new(Vec::new());
        self.owned_moving_triangles = Arc::default();
        self.roads = Arc::new(Vec::new());
        self.contacts = Vec::new();
        self.primary = Vec::new();
    }
}

#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn simulation_frame(milliseconds: f64, resume: u32) -> i32 {
    STEP.with(|cell| {
        let mut s = cell.borrow_mut();
        KART.with(|cell| {
            let mut k = cell.borrow_mut();
            s.frame_in(
                &mut environment::LegacyEnvironment,
                &mut k,
                milliseconds,
                resume,
            )
        })
    })
}

impl Step {
    pub(crate) fn frame_in(
        &mut self,
        environment: &mut impl environment::StepEnvironment,
        k: &mut Kart,
        milliseconds: f64,
        resume: u32,
    ) -> i32 {
        let s = self;
        if resume == 0 {
            if s.frame_active
                || s.busy
                || !milliseconds.is_finite()
                || milliseconds < 0.0
                || milliseconds > 1000.0
                || milliseconds.fract() != 0.0
            {
                return -40;
            }
            s.frame_active = true;
            s.remaining_ms = milliseconds;
            s.io[step_word::SAVED_POSITION_COUNT] = 0.0;
            s.io[step_word::OFF_COURSE_CONTACT] = 0.0;
            s.frame_positions[..3].copy_from_slice(&k.values[..kart_word::VELOCITY]);
        } else if !s.frame_active {
            return -41;
        }
        let result = (|| loop {
            if !s.busy {
                if s.remaining_ms == 0.0 {
                    s.frame_active = false;
                    return Ok(0);
                }
                let slice = s.remaining_ms.min(2.0);
                s.begin_in(environment, k, f(f(slice) * f(0.001)))?;
            }
            let status = s.resume_in(environment, k)?;
            if status != 0 {
                return Ok(status);
            }
            s.io[step_word::SAVED_POSITION_COUNT] += 1.0;
            let offset = s.io[step_word::SAVED_POSITION_COUNT] as usize * 3;
            s.frame_positions[offset..offset + 3].copy_from_slice(&k.values[..kart_word::VELOCITY]);
            s.io[step_word::MAX_RESPONSE_MAGNITUDE] = max(
                s.io[step_word::MAX_RESPONSE_MAGNITUDE],
                k.n(RuntimeField::CollisionResponseMagnitudeB6C),
            );
            s.remaining_ms -= s.remaining_ms.min(2.0);
        })();
        match result {
            Ok(code) => code,
            Err(code) => {
                s.busy = false;
                s.frame_active = false;
                code
            }
        }
    }
}

#[cfg(feature = "bevy-ecs")]
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(super) fn prepare_ecs() {
    STEP.with(|s| {
        drop(s.borrow());
    });
}
#[cfg(feature = "bevy-ecs")]
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(super) fn ecs_entities() -> u32 {
    STEP.with(|s| s.records())
}

#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_access_buffer<A: crate::app_runtime::BufferAccess>(
    kind: u32,
    access: &A,
) -> crate::app_runtime::Result<A::Output> {
    STEP.with(|cell| cell.borrow_mut().access_buffer(kind, access))
}

#[cfg(feature = "app-world")]
impl Step {
    pub(crate) fn exchange(
        &mut self,
        kind: u32,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> crate::app_runtime::Result<Vec<f64>> {
        self.access_buffer(
            kind,
            &crate::app_runtime::BufferExchange {
                offset,
                count,
                input,
            },
        )
    }

    pub(crate) fn access_buffer<A: crate::app_runtime::BufferAccess>(
        &mut self,
        kind: u32,
        access: &A,
    ) -> crate::app_runtime::Result<A::Output> {
        match kind {
            0 => access.access(&mut self.io),
            1 => access.shared(&mut self.triangles, Vec::as_slice, Vec::as_mut_slice),
            2 => access.shared(&mut self.roads, Vec::as_slice, Vec::as_mut_slice),
            3 => access.access(&mut self.frame_positions),
            4 => access.access(&mut self.event_inputs.words),
            _ => Err("Unknown substep buffer"),
        }
    }
}

#[cfg(test)]
pub(crate) fn test_install_legacy(step: &Step, kart: &Kart) {
    let mut legacy = step.clone();
    if !legacy.owned_moving_triangles.is_empty() {
        Arc::make_mut(&mut legacy.triangles).extend(
            legacy
                .owned_moving_triangles
                .iter()
                .flat_map(|row| row.wire()),
        );
        legacy.owned_moving_triangles = Arc::default();
    }
    STEP.with(|owner| *owner.borrow_mut() = legacy);
    KART.with(|owner| *owner.borrow_mut() = kart.clone());
}

#[cfg(test)]
pub(crate) fn test_legacy_bits() -> Vec<u64> {
    STEP.with(|step| {
        KART.with(|kart| {
            let step = step.borrow();
            let kart = kart.borrow();
            test_state_bits(&step, &kart)
        })
    })
}

#[cfg(test)]
pub(crate) fn test_state_bits(step: &Step, kart: &Kart) -> Vec<u64> {
    let mut out: Vec<_> = kart
        .values
        .iter()
        .chain(&kart.special_queries)
        .chain(&kart.special_hits)
        .chain(&kart.mode)
        .chain(&step.io)
        .chain(&step.frame_positions)
        .chain(&step.event_inputs.words)
        .map(|value| value.to_bits())
        .collect();
    out.extend(kart.flags.iter().copied().map(u64::from));
    out.extend([
        step.remaining_ms.to_bits(),
        step.cursor as u64,
        u64::from(step.positive),
        u64::from(step.negative),
        step.dt.to_bits(),
        step.last_lateral.to_bits(),
        u64::from(step.full),
        step.phase as u64,
        step.primary_cursor as u64,
        step.primary_count as u64,
        step.primary_last.to_bits(),
        step.pending_press as u64,
        u64::from(step.accept_pending),
        u64::from(step.busy),
        u64::from(step.frame_active),
        step.obstacle_count as u64,
        u64::from(step.configured),
    ]);
    out.extend(
        step.primary[..step.primary_count]
            .iter()
            .flatten()
            .chain(&step.pending_motion)
            .chain(step.contacts.iter().flatten())
            .map(|value| value.to_bits()),
    );
    out
}

#[cfg(all(test, feature = "app-world"))]
mod presentation_ray_tests {
    use super::*;
    #[test]
    fn display_ray_preserves_moving_ties_obstacle_priority_and_velocity() {
        let mut step = fresh_step();
        step.io[step_word::MOVING_ROAD] = 5.;
        step.io[step_word::OBSTACLE_SNAPSHOT] = 6.;
        step.io[step_word::STATIC_TRIANGLE_COUNT] = 10.;
        let columns = StepColumns {
            state: Some(Box::new(step)),
            access_revision: 0,
        };
        let ray = |obstacle| {
            columns
                .presentation_ray(
                    [0., 2., 0.],
                    [0., -1., 0.],
                    |_, _, walls| {
                        assert!(!walls);
                        Ok(Some((0, 1., [0., 1., 0.])))
                    },
                    |id, _, _, walls, latest| {
                        assert!(!walls);
                        if id == 5 {
                            assert!(latest);
                            Ok(Some((2, 1., [0., 1., 0.], [0.1, 0., 0.])))
                        } else {
                            assert_eq!(id, 6);
                            assert!(!latest);
                            Ok(if obstacle {
                                Some((3, 0.5, [0., 1., 0.], [2., 0., 0.]))
                            } else {
                                None
                            })
                        }
                    },
                )
                .unwrap()
                .unwrap()
        };
        let moving = ray(false);
        assert!(!moving.obstacle);
        assert_eq!(moving.velocity, [0.1, 0., 0.]);
        assert_eq!(moving.point, [0., 1., 0.]);
        let obstacle = ray(true);
        assert!(obstacle.obstacle);
        assert_eq!(obstacle.velocity, [2., 0., 0.]);
        assert_eq!(obstacle.point, [0., 1.5, 0.]);
    }
}

#[cfg(test)]
mod contact_policy_tests {
    use super::*;
    struct Road {
        rays: usize,
        hazard_at: Option<usize>,
    }
    impl environment::StepEnvironment for Road {
        fn static_ray(&mut self, _: V, _: V, _: bool) -> Result<Option<(usize, f64, V)>, i32> {
            self.rays += 1;
            Ok(Some((
                if self.hazard_at == Some(self.rays) {
                    1
                } else {
                    0
                },
                0.5,
                [0., 1., 0.],
            )))
        }
        fn dynamic_ray(
            &mut self,
            handle: u32,
            _: V,
            _: V,
            _: bool,
            _: bool,
        ) -> Result<Option<(usize, f64, V, V)>, i32> {
            Ok((handle == 6).then_some((3, 0.25, [0., 1., 0.], [0.; 3])))
        }
        fn placement(&mut self, handle: u32, triangle: usize) -> Option<usize> {
            assert_eq!((handle, triangle), (6, 3));
            Some(2)
        }
        fn static_normals(&mut self, _: &[f64], _: &mut [V]) -> Result<usize, i32> {
            unreachable!()
        }
        fn dynamic_normals(&mut self, _: u32, _: &[f64], _: &mut [V]) -> Result<usize, i32> {
            unreachable!()
        }
        fn contact_records(&mut self, _: u32, _: &[f64], _: &mut [[f64; 8]]) -> Result<usize, i32> {
            unreachable!()
        }
        fn route_query(&mut self, _: u32, _: u32, _: &[f64]) -> Result<[f64; 23], i32> {
            unreachable!()
        }
        fn route_rail(&mut self, _: usize) -> bool {
            unreachable!()
        }
        fn event(&mut self, _: u32, _: &[f64], _: f64, _: f64, _: f64) -> i32 {
            unreachable!()
        }
    }
    #[test]
    fn hw_disable_reaches_the_real_query_stage_without_disabling_mr() {
        for (kind, disabled, classic_physics, expected) in [
            (0., 0., 0., false),
            (4., 0., 0., true),
            (4., 1., 0., false),
            (4., 0., 1., false),
            (3., 1., 0., true),
        ] {
            let mut step = fresh_step();
            step.triangles = Arc::new(vec![1., 0., 1., 0.]);
            step.roads = Arc::new(vec![0.; 24]);
            Arc::make_mut(&mut step.roads)[12] = kind;
            step.io[step_word::OBSTACLE_SNAPSHOT] = -1.;
            step.io[step_word::MOVING_ROAD] = -1.;
            step.io[step_word::STATIC_TRIANGLE_COUNT] = 1.;
            let mut kart = fresh_kart();
            kart.values[kart_word::RIGHT] = 1.;
            kart.values[kart_word::FORWARD_Z] = 1.;
            kart.values[kart_word::UP_Y] = 1.;
            kart.values[kart_word::HALF_WIDTH] = 0.7;
            kart.values[kart_word::HALF_LENGTH] = 1.4;
            kart.values[kart_word::CLASSIC_PHYSICS] = classic_physics;
            kart.values[kart_word::HW_CONTACT_DISABLED] = disabled;
            let mut road = Road {
                rays: 0,
                hazard_at: None,
            };
            step.special_contacts_in(&mut road, &mut kart).unwrap();
            assert_eq!(kart.flags[if kind == 4. { 19 } else { 18 }] != 0, expected);
            assert_eq!(road.rays, if expected { 26 } else { 1 });
        }
    }
    fn seamless_booster_fixture() -> (Step, Kart, Road) {
        let mut step = fresh_step();
        step.configured = true;
        step.triangles = Arc::new(vec![1., 0., 1., 0.]);
        step.roads = Arc::new(vec![0.; 24]);
        step.io[step_word::OBSTACLE_SNAPSHOT] = -1.;
        step.io[step_word::MOVING_ROAD] = -1.;
        step.io[step_word::SEAMLESS_BOOST_REQUEST] = 1.;
        let mut kart = fresh_kart();
        kart.values[kart_word::CLASSIC_PHYSICS] = 1.;
        kart.values[kart_word::SPEED_SLOT_COUNT] = 1.;
        kart.values[kart_word::SPEED_SLOTS] = 6.;
        kart.values[kart_word::THROTTLE] = 1.;
        kart.values[kart_word::NORMAL_BOOSTER_TIME] = 2400.;
        kart.set(RuntimeField::CurrentUpdateMs, 1234.);
        kart.flags[Flag::ChargerEnabled as usize] = 1;
        kart.values[kart_word::CHARGER_SYSTEM_BOOSTER_USE_COUNT] = 1.;
        kart.values[kart_word::CHARGER_SYSTEM_USE_TIME] = 2000.;
        kart.set(RuntimeField::ChargerDurationScale, 1.);
        let road = Road {
            rays: 0,
            hazard_at: None,
        };
        (step, kart, road)
    }

    #[test]
    fn tacho1_seamless_booster_records_one_event_through_the_same_success_path() {
        let (mut step, mut kart, mut road) = seamless_booster_fixture();
        kart.values[kart_word::THROTTLE] = 0.;
        step.begin_in(&mut road, &mut kart, f(0.001)).unwrap();
        assert_eq!(step.io[step_word::SEAMLESS_BOOST_REQUEST], 1.);
        assert_eq!(step.io[step_word::SEAMLESS_BOOST_STARTED], 0.);
        assert_eq!(kart.values[kart_word::SPEED_SLOTS], 6.);
        assert_eq!(kart.booster_hud_event, None);
        assert_eq!(kart.n(RuntimeField::ChargerBoosterUses), 0.);

        step.busy = false;
        kart.values[kart_word::THROTTLE] = 1.;
        step.begin_in(&mut road, &mut kart, f(0.001)).unwrap();
        assert_eq!(step.io[step_word::SEAMLESS_BOOST_REQUEST], 0.);
        assert_eq!(kart.values[kart_word::SPEED_SLOTS], -1.);
        assert!(kart.flag(Flag::ChargerActive));
        assert_eq!(kart.n(RuntimeField::ChargerExpiryMs), 3234.);
        let event = Some(BoosterHudEvent {
            sequence: 1,
            at_ms: 1234,
            duration_ms: Some(2400),
        });
        assert_eq!(step.io[step_word::SEAMLESS_BOOST_STARTED], 1.);
        assert_eq!(kart.booster_hud_event, event);

        step.busy = false;
        step.io[step_word::SEAMLESS_BOOST_STARTED] = 0.;
        step.begin_in(&mut road, &mut kart, f(0.001)).unwrap();
        assert_eq!(kart.booster_hud_event, event);
        assert_eq!(step.io[step_word::SEAMLESS_BOOST_STARTED], 0.);
        assert_eq!(kart.n(RuntimeField::ChargerBoosterUses), 1.);
        assert_eq!(kart.n(RuntimeField::ChargerActivations), 1.);
    }

    #[test]
    fn booster_charger_respects_motion_lock_even_when_a_charge_is_pending() {
        for seamless in [false, true] {
            let (mut step, mut kart, mut road) = seamless_booster_fixture();
            kart.flags[Flag::RaceMotionLocked as usize] = 1;
            // The charger is already eligible, so the lock is the only blocker.
            kart.set(RuntimeField::ChargerBoosterUses, 1.);
            kart.set(RuntimeField::ChargerPendingUses, 1.);
            if seamless {
                step.begin_in(&mut road, &mut kart, f(0.001)).unwrap();
                assert_eq!(step.io[step_word::SEAMLESS_BOOST_STARTED], 1.);
                assert_eq!(step.io[step_word::SEAMLESS_BOOST_REQUEST], 0.);
            } else {
                assert_eq!(kart.normal_booster_with_charger(false), 1);
            }
            assert_eq!(kart.values[kart_word::SPEED_SLOTS], -1.);
            assert!(!kart.flag(Flag::ChargerActive));
            assert_eq!(kart.n(RuntimeField::ChargerPendingUses), 1.);
            assert_eq!(kart.n(RuntimeField::ChargerBoosterUses), 1.);
            assert_eq!(kart.n(RuntimeField::ResultBoosterCount), 0.);
        }
    }

    #[cfg(feature = "app-world")]
    #[test]
    fn placement_sound_follows_wheel_contact_without_replacing_the_surface() {
        use crate::app_runtime::{self as core, physics::AudioContext};
        let mut world = bevy_ecs::world::World::new();
        core::in_world(&mut world, core::prepare);
        let mut audio = AudioContext::new(&mut world);
        let mut kart = fresh_kart();
        kart.values[kart_word::SPEED_SLOT_COUNT] = 2.;
        let mut road = Road {
            rays: 0,
            hazard_at: None,
        };
        for (snapshot, physics_id, sound_id) in [(6., -1., 3.), (-1., 0., 0.)] {
            {
                let mut columns = world
                    .query::<&mut StepColumns>()
                    .single_mut(&mut world)
                    .unwrap();
                let step = columns.state.as_mut().unwrap();
                step.configured = true;
                step.busy = false;
                step.triangles = Arc::new(vec![1., 0., 1., 0.]);
                step.roads = Arc::new(vec![0.; 24]);
                step.io[step_word::OBSTACLE_SNAPSHOT] = snapshot;
                step.io[step_word::MOVING_ROAD] = -1.;
                step.begin_in(&mut road, &mut kart, f(0.001)).unwrap();
                assert_eq!(step.io[step_word::PRIMARY_WHEEL_TRIANGLE], physics_id);
            }
            assert_eq!(
                audio.extract_and_acknowledge(&mut world).unwrap().triangle,
                physics_id
            );
            assert_eq!(
                audio
                    .extract_with_placement_sounds(&mut world)
                    .unwrap()
                    .triangle,
                sound_id
            );
        }
    }

    #[test]
    fn every_wheel_contributes_to_the_frame_failure_latch() {
        let mut step = fresh_step();
        step.configured = true;
        step.triangles = Arc::new(vec![1., 0., 1., 0., 2., 0., 1., 0.]);
        step.roads = Arc::new(vec![0.; 36]);
        Arc::make_mut(&mut step.roads)[24 + 10] = 1.;
        step.io[step_word::OBSTACLE_SNAPSHOT] = -1.;
        step.io[step_word::MOVING_ROAD] = -1.;
        let mut kart = fresh_kart();
        kart.values[kart_word::SPEED_SLOT_COUNT] = 2.;
        kart.values[kart_word::CLASSIC_PHYSICS] = 1.; // Classic physics: one MR probe, then all four wheels.
        let mut road = Road {
            rays: 0,
            hazard_at: Some(3),
        };
        step.begin_in(&mut road, &mut kart, f(0.001)).unwrap();
        assert_eq!(
            step.io[step_word::PRIMARY_WHEEL_TRIANGLE],
            0.,
            "the first/primary wheel is ordinary road"
        );
        assert_eq!(
            step.io[step_word::OFF_COURSE_CONTACT],
            1.,
            "the second wheel still fails the exam"
        );
        step.busy = false;
        road.hazard_at = None;
        step.begin_in(&mut road, &mut kart, f(0.001)).unwrap();
        assert_eq!(
            step.io[step_word::OFF_COURSE_CONTACT],
            1.,
            "later safe substeps cannot erase contact"
        );
    }
}
