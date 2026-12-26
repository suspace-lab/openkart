//! Original bounded skid/particle state and geometry, with native collision rays.
use super::*;
mod world;
pub use world::{DriftParams, Timeline};
#[derive(Clone)]
struct Pair {
    center: V,
    first: V,
    second: V,
    uv: f64,
}
struct Skid {
    pairs: Vec<Pair>,
    commit: u32,
    stop: Option<u32>,
    delay: u32,
}
struct Particle {
    channel: usize,
    origin: V,
    right: V,
    rear: V,
    up: V,
    span: f64,
    phase: f64,
    age: u32,
    scale: f64,
    render: f64,
}
/// Per-wheel and road decisions from the simulation that produced the pose.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DriftSurface {
    pub blocked: [bool; 2],
    pub slip: bool,
    pub mode: u32,
    pub normal: bool,
    pub dual_team: bool,
}

/// World-space pose used by both the live and recorded skid/particle paths.
#[derive(Clone, Copy)]
pub struct DriftPose {
    pub position: V,
    pub right: V,
    pub forward: V,
    pub up: V,
    pub velocity: V,
    pub drifting: bool,
}

pub struct Drift {
    pub random: u32,
    sources: Vec<V>,
    width: f64,
    spans: [f64; 2],
    pose: Option<u32>,
    active: [Option<Skid>; 2],
    finished: Vec<Skid>,
    particles: Vec<Particle>,
    secondary: Vec<Particle>,
    toggle: bool,
    pub mode: u32,
    pub skid: Vec<f32>,
    pub trail: Vec<f32>,
    pub second: Vec<f32>,
    context: Option<world::Context>,
}
impl Drift {
    pub fn new(random: u32, sources: Vec<V>, width: f64, spans: [f64; 2]) -> Self {
        Self {
            random,
            sources,
            width,
            spans,
            pose: None,
            active: [None, None],
            finished: vec![],
            particles: vec![],
            secondary: vec![],
            toggle: false,
            mode: 0,
            skid: vec![],
            trail: vec![],
            second: vec![],
            context: None,
        }
    }
    pub fn reset(&mut self) {
        self.pose = None;
        self.active = [None, None];
        self.finished.clear();
        self.particles.clear();
        self.secondary.clear();
        self.toggle = false;
        self.mode = 0;
        self.skid.clear();
        self.trail.clear();
        self.second.clear();
    }
    // Keep the deterministic u32 linear-congruential stream and each f32
    // geometry rounding site. Random consumption, all particle modes, restart
    // recovery and skid geometry must remain identical to the current output.
    fn random(&mut self) -> f64 {
        self.random = self.random.wrapping_mul(214013).wrapping_add(2531011);
        ((self.random >> 16) & 32767) as f64
    }
    fn finish(&mut self, channel: usize) {
        if let Some(skid) = self.active[channel].take() {
            self.finished.push(skid);
            if self.finished.len() > 96 {
                self.finished.remove(0);
            }
        }
    }
    fn point(
        k: &DriftPose,
        source: V,
        ray: &mut impl FnMut(V, V, bool) -> Result<Option<Hit>, i32>,
    ) -> crate::app_runtime::Result<V> {
        let point = add(
            add(k.position, scale(k.right, source[0])),
            scale(k.forward, f(-source[1])),
        );
        let origin = [point[0], f(point[1] + f(1.)), point[2]];
        Ok(ray(origin, [0., f(-2.), 0.], false)
            .map_err(|_| "Native skid ray rejected")?
            .map_or(point, |h| h.point))
    }
    fn pair(&self, point: V, k: &DriftPose, right: V) -> Pair {
        let align = max(dot(right, k.right), f(0.7));
        let half = f(f(self.width * align) * f(0.5));
        let offset = scale(right, half);
        let center = [point[0], f(point[1] + f(0.02)), point[2]];
        Pair {
            center,
            first: add(center, scale(offset, -1.)),
            second: add(center, offset),
            uv: 0.,
        }
    }
    fn tail(&self, skid: &mut Skid, point: V, k: &DriftPose, right: V, tick: u32) {
        if skid.pairs.len() >= 47 {
            return;
        }
        let previous = &skid.pairs[skid.pairs.len() - 2];
        let mut pair = self.pair(point, k, right);
        let delta = std::array::from_fn(|i| previous.center[i] - pair.center[i]);
        // Accumulate skid UV length with the existing scaled hypot kernel so
        // long strips, extreme distances and rendered trajectories stay exact.
        pair.uv = f(previous.uv + f(super::super::super::dynamic::hypot(delta)));
        let last = skid.pairs.len() - 1;
        skid.pairs[last] = pair.clone();
        if tick.wrapping_sub(skid.commit) > 30 {
            skid.pairs.push(pair);
            skid.commit = tick;
        }
    }
    fn update_skid(
        &mut self,
        channel: usize,
        source: V,
        tick: u32,
        k: &DriftPose,
        blocked: bool,
        right: V,
        ray: &mut impl FnMut(V, V, bool) -> Result<Option<Hit>, i32>,
    ) -> crate::app_runtime::Result<()> {
        let active = k.drifting && !blocked;
        let mut skid = self.active[channel].take();
        if active {
            let point = Self::point(k, source, ray)?;
            if skid.is_none() {
                let active_count = 1 + usize::from(self.active[1 - channel].is_some());
                if self.finished.len() + active_count - 1 >= 96 && !self.finished.is_empty() {
                    self.finished.remove(0);
                }
                let pair = self.pair(point, k, right);
                skid = Some(Skid {
                    pairs: vec![pair.clone(), pair],
                    commit: tick,
                    stop: None,
                    delay: 0,
                });
            }
            let value = skid.as_mut().unwrap();
            value.stop = None;
            self.tail(value, point, k, right, tick);
        } else if let Some(value) = skid.as_mut() {
            if value.stop.is_none() {
                value.stop = Some(tick);
                value.delay = if blocked { 0 } else { 100 };
            }
            if tick.wrapping_sub(value.stop.unwrap()) >= value.delay {
                self.finished.push(skid.take().unwrap());
                if self.finished.len() > 96 {
                    self.finished.remove(0);
                }
            } else {
                self.tail(value, Self::point(k, source, ray)?, k, right, tick);
            }
        }
        self.active[channel] = skid;
        Ok(())
    }
    fn spawn(
        &mut self,
        k: &DriftPose,
        right: V,
        forward: V,
        side: f64,
        secondary: bool,
        scale_factor: f64,
    ) {
        let channel = usize::from(side >= 0.);
        let phase = f(self.random() / 32767.);
        let origin = add(
            add(k.position, scale(k.right, f(side * 0.72))),
            scale(k.forward, f(-0.7)),
        );
        let value = Particle {
            channel,
            origin,
            right,
            rear: scale(forward, -1.),
            up: k.up,
            span: self.spans[channel],
            phase,
            age: 0,
            scale: scale_factor,
            render: scale_factor,
        };
        let particles = if secondary {
            &mut self.secondary
        } else {
            &mut self.particles
        };
        if particles.iter().filter(|p| p.channel == channel).count() >= 10 {
            let index = particles.iter().position(|p| p.channel == channel).unwrap();
            particles.remove(index);
        }
        particles.push(value);
    }
    fn age(particles: &mut Vec<Particle>) {
        for i in (0..particles.len()).rev() {
            let p = &mut particles[i];
            p.age += 1;
            if p.age > 20 {
                particles.remove(i);
                continue;
            }
            p.render = p.scale;
            p.scale = if p.age == 1 {
                f(p.scale * 2.)
            } else {
                f(p.scale * f(0.3))
            };
        }
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn advance(
        &mut self,
        tick: u32,
        pose: u32,
        visible: bool,
    ) -> crate::app_runtime::Result<()> {
        STEP.with(|cell| {
            let s = cell.borrow();
            KART.with(|cell| {
                let k = cell.borrow();
                self.advance_physics(tick, pose, visible, &k, &s, |origin, direction, walls| {
                    s.ray(origin, direction, walls)
                })
            })
        })
    }
    /// Actual direct ECS consumer: no legacy Core scope or packed buffers.
    pub fn advance_world(
        &mut self,
        world: &mut bevy_ecs::world::World,
        tick: u32,
        pose: u32,
        visible: bool,
    ) -> crate::app_runtime::Result<()> {
        let mut context = self
            .context
            .take()
            .unwrap_or_else(|| world::Context::new(world));
        let result = context.advance(world, self, tick, pose, visible);
        self.context = Some(context);
        result
    }
    pub fn timeline_world(
        &mut self,
        world: &mut bevy_ecs::world::World,
    ) -> crate::app_runtime::Result<Timeline> {
        let context = self
            .context
            .get_or_insert_with(|| world::Context::new(world));
        context.timeline(world)
    }
    fn advance_physics(
        &mut self,
        tick: u32,
        pose: u32,
        visible: bool,
        k: &Kart,
        s: &Step,
        ray: impl FnMut(V, V, bool) -> Result<Option<Hit>, i32>,
    ) -> crate::app_runtime::Result<()> {
        let frame = DriftPose {
            position: v(&k.values, kart_word::POSITION),
            right: v(&k.values, RIGHT),
            forward: v(&k.values, FORWARD),
            up: v(&k.values, UP),
            velocity: v(&k.values, VELOCITY),
            drifting: k.values[kart_word::DRIFTING] != 0.,
        };
        self.advance_sample(tick, pose, visible, &frame, Self::surface(k, s), ray)
    }

    pub(crate) fn surface(k: &Kart, s: &Step) -> DriftSurface {
        let road = s.road(s.road_id(s.io[step_word::PRIMARY_WHEEL_TRIANGLE] as i32));
        let slip = road.kind == 9.;
        let mode = if k.n(RuntimeField::MotionMode) == 2. || k.n(RuntimeField::MotionMode) == 3. {
            2
        } else if slip && k.n(RuntimeField::CachedDisplaySpeedKmh) > f(25.) {
            1
        } else {
            0
        };
        let normal = mode == 0
            && k.values[kart_word::DRIFTING] != 0.
            && k.flag(Flag::ContactWorking)
            && k.n(RuntimeField::CachedDisplaySpeedKmh) > f(50.)
            && k.n(RuntimeField::LocalForwardSpeed) > 0.;
        let blocked = std::array::from_fn(|channel| {
            let compression = f(k.values[kart_word::REAR_WHEEL_COMPRESSION + channel] - f(0.5));
            !(compression > f(-0.20000000298023224) && compression < f(0.5))
                || s.io[step_word::OBSTACLE_WHEEL_HIT] != 0.
                || k.flag(Flag::FullPhysicsBypass)
        });
        DriftSurface {
            blocked,
            slip,
            mode,
            normal,
            dual_team: k.flag(Flag::DualBoosterTeam),
        }
    }

    fn advance_sample(
        &mut self,
        tick: u32,
        pose: u32,
        visible: bool,
        frame: &DriftPose,
        surface: DriftSurface,
        ray: impl FnMut(V, V, bool) -> Result<Option<Hit>, i32>,
    ) -> crate::app_runtime::Result<()> {
        let DriftSurface {
            blocked,
            slip,
            mode,
            normal,
            ..
        } = surface;
        self.step(tick, pose, visible, frame, blocked, slip, mode, normal, ray)?;
        self.write();
        Ok(())
    }

    /// Reconstruct a bounded, time-aligned window. KSV has no wheel contacts,
    /// surface or road rays. Use the recorded drift flag and the pose plane,
    /// with the same forward-speed gate as ordinary live drift particles.
    pub fn replay(
        &mut self,
        history: impl IntoIterator<Item = (u32, DriftPose)>,
    ) -> crate::app_runtime::Result<()> {
        self.reset();
        let mut previous = None;
        let mut revision = 0;
        for (tick, frame) in history {
            if let Some(last) = previous {
                if length(sub(frame.position, last)) >= 100. {
                    revision += 1;
                }
            }
            previous = Some(frame.position);
            self.random = tick;
            let normal = frame.drifting
                && length(frame.velocity) * 3.6 > 50.
                && dot(frame.velocity, frame.forward) > 0.;
            self.step(
                tick,
                revision,
                true,
                &frame,
                [false; 2],
                false,
                0,
                normal,
                |_, _, _| Ok(None),
            )?;
        }
        self.write();
        Ok(())
    }

    fn step(
        &mut self,
        tick: u32,
        pose: u32,
        visible: bool,
        k: &DriftPose,
        blocked: [bool; 2],
        slip: bool,
        mode: u32,
        normal: bool,
        mut ray: impl FnMut(V, V, bool) -> Result<Option<Hit>, i32>,
    ) -> crate::app_runtime::Result<()> {
        if self.pose != Some(pose) {
            self.finish(0);
            self.finish(1);
            self.pose = Some(pose);
        }
        let velocity = k.velocity;
        let length = length(velocity);
        let forward = if length == 0. {
            k.forward
        } else {
            velocity.map(|v| f(v / length))
        };
        let right = if length == 0. {
            k.right
        } else {
            z_up_cross(scale(forward, -1.), k.up)
        };
        if !slip {
            for channel in 0..self.sources.len() {
                self.update_skid(
                    channel,
                    self.sources[channel],
                    tick,
                    k,
                    blocked[channel],
                    right,
                    &mut ray,
                )?;
            }
        }
        self.mode = mode;
        let special = self.mode != 0;
        if visible && (normal || special) {
            let scale = if self.mode == 0 { 1. } else { f(1.5) };
            self.spawn(k, right, forward, -1., false, scale);
            self.spawn(k, right, forward, 1., false, scale);
            if special {
                if !self.toggle {
                    self.spawn(k, right, forward, -1., true, 1.);
                    self.spawn(k, right, forward, 1., true, 1.);
                }
                self.toggle = !self.toggle;
            }
        }
        Self::age(&mut self.particles);
        if self.mode != 0 {
            Self::age(&mut self.secondary);
        }
        Ok(())
    }
    fn quad(out: &mut Vec<f32>, points: [V; 4], uv: [[f64; 2]; 4]) {
        for i in [0, 1, 2, 2, 1, 3] {
            out.extend([
                points[i][0] as f32,
                points[i][1] as f32,
                points[i][2] as f32,
                uv[i][0] as f32,
                uv[i][1] as f32,
                1.,
                1.,
                1.,
                1.,
            ]);
        }
    }
    fn strip(out: &mut Vec<f32>, skid: &Skid) {
        for pair in skid.pairs.windows(2) {
            Self::quad(
                out,
                [pair[0].first, pair[0].second, pair[1].first, pair[1].second],
                [
                    [0., pair[0].uv],
                    [0.499999, pair[0].uv],
                    [0., pair[1].uv],
                    [0.499999, pair[1].uv],
                ],
            );
        }
    }
    fn offset(origin: V, axis: V, amount: f64) -> V {
        std::array::from_fn(|i| f(origin[i] + f(axis[i] * amount)))
    }
    fn plane(origin: V, a: V, x: f64, b: V, y: f64) -> V {
        std::array::from_fn(|i| f(origin[i] + f(f(a[i] * x) + f(b[i] * y))))
    }
    fn corner(p: &Particle, x: f64, y: f64, z: f64) -> V {
        let p1 = Self::offset(p.origin, p.right, x);
        let p2 = Self::offset(p1, p.rear, y);
        Self::offset(p2, p.up, z)
    }
    fn write(&mut self) {
        self.skid.clear();
        self.trail.clear();
        self.second.clear();
        for skid in &self.finished {
            Self::strip(&mut self.skid, skid);
        }
        for skid in self.active.iter().flatten() {
            Self::strip(&mut self.skid, skid);
        }
        for channel in 0..2 {
            for p in self.particles.iter().filter(|p| p.channel == channel) {
                let height = f(f(0.43) * p.render);
                let span = f(p.span * p.render);
                let first = Self::offset(p.origin, p.rear, p.render);
                let second = Self::plane(first, p.right, span, p.up, height);
                let fourth = Self::plane(p.origin, p.right, span, p.up, height);
                let v = f(f(0.2) + f(f(0.8) * p.phase));
                let u = f(p.phase + f(0.5));
                Self::quad(
                    &mut self.trail,
                    [first, second, p.origin, fourth],
                    [[p.phase, v], [p.phase, 0.], [u, v], [u, 0.]],
                );
            }
        }
        for channel in 0..2 {
            for p in self.secondary.iter().filter(|p| p.channel == channel) {
                let left = f(-f(0.12) * p.render);
                let right = f(f(0.12) * p.render);
                let rear = f(f(1.) * p.render);
                let up = f(f(0.05) * p.render);
                let u = f(p.phase + f(0.5));
                Self::quad(
                    &mut self.second,
                    [
                        Self::corner(p, left, rear, up),
                        Self::corner(p, right, rear, up),
                        Self::corner(p, left, 0., up),
                        Self::corner(p, right, 0., up),
                    ],
                    [[p.phase, 0.], [p.phase, 1.], [u, 0.], [u, 1.]],
                );
            }
        }
    }
}

#[cfg(test)]
mod direct_context_tests {
    use super::*;
    fn bits(values: &[f32]) -> Vec<u32> {
        values.iter().map(|value| value.to_bits()).collect()
    }
    #[test]
    fn both_rear_skid_strips_use_the_original_left_texture_half() {
        let mut drift = Drift::new(0, vec![], 0., [0., 0.]);
        for channel in &mut drift.active {
            let pairs = [0., 1.]
                .into_iter()
                .map(|z| Pair {
                    center: [0., 0., z],
                    first: [-1., 0., z],
                    second: [1., 0., z],
                    uv: z,
                })
                .collect();
            *channel = Some(Skid {
                pairs,
                commit: 0,
                stop: None,
                delay: 0,
            });
        }
        drift.write();

        // Both sides of the skid strip use the same right U coordinate.
        let right = f32::from_bits(0x3effffde);
        let expected = [0., 0., right, 0., 0., 1., 0., 1., right, 0., right, 1.];
        let uvs = drift
            .skid
            .chunks_exact(9)
            .flat_map(|vertex| [vertex[3], vertex[4]])
            .collect::<Vec<_>>();
        assert_eq!(uvs, [expected, expected].concat());
    }
    #[test]
    fn direct_drift_matches_legacy_geometry_rng_and_road_publication_outside_core() {
        let mut world = bevy_ecs::world::World::new();
        crate::app_runtime::in_world(&mut world, || {
            crate::app_runtime::prepare();
            assert_eq!(crate::configure(1, 1), 0);
            crate::WORLD.with(|owner| {
                let mut road = owner.borrow_mut();
                std::sync::Arc::make_mut(&mut road.as_mut().unwrap().geometry)
                    .triangles
                    .copy_from_slice(&[-10., 0., -10., 0., 0., 10., 10., 0., -10., 0., 1., 0.])
            });
            assert_eq!(crate::seal(), 0);
            KART.with(|owner| {
                let mut k = owner.borrow_mut();
                k.values.fill(0.);
                k.values[kart_word::POSITION_Y] = 1.;
                k.values[kart_word::RIGHT] = 1.;
                k.values[kart_word::FORWARD_Z] = 1.;
                k.values[kart_word::UP_Y] = 1.;
                k.values[5] = 100.;
                k.values[212] = 0.5;
                k.values[213] = 0.5;
                k.values[kart_word::DRIFTING] = 1.;
                k.flags[Flag::ContactWorking as usize] = 1;
                k.values[RuntimeField::CachedDisplaySpeedKmh.word()] = 100.;
                k.values[RuntimeField::LocalForwardSpeed.word()] = 30.;
                k.values[kart_word::DRIFT_BOOST_TICK] = 100.;
                k.values[kart_word::SPEED_SLOT_COUNT] = 1.;
            });
            STEP.with(|owner| {
                let mut s = owner.borrow_mut();
                s.roads = Arc::new(vec![0.; 12]);
                s.triangles = Arc::new(vec![0.; 4]);
                s.io[step_word::OBSTACLE_SNAPSHOT] = -1.;
                s.io[step_word::MOVING_ROAD] = -1.;
                s.io[step_word::PRIMARY_WHEEL_TRIANGLE] = -1.;
                s.io[step_word::OBSTACLE_WHEEL_HIT] = 0.;
            });
        });
        let make = || {
            Drift::new(
                0x12345678,
                vec![[-0.4, 0., 0.], [0.4, 0., 0.]],
                0.2,
                [1., 1.],
            )
        };
        let mut old = make();
        let mut direct = make();
        let mut projected = make();
        let mut queries = bevy_ecs::system::SystemState::<DriftParams>::new(&mut world);
        let mut ray_hits = 0;
        for (i, tick) in [0, 17, 17, 34, 100, 50, 150, 0, 200]
            .into_iter()
            .enumerate()
        {
            crate::app_runtime::in_world(&mut world, || {
                KART.with(|owner| {
                    let mut k = owner.borrow_mut();
                    k.values[kart_word::POSITION_Z] = i as f64 * 0.1;
                    k.values[kart_word::INST_ACCEL_GAUGE_MIN_VEL_BOUND] =
                        if i % 3 == 0 { 2. } else { 0. };
                })
            });
            let visible = i != 5;
            let pose = (i / 4) as u32;
            crate::app_runtime::in_world(&mut world, || old.advance(tick, pose, visible)).unwrap();
            let previous = crate::app_runtime::in_world(&mut world, || {
                crate::WORLD.with(|owner| {
                    let r = owner.borrow();
                    let r = r.as_ref().unwrap();
                    (r.input.clone(), r.output.clone())
                })
            });
            ray_hits += usize::from(previous.1[0] >= 0.);
            assert!(!crate::ecs_storage::app_scope_active());
            direct
                .advance_world(&mut world, tick, pose, visible)
                .unwrap();
            let sample = DriftPose {
                position: [0., 1., i as f64 * 0.1],
                right: [1., 0., 0.],
                forward: [0., 0., 1.],
                up: [0., 1., 0.],
                velocity: [0., 0., 100.],
                drifting: true,
            };
            let surface = DriftSurface {
                blocked: [false; 2],
                slip: false,
                mode: 0,
                normal: true,
                dual_team: false,
            };
            queries
                .get_mut(&mut world)
                .advance_view(&mut projected, tick, pose, visible, Some((sample, surface)))
                .unwrap();
            assert_eq!(bits(&old.skid), bits(&projected.skid));
            assert_eq!(bits(&old.trail), bits(&projected.trail));
            if i == 3 {
                assert!(projected
                    .active
                    .iter()
                    .all(|s| s.as_ref().unwrap().pairs.len() >= 3));
            }
            assert_eq!(old.random, direct.random);
            assert_eq!(old.mode, direct.mode);
            assert_eq!(bits(&old.skid), bits(&direct.skid));
            assert_eq!(bits(&old.trail), bits(&direct.trail));
            assert_eq!(bits(&old.second), bits(&direct.second));
            let road = world
                .query::<&crate::road_columns::RoadColumns>()
                .single(&world)
                .unwrap();
            assert_eq!(road.input().unwrap(), previous.0);
            assert_eq!(road.output().unwrap(), previous.1);
        }
        assert!(ray_hits > 0);
        assert!(!old.skid.is_empty());
        assert!(!projected.trail.is_empty());
    }
}
