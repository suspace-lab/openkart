//! The original race entity owns the only driving claim,
//! clock sample and frame transaction. Additional cars only own personal state.
use super::*;
use crate::{engine_frame::Frame, RolloutFrame};
use bevy::ecs::system::SystemState;
use openkart_rules::race_items::{geometry, Item, ItemCourse, Point, Racer, TrapSite};
use openkart_simulation::race_driver::{GridCourse, ItemReaction};
use std::time::{Duration, Instant};

struct ItemSampler<'a, 'w, 's> {
    contact_sources: Option<[u8; 8]>,
    kernel: &'a mut core::KernelParams<'w, 's>,
    primary: core::VehicleBinding,
    peers: &'a [(core::VehicleBinding, Lifecycle)],
}

impl ItemCourse for ItemSampler<'_, '_, '_> {
    fn contact_sources(&self) -> Option<[u8; 8]> {
        self.contact_sources
    }

    fn ahead(&mut self, owner: usize, distance: f64) -> core::Result<Point> {
        geometry::route_ahead(self.kernel, owner as u32, distance)
    }

    fn traps(
        &mut self,
        owner: usize,
        car: &Racer,
        item: Item,
    ) -> core::Result<Option<Vec<TrapSite>>> {
        use openkart_simulation::app_runtime::Kernel;
        let binding = if owner == 0 {
            self.primary
        } else {
            self.peers.get(owner - 1).ok_or("Unknown trap owner")?.0
        };
        let axis = |i: usize| [car.anchor[i], car.anchor[i + 2], -car.anchor[i + 1]];
        self.kernel.with_vehicle(binding, |k| {
            if matches!(item, Item::Banana | Item::BigBanana) {
                let [x, y, z] = car.pos;
                let Some(hit) = k.presentation_ray([x, y + 1., z], [0., -100., 0.])? else {
                    return Ok(Some(Vec::new()));
                };
                let route = if item == Item::BigBanana {
                    // The route query fills a zero-initialized forward vector.
                    let frame = k
                        .route(|r| r.sample_ahead(owner as u32, 0., 0))?
                        .unwrap_or([0.; 9]);
                    Some([frame[3], -frame[5], frame[4]])
                } else {
                    None
                };
                let [x, y, z] = hit.point;
                let [nx, ny, nz] = hit.normal;
                return Ok(Some(vec![TrapSite::banana(
                    [x, -z, y],
                    [nx, -nz, ny],
                    &car.anchor,
                    route,
                )]));
            }
            geometry::room_mine_placements(
                car.pos,
                axis(0),
                axis(8),
                item == Item::WaterMine,
                |origin, direction| {
                    Ok(k.presentation_ray(origin, direction)?
                        .map(|hit| (hit.point, hit.normal)))
                },
            )
            .map(Some)
        })
    }
}

type Access = SystemState<(
    core::KernelParams<'static, 'static>,
    Query<
        'static,
        'static,
        (
            &'static mut Lifecycle,
            &'static mut Frame,
            &'static mut RaceField,
        ),
    >,
)>;

use crate::race_multiplayer::pairs::grid as contact;
pub use contact::ContactEvent;
mod checkpoint;
mod draft;
mod team_nitro;
pub use checkpoint::GridCheckpoint;
mod finish;
pub use finish::GateEvent;

/// The race itself borrows the primary native driver. Only additional
/// competitors need new vehicle columns and personal driver state.
#[derive(Component)]
pub(crate) struct RaceField {
    progress: FieldProgress,
    pending: Vec<InputFrame>,
    #[cfg(feature = "desktop")]
    pub(crate) actors: Vec<[f64; 64]>,
    grid_slots: Vec<u8>,
    peers: Vec<(core::VehicleBinding, Lifecycle)>,
    slots: Vec<usize>,
    staging: Vec<RolloutFrame>,
    course: Option<GridCourse>,
}

/// All committed race outputs move together across practice, training and
/// authority checkpoints. The scratch buffers are overwritten at the next step.
#[derive(Clone)]
pub(crate) struct FieldProgress {
    drafts: Vec<draft::Car>,
    team_nitro: Option<team_nitro::TeamNitro>,
    catch_up: bool,
    contacts: Option<Vec<ContactEvent>>,
    events: Vec<GateEvent>,
    finishers: Vec<GateEvent>,
    frames: Vec<RolloutFrame>,
    request: u32,
    pose_origins: [u32; 8],
    before: [[f64; 3]; 8],
}

impl FieldProgress {
    pub(crate) fn capture(world: &World, entity: Entity) -> core::Result<Self> {
        let field = world.get::<RaceField>(entity).ok_or("Missing race field")?;
        if !field.peers.is_empty() {
            return Err("Use a whole-race checkpoint for multiple drivers");
        }
        Ok(field.progress.clone())
    }
    pub(crate) fn restore(&self, world: &mut World, entity: Entity) {
        world
            .get_mut::<RaceField>(entity)
            .unwrap()
            .progress
            .clone_from(self);
    }
}

pub struct StaticGrid {
    world: World,
    owner: Entity,
    access: Access,
    primary: core::VehicleBinding,
    failed: bool,
    physics: Duration,
    scene: Option<(u32, u32, [f64; 36])>,
    scene_scratch: crate::asset_core_scene::SceneScratch,
    #[cfg(feature = "test-fixtures")]
    pub samples: [u32; 3],
    #[cfg(feature = "test-fixtures")]
    pub observed_samples: [[u32; 3]; 8],
}

fn grid_pairs(before: &[[f64; 3]]) -> impl Iterator<Item = (usize, usize, [f64; 3])> + '_ {
    (0..before.len()).flat_map(move |i| {
        (i + 1..before.len())
            .map(move |j| (i, j, std::array::from_fn(|k| before[j][k] - before[i][k])))
    })
}

#[test]
fn m1_course_frozen_pairs_are_unique_and_in_slot_order() {
    let poses: [_; 8] = std::array::from_fn(|i| [i as f64, 0., 0.]);
    let pairs = grid_pairs(&poses).collect::<Vec<_>>();
    assert_eq!(pairs.len(), 28);
    let mut count = 0;
    for i in 0..8 {
        for j in i + 1..8 {
            assert_eq!(pairs[count], (i, j, [(j - i) as f64, 0., 0.]));
            count += 1;
        }
    }
}

/// Prepared physics and its matching observation layout, transferred together.
pub struct GridVehicle {
    vehicle: openkart_simulation::race_driver::GridVehicle,
    slots: usize,
}

pub(crate) fn vehicle(
    mut world: World,
    session: u32,
    race: u32,
) -> Result<GridVehicle, RuntimeError> {
    let owner = validate_frame_owner(&world, session, race)?;
    let life = world.get::<Lifecycle>(owner).ok_or("Missing race owner")?;
    if life.clock.origin.is_some() || !life.is_ordinary_solo() {
        return Err(error("Expected fresh vehicle"));
    }
    let driver = life.driver.clone().ok_or("Missing grid driver")?;
    Ok(GridVehicle {
        slots: crate::race_frame::training_slots(&world, session, race, 0)?,
        vehicle: driver.grid_vehicle(&mut world)?,
    })
}

impl StaticGrid {
    pub(crate) fn new(
        mut world: World,
        session: u32,
        race: u32,
        positions: &[[f64; 3]],
        grid_slots: &[u8],
        scene: Option<(u32, [f64; 36])>,
        vehicles: Vec<GridVehicle>,
    ) -> Result<Self, RuntimeError> {
        let owner = validate_frame_owner(&world, session, race)?;
        let life = world
            .get::<Lifecycle>(owner)
            .ok_or("Missing grid lifecycle")?;
        if !life.is_ordinary_solo()
            || life.recording.is_some()
            || life.warp.is_some()
            || life.clock.origin.is_some()
            || life.clock.word(0) != 0
            || world.get::<DrivingClaim>(owner).is_none()
        {
            return Err(error("Expected a fresh ordinary driving owner"));
        }
        let primary = core::with_kernel(&mut world, |k| k.primary_vehicle())?;
        RaceField::attach_vehicles(
            &mut world,
            session,
            race,
            positions,
            grid_slots,
            scene.is_some(),
            vehicles,
        )?;
        let access = SystemState::new(&mut world);
        Ok(Self {
            world,
            owner,
            access,
            primary,
            failed: false,
            physics: Duration::ZERO,
            scene: scene.map(|(id, data)| (session, id, data)),
            scene_scratch: Default::default(),
            #[cfg(feature = "test-fixtures")]
            samples: [0; 3],
            #[cfg(feature = "test-fixtures")]
            observed_samples: [[0; 3]; 8],
        })
    }

    fn field(&self) -> &RaceField {
        self.world
            .get::<RaceField>(self.owner)
            .expect("live driving claim")
    }

    pub fn sample_ahead<const N: usize>(
        &mut self,
        index: usize,
        distances: [f64; N],
    ) -> core::Result<[Option<[f64; 3]>; N]> {
        use openkart_simulation::app_runtime::Kernel;
        if self.failed || index >= self.field().progress.frames.len() {
            return Err("Unavailable grid car");
        }
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.route(|route| {
            let mut points = [None; N];
            for (point, distance) in points.iter_mut().zip(distances) {
                if !distance.is_finite() || distance < 0. {
                    return Err("Invalid lookahead distance");
                }
                *point = route
                    .sample_ahead(index as u32, distance, 0)?
                    .map(|p| [p[0], p[1], p[2]]);
            }
            Ok(points)
        })
    }

    /// Stable non-destructive broad phase over the last step's frozen poses.
    /// No collision response is applied in ghost racing.
    pub fn pairs(&self) -> impl Iterator<Item = (usize, usize, [f64; 3])> + '_ {
        let n = if self.field().progress.request == 0 {
            0
        } else {
            self.field().progress.frames.len()
        };
        grid_pairs(&self.field().progress.before[..n])
    }

    /// Events of the last committed frame, in authoritative order.
    pub fn gate_events(&self) -> &[GateEvent] {
        &self.field().progress.events
    }
    pub fn car_contact_enabled(&self) -> bool {
        self.field().progress.contacts.is_some()
    }
    /// Direct rooms opt into items after the shared time-attack grid is built.
    pub fn configure_item_start(
        &mut self,
        start: openkart_simulation::race_driver::StartBoost,
    ) -> core::Result<()> {
        self.configure_item_starts(&vec![start; self.field().progress.frames.len()])
    }
    pub fn configure_item_starts(
        &mut self,
        starts: &[openkart_simulation::race_driver::StartBoost],
    ) -> core::Result<()> {
        use openkart_simulation::app_runtime::Kernel;
        if starts.len() != self.field().progress.frames.len()
            || self.failed
            || self.field().progress.request != 0
        {
            return Err("Item start requires a fresh grid");
        }
        let (mut kernel, mut owners) = self.access.get_mut(&mut self.world);
        let (_, _, field) = owners
            .get_mut(self.owner)
            .map_err(|_| "Missing grid owner")?;
        for (binding, &start) in std::iter::once(self.primary)
            .chain(field.peers.iter().map(|p| p.0))
            .zip(starts)
        {
            kernel.with_vehicle(binding, |k| {
                k.physics(|p| {
                    start.write(p.values_mut());
                    Ok(())
                })
            })?;
        }
        Ok(())
    }
    pub fn enable_car_contact(&mut self) -> core::Result<()> {
        if self.failed || self.field().progress.request != 0 {
            return Err("Contact policy requires a fresh grid");
        }
        self.world
            .get_mut::<RaceField>(self.owner)
            .ok_or("Missing race field")?
            .progress
            .contacts = Some(Vec::new());
        Ok(())
    }
    pub fn contact_events(&self) -> &[ContactEvent] {
        self.field()
            .progress
            .contacts
            .as_deref()
            .unwrap_or_default()
    }
    pub fn finishers(&self) -> &[GateEvent] {
        &self.field().progress.finishers
    }
    pub fn all_finished(&self) -> bool {
        self.field().progress.finishers.len() == self.field().grid_slots.len()
    }

    pub fn expired_events(&self) -> &[u32] {
        self.field()
            .course
            .as_ref()
            .map_or(&[], GridCourse::expired)
    }

    pub fn physics_time(&self) -> Duration {
        self.physics
    }

    pub fn frames(&self) -> &[RolloutFrame] {
        self.field().frames()
    }

    pub fn team_nitro_pools(&self) -> Option<&[f32; 8]> {
        self.field()
            .progress
            .team_nitro
            .as_ref()
            .map(|team| &team.pools)
    }

    /// Speed rooms always use progress-based handling. Only teams share charges.
    pub fn enable_speed_rules(&mut self, teams: Option<&[u8]>) -> core::Result<()> {
        if self.failed || self.field().progress.request != 0 || self.field().progress.catch_up {
            return Err("Speed rules require a fresh grid");
        }
        let configured = teams
            .map(|ids| team_nitro::TeamNitro::new(ids, self.field().grid_slots.len()))
            .transpose()?;
        let (mut kernel, mut owners) = self.access.get_mut(&mut self.world);
        let (mut first, _, mut field) = owners
            .get_mut(self.owner)
            .map_err(|_| "Missing grid owner")?;
        if configured.is_some() {
            self.failed = true;
            let cars = std::iter::once((self.primary, &mut *first)).chain(
                field
                    .peers
                    .iter_mut()
                    .map(|(binding, life)| (*binding, life)),
            );
            for (binding, life) in cars {
                kernel.with_vehicle(binding, |k| {
                    life.driver
                        .as_mut()
                        .ok_or("Missing grid car")?
                        .with_kernel(k)
                        .enable_team_nitro()
                })?;
            }
            self.failed = false;
        }
        field.progress.team_nitro = configured;
        field.progress.catch_up = true;
        Ok(())
    }

    pub fn revision(&self) -> crate::engine_frame::Revision {
        self.world.get::<Frame>(self.owner).unwrap().revision()
    }

    /// A control is ordered between steps. It never bumps the world generation.
    pub fn reset(&mut self, index: usize) -> core::Result<bool> {
        if self.failed {
            return Err("Rebuild failed grid");
        }
        if index >= self.field().progress.frames.len() {
            return Err("Unknown grid car");
        }
        self.failed = true;
        let (mut kernel, mut owners) = self.access.get_mut(&mut self.world);
        let (mut first, _, mut field) = owners
            .get_mut(self.owner)
            .map_err(|_| "Missing grid owner")?;
        let (binding, life) = if index == 0 {
            (self.primary, &mut *first)
        } else {
            let (binding, life) = &mut field.peers[index - 1];
            (*binding, life)
        };
        let reset = kernel.with_vehicle(binding, |k| {
            let mut actions = vec![];
            let (mut state, driver) = resident::split(life)?;
            resident::reset(&mut state, &mut driver.with_kernel(k), true, &mut actions)?;
            Ok(!actions.is_empty())
        })?;
        if reset {
            field.reset_draft(&mut kernel, binding, index)?;
        }
        self.failed = false;
        Ok(reset)
    }

    /// Input order is already frozen by the host. Any failure after admission
    /// invalidates the whole grid, since physics columns may have changed.
    pub fn advance<'a>(
        &mut self,
        inputs: impl ExactSizeIterator<Item = &'a InputFrame> + Clone,
    ) -> core::Result<()> {
        self.advance_selected(inputs, [true; 8])
    }

    /// Inactive rows are terminal DNFs. Keep the shared clock alive even if
    /// the original driving owner drops out before its peers.
    pub fn advance_selected<'a>(
        &mut self,
        inputs: impl ExactSizeIterator<Item = &'a InputFrame> + Clone,
        active: [bool; 8],
    ) -> core::Result<()> {
        self.advance_item_interactions(inputs, active, |_, _, _, _| Vec::new())
    }

    /// Install an immutable item motion before the first step. Every kart samples
    /// the same source by age, so a checkpoint never needs external asset IDs.
    pub fn install_item_motion(
        &mut self,
        asset: &crate::resources::ResourceAsset,
    ) -> core::Result<u32> {
        if self.failed || self.field().progress.request != 0 {
            return Err("Item motion requires a fresh grid");
        }
        crate::asset_core_scene::compile(&asset.graph, &[])?.install(&mut self.world)
    }

    /// Ordered item effects are resolved after contacts, once per fixed step.
    /// The last argument describes the live hit state after accepted input edges.
    pub fn advance_item_interactions<'a>(
        &mut self,
        inputs: impl ExactSizeIterator<Item = &'a InputFrame> + Clone,
        active: [bool; 8],
        resolve: impl FnOnce(&[RolloutFrame], [bool; 8], usize, [bool; 8]) -> Vec<(usize, ItemReaction)>,
    ) -> core::Result<()> {
        self.advance_with_item_routes(inputs, active, |frames, eligible, offset, stunned, _| {
            Ok(resolve(frames, eligible, offset, stunned))
        })
    }

    /// Lookahead is valid only after all drivers and contacts have advanced.
    pub fn advance_with_item_routes<'a>(
        &mut self,
        inputs: impl ExactSizeIterator<Item = &'a InputFrame> + Clone,
        active: [bool; 8],
        resolve: impl FnOnce(
            &[RolloutFrame],
            [bool; 8],
            usize,
            [bool; 8],
            &mut dyn ItemCourse,
        ) -> core::Result<Vec<(usize, ItemReaction)>>,
    ) -> core::Result<()> {
        if self.failed {
            return Err("Rebuild failed grid");
        }
        let now = inputs.clone().next().ok_or("Empty grid input")?.now;
        if inputs.len() != self.field().progress.frames.len()
            || !now.is_finite()
            || inputs.clone().any(|input| input.now != now)
        {
            return Err("Incomplete or inconsistent grid input");
        }
        let request = self
            .field()
            .progress
            .request
            .checked_add(1)
            .ok_or("Grid step exhausted")?;
        self.world
            .get_mut::<Frame>(self.owner)
            .ok_or("Missing grid owner")?
            .admit(request)?;
        self.failed = true;
        let start = Instant::now();
        let primary = self
            .world
            .get::<Lifecycle>(self.owner)
            .ok_or("Missing grid owner")?;
        let position = primary.driver.as_ref().ok_or("Missing grid car")?.previous;
        if let Some((session, id, packet)) = &mut self.scene {
            packet[2] = now.max(0.);
            packet[32..35].copy_from_slice(&position);
            crate::asset_core_scene::access_with_scratch(
                &mut self.world,
                *session,
                *id,
                8,
                packet,
                &mut self.scene_scratch,
            )
            .map_err(|_| "Grid scene sample failed")?;
            #[cfg(feature = "test-fixtures")]
            {
                self.samples[0] += 1;
            }
        }
        let (mut kernel, mut owners) = self.access.get_mut(&mut self.world);
        let (mut first, mut transaction, mut field) = owners
            .get_mut(self.owner)
            .map_err(|_| "Missing grid owner")?;
        let revision = transaction.revision();
        field.advance(
            &mut first,
            &mut kernel,
            self.primary,
            inputs,
            active,
            resolve,
            #[cfg(feature = "test-fixtures")]
            &mut self.samples,
            #[cfg(feature = "test-fixtures")]
            &mut self.observed_samples,
        )?;
        self.physics = start.elapsed();
        transaction.seal_step(revision)?;
        transaction.finish_host()?;
        self.failed = false;
        Ok(())
    }
}

#[cfg(feature = "test-fixtures")]
impl StaticGrid {
    pub fn geometry_fixture(&mut self) -> (Option<u32>, u64) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        let mut query = self.world.query::<&core::physics::Geometry>();
        for geometry in query.iter(&self.world) {
            geometry.active_triangles().hash(&mut hash);
            for word in geometry.obstacle_state().iter().chain(geometry.vertices()) {
                word.to_bits().hash(&mut hash);
            }
        }
        (
            self.field().course.as_ref().and_then(GridCourse::road_time),
            hash.finish(),
        )
    }
    pub fn course_fixture(&self) -> [usize; 4] {
        self.field().course.as_ref().unwrap().capabilities()
    }
    pub fn zone_fixture(&self) -> Option<(u32, usize)> {
        self.field().course.as_ref()?.zone_contact(0)
    }
    /// Simulate a stale binding during the final car's turn.
    pub fn retire_last_fixture_car(&mut self) {
        let binding = self.field().peers.last().unwrap().0;
        assert!(core::release_vehicle(&mut self.world, binding));
    }
}

#[cfg(feature = "test-fixtures")]
impl StaticGrid {
    pub fn fixture_unverified_finish(&mut self) -> core::Result<()> {
        use openkart_simulation::app_runtime::Kernel;
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.route(|route| {
            let mut state = route.state(0)?;
            state[1] = 99.;
            route.replace_state(0, state)
        })
    }

    pub fn seed_event_fixture(&mut self) -> core::Result<()> {
        use openkart_simulation::app_runtime::Kernel;
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.route(|track| {
            track.buffer(5, 0, 0, 2, Some(&[0., 0.]))?;
            if track.event(2, 0) != 1 {
                return Err("Missing event");
            }
            Ok(())
        })
    }
}

#[cfg(feature = "test-fixtures")]
impl StaticGrid {
    pub fn catch_up_fixture(&mut self, index: usize) -> core::Result<[f64; 2]> {
        let binding = if index == 0 {
            self.primary
        } else {
            self.field().peers[index - 1].0
        };
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.physics_for(binding, |phase| Ok(phase.catch_up_scales()))
    }

    pub fn team_drift_fixture(
        &mut self,
        index: usize,
        pending: f64,
        slot: Option<f64>,
    ) -> core::Result<()> {
        let binding = if index == 0 {
            self.primary
        } else {
            self.field()
                .peers
                .get(index - 1)
                .ok_or("Unknown grid car")?
                .0
        };
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.physics_for(binding, |phase| {
            phase.team_drift_fixture(pending, slot);
            Ok(())
        })
    }

    pub fn team_duration_fixture(&mut self, index: usize) -> core::Result<(f64, Option<u32>)> {
        let binding = if index == 0 {
            self.primary
        } else {
            self.field()
                .peers
                .get(index - 1)
                .ok_or("Unknown grid car")?
                .0
        };
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.physics_for(binding, |phase| Ok(phase.team_duration_fixture()))
    }

    pub fn draft_scale_fixture(&mut self, index: usize) -> core::Result<f64> {
        let binding = if index == 0 {
            self.primary
        } else {
            self.field().peers[index - 1].0
        };
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.physics_for(binding, |phase| {
            Ok(phase.values()[openkart_simulation::peer_driving::DRAFT_SCALE])
        })
    }

    /// Set up a controlled encounter without altering route progress.
    pub fn contact_fixture(
        &mut self,
        index: usize,
        position: [f64; 3],
        velocity: [f64; 3],
    ) -> core::Result<()> {
        Self::place_car(
            &mut self.world,
            self.owner,
            &mut self.access,
            index,
            position,
            velocity,
        )
    }

    fn place_car(
        world: &mut World,
        owner: Entity,
        access: &mut Access,
        index: usize,
        position: [f64; 3],
        velocity: [f64; 3],
    ) -> core::Result<()> {
        use openkart_simulation::app_runtime::Kernel;
        let (mut kernel, mut owners) = access.get_mut(world);
        let (mut first, _, mut field) = owners.get_mut(owner).map_err(|_| "Missing grid owner")?;
        let (binding, life) = if index == 0 {
            (kernel.primary_vehicle()?, &mut *first)
        } else {
            let (binding, life) = &mut field.peers[index - 1];
            (*binding, life)
        };
        kernel.with_vehicle(binding, |k| {
            k.buffer(1, 0, 0, 0, 3, Some(&position))?;
            k.buffer(1, 0, 0, 3, 3, Some(&velocity))?;
            Ok(())
        })?;
        life.driver.as_mut().unwrap().previous = position;
        Ok(())
    }
}

impl RaceField {
    pub(crate) fn create(
        world: &mut World,
        owner: Entity,
        positions: &[[f64; 3]],
        grid_slots: &[u8],
        slots: usize,
        has_scene: bool,
        vehicles: Vec<GridVehicle>,
    ) -> Result<Self, RuntimeError> {
        let life = world.get::<Lifecycle>(owner).ok_or("Missing race owner")?;
        let clock = life.clock.clone();
        let template = life.driver.as_ref().ok_or("Missing grid driver")?.clone();
        if template.needs_course_scene() && !has_scene {
            return Err(error("Missing grid course scene"));
        }
        let mut capacities = vec![slots; grid_slots.len()];
        for (capacity, v) in capacities[1..].iter_mut().zip(&vehicles) {
            *capacity = v.slots;
        }
        let vehicles = vehicles.into_iter().map(|v| v.vehicle).collect();
        let peers = template
            .fork_grid_with(world, positions, vehicles)?
            .into_iter()
            .map(|(binding, driver)| {
                let mut life = Lifecycle::new(None, true);
                life.clock = clock.clone();
                life.driver = Some(driver);
                (binding, life)
            })
            .collect();
        let mut course = if !positions.is_empty() && has_scene {
            let mut first = world
                .get_mut::<Lifecycle>(owner)
                .ok_or("Missing grid owner")?;
            Some(GridCourse::take(
                first.driver.as_mut().ok_or("Missing grid driver")?,
                positions.len() + 1,
            ))
        } else {
            None
        };
        if let Some(course) = &mut course {
            course.bind(world)?;
        }

        Ok(Self::with_drivers(grid_slots, peers, capacities, course))
    }

    fn with_drivers(
        grid_slots: &[u8],
        peers: Vec<(core::VehicleBinding, Lifecycle)>,
        slots: Vec<usize>,
        course: Option<GridCourse>,
    ) -> Self {
        Self {
            progress: FieldProgress {
                drafts: if grid_slots.len() > 1 {
                    vec![draft::Car::default(); grid_slots.len()]
                } else {
                    Vec::new()
                },
                team_nitro: None,
                catch_up: false,
                contacts: None,
                events: Vec::new(),
                finishers: Vec::with_capacity(grid_slots.len()),
                frames: vec![RolloutFrame::default(); grid_slots.len()],
                request: 0,
                pose_origins: [0; 8],
                before: [[0.; 3]; 8],
            },
            pending: Vec::new(),
            #[cfg(feature = "desktop")]
            actors: Vec::new(),
            grid_slots: grid_slots.to_vec(),
            peers,
            slots,
            course,
            staging: vec![RolloutFrame::default(); grid_slots.len()],
        }
    }

    fn advance<'a, 'w, 's>(
        &mut self,
        first: &mut Lifecycle,
        kernel: &mut core::KernelParams<'w, 's>,
        primary: core::VehicleBinding,
        inputs: impl Iterator<Item = &'a InputFrame> + Clone,
        active: [bool; 8],
        resolve: impl FnOnce(
            &[RolloutFrame],
            [bool; 8],
            usize,
            [bool; 8],
            &mut dyn ItemCourse,
        ) -> core::Result<Vec<(usize, ItemReaction)>>,
        #[cfg(feature = "test-fixtures")] samples: &mut [u32; 3],
        #[cfg(feature = "test-fixtures")] observed_samples: &mut [[u32; 3]; 8],
    ) -> core::Result<Option<FrameResult>> {
        let request = self
            .progress
            .request
            .checked_add(1)
            .ok_or("Race step exhausted")?;
        let primary_input = inputs.clone().next().ok_or("Empty race input")?;
        let mut native = None;
        let mut before = [[0.; 3]; 8];
        for (dst, life) in before
            .iter_mut()
            .zip(std::iter::once(&*first).chain(self.peers.iter().map(|p| &p.1)))
        {
            *dst = life.driver.as_ref().ok_or("Missing grid car")?.previous;
        }
        let sample = resident::WorldStep::sample(&mut first.clock, primary_input.now)?;
        if let Some(course) = &mut self.course {
            course.sample(kernel, sample.effective)?;
            #[cfg(feature = "test-fixtures")]
            {
                samples[1] += 1;
            }
        }
        // Sample the same committed route state for every car. No car reads a
        // leader that has already advanced through this tick.
        let racing =
            |i: usize, f: &RolloutFrame| active[i] && f.phase == 2 && f.finish_ms.is_none();
        let leader = if self.progress.catch_up {
            self.progress
                .frames
                .iter()
                .enumerate()
                .filter(|(i, f)| racing(*i, f))
                .map(|(_, f)| f.continuous_distance)
                .filter(|d| d.is_finite())
                .reduce(f64::max)
        } else {
            None
        };
        let drafts = if self.progress.drafts.is_empty() {
            None
        } else {
            let drivers = std::iter::once((primary, &*first))
                .chain(self.peers.iter().map(|(binding, life)| (*binding, life)))
                .zip(&self.progress.frames)
                .enumerate()
                .map(|(i, ((binding, life), prior))| {
                    let eligible = active[i]
                        && prior.finish_ms.is_none()
                        && life
                            .driver
                            .as_ref()
                            .is_some_and(|driver| driver.reset_phase == 0.);
                    (binding, eligible)
                });
            Some(draft::advance(
                &mut self.progress.drafts,
                kernel,
                drivers,
                core::number_word(sample.effective),
            )?)
        };
        let cars = std::iter::once((primary, &mut *first)).chain(
            self.peers
                .iter_mut()
                .map(|(binding, life)| (*binding, life)),
        );
        let mut events = Vec::new();
        let mut receivers = [false; 8];
        let mut stunned = [false; 8];
        let mut team_charges = self.progress.team_nitro.as_ref().map(|_| [0.; 8]);
        let mut bodies: [Option<contact::Snapshot>; 8] = std::array::from_fn(|_| None);
        for (i, ((((binding, life), input), prior), output)) in cars
            .zip(inputs)
            .zip(&self.progress.frames)
            .zip(&mut self.staging)
            .enumerate()
        {
            if let Some(outputs) = &drafts {
                kernel.physics_for(binding, |phase| {
                    phase.set_draft_scale(outputs[i].scale);
                    if self.progress.catch_up {
                        let target = leader.filter(|_| racing(i, prior));
                        let factors =
                            openkart_rules::catch_up::catch_up(prior.continuous_distance, target);
                        // Charging duration has its own policy and stays at the vehicle default.
                        phase.set_catch_up(factors.drag, factors.steering);
                    }
                    Ok(())
                })?;
            }
            if !active[i] {
                *output = *prior;
                output.draft = Default::default();
                continue;
            }
            *output = kernel.with_vehicle(binding, |k| {
                if let Some(course) = &self.course {
                    let driver = life.driver.as_mut().ok_or("Missing grid car")?;
                    course.prepare(k, driver)?;
                    #[cfg(feature = "test-fixtures")]
                    {
                        observed_samples[driver.actor as usize] = *samples;
                    }
                }
                let driver = life.driver.as_ref().ok_or("Missing grid car")?;
                let eligible =
                    prior.finish_ms.is_none() && driver.interaction && driver.reset_phase == 0.;
                let revision = driver.pose_revision;
                let result = resident::advance(life, k, input, &sample)?;
                let driver = life.driver.as_mut().ok_or("Missing grid car")?;
                let mut rider = RiderPose::capture(driver, result.time as u32);
                // A reused driver keeps a lifetime counter to invalidate the local
                // model cache. Expose only pose changes within this race on the wire.
                if prior.rider.is_none() {
                    self.progress.pose_origins[i] = revision;
                }
                rider.pose_revision = rider
                    .pose_revision
                    .checked_sub(self.progress.pose_origins[i])
                    .ok_or("Driver pose revision moved backwards")?;
                // The local renderer consumes the driver's one-shot motion.
                // Retain the event in the committed frame for a late observer.
                if rider.finish_motion == 0 && prior.finish_ms.is_some() {
                    if let Some(previous) = prior.rider {
                        rider.finish_motion = previous.finish_motion;
                    }
                }
                let frame = RolloutFrame::project(
                    &result,
                    k.observation()?,
                    (driver.camera_mode, rider),
                    self.slots[i],
                    prior.wrong_way,
                );
                if let Some(charges) = &mut team_charges {
                    let charge = driver.with_kernel(k).consume_team_charge()?;
                    if eligible
                        && frame.phase == 2
                        && frame.finish_ms.is_none()
                        && !frame.reset_kart_action
                        && driver.reset_phase == 0.
                    {
                        charges[i] = charge;
                    }
                }
                if i == 0 {
                    native = Some(result);
                }
                if eligible
                    && frame.phase >= 2
                    && !frame.reset_kart_action
                    && driver.interaction
                    && driver.reset_phase == 0.
                    && driver.pose_revision == revision
                {
                    receivers[i] = frame.finish_ms.is_none();
                    stunned[i] = driver.item_stunned();
                    if !stunned[i] && self.progress.contacts.is_some() {
                        bodies[i] = Some(contact::Snapshot::read(&mut driver.with_kernel(k))?);
                    }
                }
                Ok(frame)
            })?;
            if let Some(outputs) = &drafts {
                output.draft = outputs[i];
            }
            if prior.finish_ms.is_none() {
                let driver = life.driver.as_ref().ok_or("Missing grid car")?;
                finish::collect(
                    &mut events,
                    request - 1,
                    self.grid_slots[i],
                    driver.gate_passes(),
                    output.finish_ms.is_some(),
                )?;
            }
        }
        if let (Some(teams), Some(charges)) = (&mut self.progress.team_nitro, team_charges) {
            let cars = std::iter::once((primary, &mut *first))
                .chain(
                    self.peers
                        .iter_mut()
                        .map(|(binding, life)| (*binding, life)),
                )
                .zip(&self.staging)
                .enumerate()
                .map(|(i, ((binding, life), frame))| {
                    (
                        binding,
                        active[i] && frame.phase == 2 && frame.finish_ms.is_none(),
                        life,
                    )
                });
            teams.publish(kernel, cars, charges)?;
        }
        let mut contact_sources = None;
        if let Some(contacts) = &mut self.progress.contacts {
            let (changes, hits) = contact::solve(
                &bodies[..self.staging.len()],
                &self.grid_slots,
                request - 1,
                events.len(),
            );
            for (i, (binding, life)) in std::iter::once((primary, &mut *first))
                .chain(self.peers.iter_mut().map(|(b, l)| (*b, l)))
                .enumerate()
            {
                if bodies[i].is_some() {
                    kernel.with_vehicle(binding, |k| {
                        changes[i].apply(
                            &mut life
                                .driver
                                .as_mut()
                                .ok_or("Missing grid car")?
                                .with_kernel(k),
                            &mut self.staging[i],
                        )
                    })?;
                }
            }
            contact_sources = Some(changes.map(|c| c.sources));
            *contacts = hits;
        }
        let commands = resolve(
            &self.staging,
            receivers,
            events.len() + self.progress.contacts.as_ref().map_or(0, Vec::len),
            stunned,
            &mut ItemSampler {
                contact_sources,
                kernel,
                primary,
                peers: &self.peers,
            },
        )?;
        for (i, command) in commands {
            let frame = self.staging.get_mut(i).ok_or("Unknown item recipient")?;
            if !receivers[i] {
                continue;
            }
            let (binding, life) = if i == 0 {
                (primary, &mut *first)
            } else {
                let (binding, life) = &mut self.peers[i - 1];
                (*binding, life)
            };
            kernel.with_vehicle(binding, |k| {
                let driver = life.driver.as_mut().ok_or("Missing grid car")?;
                driver.with_kernel(k).item_reaction(command)?;
                let physics = k.observation()?;
                let values = physics.numbers();
                frame.position.copy_from_slice(&values[..3]);
                frame.velocity.copy_from_slice(&values[3..6]);
                frame.drifting = physics.driving_events().0;
                frame.wheel_contact = values[222] != 0.;
                frame.booster_state = values[32 + 35] as u32;
                frame.motion = Some(crate::KartMotion::capture(values, physics.flags()));
                if let Some(rider) = &mut frame.rider {
                    *rider = RiderPose {
                        pose_revision: rider.pose_revision,
                        finish_motion: rider.finish_motion,
                        ..RiderPose::capture(driver, frame.time_ms as u32)
                    };
                }
                Ok(())
            })?;
        }
        if let Some(course) = &mut self.course {
            let mut after = [[0.; 3]; 8];
            let count = self.staging.len();
            for (position, frame) in after.iter_mut().zip(&self.staging) {
                *position = frame.position;
            }
            // Keep stable obstacle snapshot slots without letting a DNF's
            // frozen location drive proximity decisions for active racers.
            if let Some(i) = active[..count].iter().position(|&live| live) {
                for j in 0..count {
                    if !active[j] {
                        before[j] = before[i];
                        after[j] = after[i];
                    }
                }
            }
            course.publish(
                kernel,
                core::number_word(sample.effective),
                &before[..count],
                &after[..count],
            )?;
            if course.has_zones() {
                for probe in [false, true] {
                    for (index, (binding, life)) in std::iter::once((primary, &mut *first))
                        .chain(self.peers.iter_mut().map(|(b, l)| (*b, l)))
                        .enumerate()
                    {
                        // Keep timers for previous recipients, skip new contacts.
                        if probe && !active[index] {
                            continue;
                        }
                        kernel.with_vehicle(binding, |k| {
                            course.zones(
                                k,
                                life.driver.as_mut().ok_or("Missing grid car")?,
                                sample.effective,
                                probe,
                            )
                        })?;
                    }
                }
            }
            #[cfg(feature = "test-fixtures")]
            {
                samples[2] += 1;
            }
        }
        self.progress.events = events;
        finish::rank(&mut self.progress.events, &mut self.progress.finishers);
        std::mem::swap(&mut self.progress.frames, &mut self.staging);
        self.progress.before = before;
        self.progress.request = request;
        Ok(native)
    }
}

impl Default for RaceField {
    fn default() -> Self {
        Self::with_drivers(&[0], Vec::new(), vec![0], None)
    }
}

impl RaceField {
    pub(crate) fn set_slot_count(&mut self, count: usize) {
        self.slots[0] = count;
    }

    pub(crate) fn frames(&self) -> &[RolloutFrame] {
        &self.progress.frames
    }

    pub(super) fn primary_frame(&mut self) -> &mut RolloutFrame {
        &mut self.progress.frames[0]
    }

    pub(super) fn reset_draft(
        &mut self,
        kernel: &mut core::KernelParams<'_, '_>,
        binding: core::VehicleBinding,
        index: usize,
    ) -> core::Result<()> {
        if let Some(car) = self.progress.drafts.get_mut(index) {
            kernel.physics_for(binding, |phase| {
                phase.set_draft_scale(1.);
                Ok(())
            })?;
            *car = draft::Car::default();
            self.progress.frames[index].draft = Default::default();
        }
        Ok(())
    }

    // Native hosts supply one local frame plus the frozen inputs of the
    // other participants. The primary retains its original presentation
    // result, including recording, camera, HUD, audio and scripted effects.
    pub(super) fn drive<'w, 's>(
        &mut self,
        first: &mut Lifecycle,
        kernel: &mut core::KernelParams<'w, 's>,
        input: &InputFrame,
    ) -> core::Result<FrameResult> {
        if self.pending.len() != self.peers.len() || self.pending.iter().any(|v| v.now != input.now)
        {
            return Err("Missing or stale peer input");
        }
        let primary = kernel.primary_vehicle()?;
        let mut pending = std::mem::take(&mut self.pending);
        let result = self.advance(
            first,
            kernel,
            primary,
            std::iter::once(input).chain(pending.iter()),
            [true; 8],
            |_, _, _, _, _| Ok(Vec::new()),
            #[cfg(feature = "test-fixtures")]
            &mut [0; 3],
            #[cfg(feature = "test-fixtures")]
            &mut [[0; 3]; 8],
        );
        pending.clear();
        self.pending = pending;
        let result = result?.ok_or("Missing primary driver")?;
        #[cfg(feature = "desktop")]
        {
            self.actors.clear();
            for (binding, life) in &mut self.peers {
                let pose = super::driver_presentation(life, result.time as u32)
                    .ok_or("Missing driver pose")?;
                self.actors.push(kernel.with_vehicle(*binding, |k| {
                    crate::world_scene::view_prepare::driver_actor(k.observation()?, &pose)
                        .map_err(|_| "Invalid driver pose")
                })?);
            }
        }
        Ok(result)
    }

    #[cfg(feature = "test-fixtures")]
    pub(crate) fn contact_fixture(
        world: &mut World,
        session: u32,
        race: u32,
        index: usize,
        position: [f64; 3],
        velocity: [f64; 3],
    ) -> Result<(), RuntimeError> {
        let owner = validate_frame_owner(world, session, race)?;
        let mut access = SystemState::new(world);
        StaticGrid::place_car(world, owner, &mut access, index, position, velocity)?;
        Ok(())
    }

    pub(crate) fn enable_car_contact(
        world: &mut World,
        session: u32,
        race: u32,
    ) -> Result<(), RuntimeError> {
        let owner = validate_frame_owner(world, session, race)?;
        let mut field = world.get_mut::<Self>(owner).ok_or("Missing race field")?;
        if field.peers.is_empty() || field.progress.request != 0 {
            return Err(error("Contact policy requires a fresh multiplayer grid"));
        }
        field.progress.contacts = Some(Vec::new());
        Ok(())
    }

    pub(crate) fn attach(
        world: &mut World,
        session: u32,
        race: u32,
        positions: &[[f64; 3]],
        slots: &[u8],
        has_scene: bool,
    ) -> Result<(), RuntimeError> {
        Self::attach_vehicles(
            world,
            session,
            race,
            positions,
            slots,
            has_scene,
            Vec::new(),
        )
    }
    pub(crate) fn attach_vehicles(
        world: &mut World,
        session: u32,
        race: u32,
        positions: &[[f64; 3]],
        slots: &[u8],
        has_scene: bool,
        vehicles: Vec<GridVehicle>,
    ) -> Result<(), RuntimeError> {
        let owner = validate_frame_owner(world, session, race)?;
        let life = world.get::<Lifecycle>(owner).ok_or("Missing race owner")?;
        let field = world.get::<Self>(owner).ok_or("Missing race field")?;
        if positions.len() > 7
            || slots.len() != positions.len() + 1
            || slots.windows(2).any(|p| p[0] >= p[1])
            || !field.peers.is_empty()
            || field.progress.request != 0
            || world.get::<DrivingClaim>(owner).is_none()
            || life.clock.origin.is_some()
            || !life.is_ordinary_solo()
        {
            return Err(error("Expected fresh race and ordered starting slots"));
        }
        let count = crate::race_frame::training_slots(world, session, race, 0)?;
        let field = Self::create(world, owner, positions, slots, count, has_scene, vehicles)?;
        world.entity_mut(owner).insert(field);
        Ok(())
    }

    pub(crate) fn queue(
        world: &mut World,
        session: u32,
        race: u32,
        inputs: &[InputFrame],
    ) -> Result<(), RuntimeError> {
        let owner = validate_frame_owner(world, session, race)?;
        let mut field = world.get_mut::<Self>(owner).ok_or("Missing race field")?;
        if inputs.len() != field.peers.len()
            || !field.pending.is_empty()
            || inputs
                .iter()
                .any(|v| !v.now.is_finite() || v.now != inputs[0].now)
        {
            return Err(error("Expected one input per peer"));
        }
        field.pending.extend_from_slice(inputs);
        Ok(())
    }

    /// Read accepted gate ranks in roster order, including non-contiguous slots.
    pub(crate) fn ranks(
        world: &World,
        session: u32,
        race: u32,
    ) -> Result<Vec<Option<u8>>, RuntimeError> {
        let owner = validate_frame_owner(world, session, race)?;
        let field = world.get::<Self>(owner).ok_or("Missing race field")?;
        Ok(field
            .grid_slots
            .iter()
            .map(|slot| {
                field
                    .progress
                    .finishers
                    .iter()
                    .find(|e| e.slot == *slot)
                    .and_then(|e| e.rank)
            })
            .collect())
    }

    pub(crate) fn snapshot(
        world: &World,
        session: u32,
        race: u32,
    ) -> Result<Vec<RolloutFrame>, RuntimeError> {
        let owner = validate_frame_owner(world, session, race)?;
        let field = world.get::<Self>(owner).ok_or("Missing race field")?;
        Ok(field.progress.frames.clone())
    }
}

impl RaceField {
    /// Use the last committed field for both the menu and its transition.
    pub(crate) fn has_unfinished_field(&self) -> bool {
        // A quick resume and pause can occur between two simulation
        // steps, when the last committed poses still have the paused phase.
        !self.peers.is_empty() && self.progress.frames.iter().any(|f| f.finish_ms.is_none())
    }

    pub(super) fn control_peers(
        &mut self,
        kernel: &mut core::KernelParams<'_, '_>,
        control: &ControlFrame,
        field_running: bool,
    ) -> Result<(), RuntimeError> {
        // Checkpoint resets are personal. Pause, focus loss and restarting a
        // local race affect every driver's own input and lifecycle state.
        if matches!(
            control.kind,
            ControlKind::Pause | ControlKind::Cancel | ControlKind::Restart
        ) {
            for (binding, life) in &mut self.peers {
                kernel.with_vehicle(*binding, |k| {
                    Ok(resident::control(life, k, control, field_running))
                })??;
            }
            self.pending.clear();
        }
        if control.kind == ControlKind::Restart {
            self.progress.drafts.fill(draft::Car::default());
            if let Some(team) = &mut self.progress.team_nitro {
                team.pools.fill(0.);
            }
            self.progress.request = 0;
            self.progress.events.clear();
            self.progress.finishers.clear();
            if let Some(contacts) = &mut self.progress.contacts {
                contacts.clear();
            }
            self.progress.frames.fill(RolloutFrame::default());
            self.progress.pose_origins = [0; 8];
            self.progress.before = [[0.; 3]; 8];
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn dashboard_and_audio_read_only_the_committed_driver_in_this_race() {
    use crate::{
        race_lifecycle as life,
        race_slipstream::{audio_draft, DraftRead},
    };
    let mut world = World::new();
    world.init_resource::<crate::simulation::Owner>();
    world.init_resource::<life::Sessions>();
    let session = crate::simulation::begin(&mut world).unwrap();
    let race = life::create(&mut world, session, &[], true).unwrap();
    let owner = life::race_entity(&world, session, race).unwrap();
    let mut access = bevy::ecs::system::SystemState::<DraftRead>::new(&mut world);
    for (scale, charging, hud_active) in [(1.1, true, false), (1., false, true), (1., false, false)]
    {
        let draft = openkart_rules::slipstream::Output {
            scale,
            charging,
            hud_active,
        };
        world
            .get_mut::<RaceField>(owner)
            .unwrap()
            .primary_frame()
            .draft = draft;
        let read = access.get(&world);
        assert_eq!(read.draft_output(session, race), draft);
        assert!(read.draft_output(session + 1, race).is_idle());
        assert!(read.draft_output(session, race + 1).is_idle());
        assert_eq!(audio_draft(&world, session, race), (charging, hud_active));
        assert_eq!(audio_draft(&world, session + 1, race), (false, false));
        assert_eq!(audio_draft(&world, session, race + 1), (false, false));
    }
    life::clear(&mut world);
    assert!(access.get(&world).draft_output(session, race).is_idle());
    assert_eq!(audio_draft(&world, session, race), (false, false));
}
