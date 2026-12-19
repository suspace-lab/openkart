//! Borrow the authoritative fleet component and its registered dependencies.
//! No fleet or integration owner leaves its ECS storage during a frame.
use super::*;

#[derive(SystemParam)]
pub struct FleetParams<'w, 's> {
    pub(super) world: WorldId,
    pub(super) owners: ResMut<'w, Owners>,
    pub(super) fleets: Query<'w, 's, &'static mut FleetState>,
    routes: Query<'w, 's, &'static mut RouteState>,
    pub(super) policies: Query<'w, 's, &'static mut PolicyState>,
    pub(super) senders: Query<'w, 's, &'static mut SenderState>,
    session: Option<Res<'w, crate::simulation::Owner>>,
}
/// A simulation system declares the shared replay table only once. Fleet
/// collision and ghost-route methods borrow distinct state components from it.
pub type ReplayParams<'w, 's> = FleetParams<'w, 's>;
pub struct FleetFrame<'a> {
    fleet: Mut<'a, FleetState>,
    entries: &'a mut BTreeMap<u32, Owner>,
}
impl FleetParams<'_, '_> {
    fn active_session(&self) -> Option<u32> {
        self.session
            .as_ref()
            .filter(|s| s.active)
            .map(|s| s.generation)
    }
    fn route_handle(&self, id: u32) -> Result<RouteHandle, &'static str> {
        match self.owners.entries.get(&id) {
            Some(Owner::Routes(handle)) if handle.world == self.world => Ok(*handle),
            Some(_) => Err("Foreign native ghost route"),
            None => Err("Released native ghost route"),
        }
    }
    pub fn route_pose(&self, id: u32) -> Option<[f64; 3]> {
        let handle = self.route_handle(id).ok()?;
        let state = self.routes.get(handle.entity).ok()?;
        (state.id == id && state.world == self.world)
            .then(|| state.route.position())
            .flatten()
    }
    pub fn route_state<K: openkart_simulation::app_runtime::Kernel>(
        &mut self,
        id: u32,
        kernel: &mut K,
    ) -> Option<[f64; 9]> {
        let handle = self.route_handle(id).ok()?;
        if self.active_session() != Some(handle.session) {
            return None;
        }
        let state = self.routes.get(handle.entity).ok()?;
        if state.id != id || state.world != self.world {
            return None;
        }
        kernel.route(|phase| phase.replay_state(handle.actor)).ok()
    }
    pub fn advance_route<K: openkart_simulation::app_runtime::Kernel>(
        &mut self,
        id: u32,
        time: f64,
        kernel: &mut K,
    ) -> Result<[f64; 9], RuntimeError> {
        self.with_route(id, kernel, |route, playback, active, kernel| {
            let state = route.advance_playback(kernel, playback, active, Some(time))?;
            if !state.route.into_iter().all(f64::is_finite) {
                return Err(error("Invalid remote motion snapshot"));
            }
            Ok(state.route)
        })
    }
    pub(crate) fn route_command<K: openkart_simulation::app_runtime::Kernel>(
        &mut self,
        id: u32,
        op: u32,
        args: &[f64],
        text: &str,
        kernel: &mut K,
    ) -> Result<Value, RuntimeError> {
        self.with_route(id, kernel, |route, playback, active, kernel| {
            route.command(kernel, playback, active, op, args, text)
        })
    }
    fn with_route<K: openkart_simulation::app_runtime::Kernel, R>(
        &mut self,
        id: u32,
        kernel: &mut K,
        run: impl FnOnce(
            &mut routes::Routes,
            &mut Playback<'_>,
            Option<u32>,
            &mut K,
        ) -> Result<R, String>,
    ) -> Result<R, RuntimeError> {
        let handle = self.route_handle(id).map_err(RuntimeError::message)?;
        let active = self.active_session();
        let mut state = self
            .routes
            .get_mut(handle.entity)
            .map_err(|_| RuntimeError::message("Released native ghost route"))?;
        if state.id != id || state.world != self.world {
            return Err(RuntimeError::message("Foreign native ghost route"));
        }
        let owners = &mut *self.owners;
        let mut playback = Playback {
            entries: &mut owners.entries,
            sources: &owners.sources,
        };
        run(&mut state.route, &mut playback, active, kernel).map_err(|e| RuntimeError::message(&e))
    }
    fn try_frame(&mut self, id: u32, validate: bool) -> Result<FleetFrame<'_>, &'static str> {
        let handle = match self.owners.entries.get(&id) {
            Some(Owner::Events(handle)) if handle.world == self.world => *handle,
            _ => return Err("Released frame fleet"),
        };
        let fleet = self
            .fleets
            .get_mut(handle.entity)
            .map_err(|_| "Released frame fleet")?;
        if fleet.id != id || fleet.world != self.world {
            return Err("Foreign frame fleet");
        }
        if validate
            && fleet.events.dependent_ids().iter().any(|id| {
                !matches!(
                    self.owners.entries.get(id),
                    Some(Owner::Remote(_) | Owner::Scale(_) | Owner::Cadence(_))
                )
            })
        {
            return Err("Released frame fleet dependency");
        }
        Ok(FleetFrame {
            fleet,
            entries: &mut self.owners.entries,
        })
    }
    pub fn frame(&mut self, id: u32) -> Result<FleetFrame<'_>, RuntimeError> {
        self.try_frame(id, true).map_err(RuntimeError::message)
    }
    pub(crate) fn presentation<K: openkart_simulation::app_runtime::Kernel>(
        &mut self,
        id: u32,
        args: &[f64],
        text: &str,
        kernel: &mut K,
    ) -> Result<Value, RuntimeError> {
        if !matches!(args.len(), 1 | 4) || args.iter().any(|v| !v.is_finite()) {
            return Err(RuntimeError::message("Native fleet display frame"));
        }
        let config =
            remote::DisplayOptions::from_wire(&input(text).map_err(|e| RuntimeError::message(&e))?);
        let local = if args.len() == 4 {
            args[1..4].try_into().unwrap()
        } else {
            kernel
                .physics(|phase| Ok(phase.body().position))
                .map_err(RuntimeError::message)?
        };
        let mut frame = self.frame(id)?;
        let FleetFrame { fleet, entries } = &mut frame;
        for peer in fleet.events.peers() {
            let Some(Owner::Remote(remote)) = entries.get_mut(&peer.motion) else {
                return Err(RuntimeError::message("Released fleet display dependency"));
            };
            if fleet.events.departed_for_motion(peer.motion) {
                remote.clear_display();
                continue;
            }
            remote
                .prepare_display(
                    args[0],
                    Some(local),
                    peer.reset,
                    &peer.footprint,
                    &config,
                    kernel,
                )
                .map_err(|e| RuntimeError::message(&e))?;
        }
        Ok(Value::Null)
    }
    pub(super) fn receive(
        &mut self,
        id: u32,
        time: f64,
        packet: &codec::MotionPacket,
    ) -> Result<Value, RuntimeError> {
        let frame = self.try_frame(id, false).map_err(RuntimeError::message)?;
        frame
            .fleet
            .into_inner()
            .events
            .receive_packet(
                &mut DependencyAccess {
                    entries: frame.entries,
                    giants: &BTreeMap::new(),
                },
                packet,
                time,
            )
            .map(|reply| json!(reply))
            .map_err(|error| RuntimeError::message(&error))
    }

    pub(super) fn magnet_rows(
        &mut self,
        id: u32,
        time: f64,
    ) -> Result<Vec<MagnetRankRow>, RuntimeError> {
        let frame = self.try_frame(id, false).map_err(RuntimeError::message)?;
        frame
            .fleet
            .events
            .fresh_rows(
                &DependencyAccess {
                    entries: frame.entries,
                    giants: &BTreeMap::new(),
                },
                time,
            )
            .map(|rows| {
                rows.into_iter()
                    .map(events::FreshRow::into_magnet)
                    .collect()
            })
            .map_err(|error| RuntimeError::message(&error))
    }

    pub(crate) fn command(
        &mut self,
        id: u32,
        op: u32,
        args: &[f64],
        text: &str,
        giants: &BTreeMap<u32, [f64; 3]>,
    ) -> Result<Value, RuntimeError> {
        // General ingress preserves per-command validation, rather than eagerly
        // requiring every dependency that a later simulation frame may touch.
        let mut frame = self.try_frame(id, false).map_err(RuntimeError::message)?;
        frame
            .command(op, args, text, giants)
            .map_err(|e| RuntimeError::message(&e))
    }
}

struct Playback<'a> {
    entries: &'a mut BTreeMap<u32, Owner>,
    sources: &'a BTreeMap<u32, SourceLink>,
}
impl routes::PlaybackAccess for Playback<'_> {
    fn source_stamps(&self, id: u32) -> Result<Vec<f64>, String> {
        let lead = self
            .sources
            .get(&id)
            .ok_or_else(|| error("Native replay route requires resident source"))?
            .lead;
        let Some(Owner::Ghost(ghost)) = self.entries.get(&id) else {
            return Err(error("Native replay route requires resident playback"));
        };
        Ok(ghost
            .route_stamps(f64::NEG_INFINITY, f64::INFINITY)
            .into_iter()
            .flat_map(|stamp| [stamp[0] + lead, stamp[1], stamp[2], stamp[3]])
            .collect())
    }
    fn route_stamps(&self, id: u32, from: f64, to: f64) -> Result<Vec<[f64; 9]>, String> {
        match self.entries.get(&id) {
            Some(Owner::Ghost(ghost)) => Ok(ghost.route_stamps(from, to)),
            _ => Err(error("Native ghost route requires same-App playback")),
        }
    }
    fn sample_position(&mut self, id: u32, time: f64) -> Result<[f64; 3], String> {
        match self.entries.get_mut(&id) {
            Some(Owner::Ghost(ghost)) => ghost.sample_position(time),
            _ => Err(error("Native ghost route requires same-App playback")),
        }
    }
}

struct DependencyAccess<'a> {
    entries: &'a mut BTreeMap<u32, Owner>,
    giants: &'a BTreeMap<u32, [f64; 3]>,
}
impl events::Access for DependencyAccess<'_> {
    fn remote(&self, id: u32) -> Result<&remote::Remote, String> {
        match self.entries.get(&id) {
            Some(Owner::Remote(owner)) => Ok(owner),
            Some(_) => Err(error("Foreign resident remote owner")),
            None => Err(error("Released resident remote owner")),
        }
    }
    fn visual_scale(&self, id: u32) -> Result<[f64; 3], String> {
        match self.entries.get(&id) {
            Some(Owner::Scale(owner)) => Ok(owner.visual()),
            Some(_) => Err(error("Foreign resident remote owner")),
            None => Err(error("Released resident remote owner")),
        }
    }
    fn observation_sample(
        &mut self,
        id: u32,
        time: f64,
    ) -> Result<Option<super::observation::Sample>, String> {
        match self.entries.get_mut(&id) {
            Some(Owner::Observation(owner)) => owner
                .sample_frame(time, false)
                .map(|sample| sample.cloned()),
            Some(_) => Err(error("Foreign resident remote owner")),
            None => Err(error("Released resident remote owner")),
        }
    }
    fn observation_display(
        &mut self,
        id: u32,
        state: Option<&control::IncomingState>,
    ) -> Result<Option<control::PublishedPresentation>, String> {
        match self.entries.get_mut(&id) {
            Some(Owner::Control(control::Control::Incoming(owner))) => {
                if let Some(state) = state {
                    owner.receive_state(state.clone());
                }
                Ok(owner.publish_motion())
            }
            Some(_) => Err(error("Foreign resident remote owner")),
            None => Err(error("Released resident remote owner")),
        }
    }
    fn contact_scale(&self, id: u32, player: &str, roundtrip: Option<f64>) -> Result<f64, String> {
        match self.entries.get(&id) {
            Some(Owner::Cadence(owner)) => Ok(owner.contact_scale(player, roundtrip)),
            Some(_) => Err(error("Foreign resident remote owner")),
            None => Err(error("Released resident remote owner")),
        }
    }
    fn apply_update(&mut self, update: events::FleetUpdate) -> Result<(), String> {
        use events::FleetUpdate;
        match update {
            FleetUpdate::Motion {
                owner,
                locked,
                bypass,
                time,
            } => match self.entries.get_mut(&owner) {
                Some(Owner::Remote(owner)) => owner.advance_frame(time.trunc(), locked, bypass),
                Some(_) => Err(error("Foreign resident remote owner")),
                None => Err(error("Released resident remote owner")),
            },
            FleetUpdate::ScaleClock { owner, time } => match self.entries.get_mut(&owner) {
                Some(Owner::Scale(owner)) => {
                    owner.update(time);
                    Ok(())
                }
                Some(_) => Err(error("Foreign resident remote owner")),
                None => Err(error("Released resident remote owner")),
            },
            FleetUpdate::ScaleEffect {
                owner,
                effect,
                time,
            } => match self.entries.get_mut(&owner) {
                Some(Owner::Scale(owner)) => {
                    owner.receive(effect, time);
                    Ok(())
                }
                _ => Err(error("Released resident remote scale")),
            },
        }
    }
    fn record_arrival(&mut self, id: u32, player: &str, time: f64) -> Result<(), String> {
        match self.entries.get_mut(&id) {
            Some(Owner::Cadence(owner)) => {
                owner.record_arrival(player, time);
                Ok(())
            }
            Some(_) => Err(error("Foreign resident remote owner")),
            None => Err(error("Released resident remote owner")),
        }
    }
    fn record_sequence(&mut self, id: u32, sequence: u32) -> Result<(), String> {
        match self.entries.get_mut(&id) {
            Some(Owner::Remote(owner)) => {
                owner.record_sequence(sequence);
                Ok(())
            }
            Some(_) => Err(error("Foreign resident remote owner")),
            None => Err(error("Released resident remote owner")),
        }
    }
    fn receive_observation(
        &mut self,
        id: u32,
        frame: Option<super::observation::Frame>,
    ) -> Result<(), String> {
        match self.entries.get_mut(&id) {
            Some(Owner::Observation(owner)) => {
                owner.receive_frame(frame);
                Ok(())
            }
            _ => Err(error("Released resident remote observation")),
        }
    }
    fn receive_pose(
        &mut self,
        id: u32,
        snapshot: Result<remote::Snapshot, String>,
        tick: f64,
        received: f64,
    ) -> Result<bool, String> {
        match self.entries.get_mut(&id) {
            Some(Owner::Remote(owner)) => owner.receive_snapshot(snapshot, tick, received),
            _ => Err(error("Released resident remote motion")),
        }
    }
    fn receive_cadence(
        &mut self,
        id: u32,
        player: &str,
        route: cadence::CadenceMotion<'_>,
    ) -> Result<(), String> {
        match self.entries.get_mut(&id) {
            Some(Owner::Cadence(owner)) => {
                owner.receive_motion(player, route);
                Ok(())
            }
            _ => Err(error("Released resident remote cadence")),
        }
    }
    fn receive_presentation(
        &mut self,
        id: u32,
        presentation: &control::IncomingState,
    ) -> Result<(), String> {
        match self.entries.get_mut(&id) {
            Some(Owner::Control(control::Control::Incoming(owner))) => {
                owner.receive_state(presentation.clone());
                Ok(())
            }
            _ => Err(error("Released resident remote presentation")),
        }
    }
    fn giant_scale(&self, id: u32) -> Option<[f64; 3]> {
        self.giants.get(&id).copied()
    }
}
fn frame_motion(
    entries: &mut BTreeMap<u32, Owner>,
    id: u32,
) -> Result<&mut remote::Remote, String> {
    match entries.get_mut(&id) {
        Some(Owner::Remote(owner)) => Ok(owner),
        Some(_) => Err(error("Foreign frame fleet dependency")),
        None => Err(error("Released frame fleet dependency")),
    }
}
fn frame_scale(entries: &mut BTreeMap<u32, Owner>, id: u32) -> Result<&mut scale::Scale, String> {
    match entries.get_mut(&id) {
        Some(Owner::Scale(owner)) => Ok(owner),
        Some(_) => Err(error("Foreign frame fleet dependency")),
        None => Err(error("Released frame fleet dependency")),
    }
}
impl FleetFrame<'_> {
    pub(crate) fn take_dead_racing_crashes(&mut self) -> Vec<(String, f64)> {
        self.fleet.events.take_dead_racing_crashes()
    }

    pub fn mark_contact(&mut self, id: &str, time: f64) -> Result<(), String> {
        let motion = self
            .fleet
            .events
            .motion_handle(id)
            .ok_or_else(|| error("Foreign remote contact"))?;
        frame_motion(self.entries, motion)?.set_contact_time(Some(time));
        Ok(())
    }

    pub fn relay(&self) -> bool {
        self.fleet.events.relay
    }
    pub fn apply_impulse(
        &mut self,
        id: &str,
        linear: [f64; 3],
        angular: [f64; 3],
    ) -> Result<(), String> {
        let motion = self
            .fleet
            .events
            .motion_handle(id)
            .ok_or_else(|| error("Foreign relay contact"))?;
        frame_motion(self.entries, motion)?.relay_impulse(linear, angular)
    }
    pub fn separate(&mut self, id: &str, offset: [f64; 3]) -> Result<(), String> {
        let motion = self
            .fleet
            .events
            .motion_handle(id)
            .ok_or_else(|| error("Foreign relay separation"))?;
        frame_motion(self.entries, motion)?.relay_separate(offset)
    }
    pub(crate) fn advance(&mut self, time: f64, options: FleetAdvance) -> Result<(), String> {
        let entries = &mut self.entries;
        self.fleet
            .events
            .advance_with(time, options, &mut |update| {
                use events::FleetUpdate;
                match update {
                    FleetUpdate::Motion {
                        owner,
                        locked,
                        bypass,
                        time,
                    } => frame_motion(entries, owner)?.advance_frame(time.trunc(), locked, bypass),
                    FleetUpdate::ScaleClock { owner, time } => {
                        frame_scale(entries, owner)?.update(time);
                        Ok(())
                    }
                    FleetUpdate::ScaleEffect {
                        owner,
                        effect,
                        time,
                    } => {
                        frame_scale(entries, owner)?.receive(effect, time);
                        Ok(())
                    }
                }
            })
    }
    pub fn rows(&mut self, roundtrip: Option<f64>) -> Result<Vec<FleetCollision>, String> {
        let entries = &self.entries;
        self.fleet.events.frame_rows(
            roundtrip,
            |id, time, relay| match entries.get(&id) {
                Some(Owner::Remote(owner)) => Ok(owner.contact(time, relay)),
                Some(_) => Err(error("Foreign frame fleet dependency")),
                None => Err(error("Released frame fleet dependency")),
            },
            |id, player, roundtrip| match entries.get(&id) {
                Some(Owner::Cadence(owner)) => Ok(owner.contact_scale(player, roundtrip)),
                Some(_) => Err(error("Foreign frame fleet dependency")),
                None => Err(error("Released frame fleet dependency")),
            },
        )
    }
    fn command(
        &mut self,
        op: u32,
        args: &[f64],
        text: &str,
        giants: &BTreeMap<u32, [f64; 3]>,
    ) -> Answer {
        self.fleet
            .events
            .command(
                &mut DependencyAccess {
                    entries: self.entries,
                    giants,
                },
                op,
                args,
                text,
            )
            .map(|reply| json!(reply))
    }
}

#[derive(Resource)]
struct Access(SystemState<FleetParams<'static, 'static>>);
#[derive(Resource)]
struct RouteAccess(
    SystemState<(
        ReplayParams<'static, 'static>,
        openkart_simulation::app_runtime::KernelParams<'static, 'static>,
    )>,
);
pub(super) fn with_routes<T>(
    world: &mut World,
    run: impl FnOnce(
        &mut ReplayParams<'_, '_>,
        &mut openkart_simulation::app_runtime::KernelParams<'_, '_>,
    ) -> Result<T, RuntimeError>,
) -> Result<T, RuntimeError> {
    initialize(world);
    if !world.contains_resource::<RouteAccess>() {
        let state = SystemState::new(world);
        world.insert_resource(RouteAccess(state));
    }
    world.resource_scope(|world, mut access: Mut<RouteAccess>| {
        let (mut replay, mut kernel) = access.0.get_mut(world);
        run(&mut replay, &mut kernel)
    })
}
pub(super) fn with_params<T>(
    world: &mut World,
    run: impl FnOnce(&mut FleetParams<'_, '_>) -> Result<T, RuntimeError>,
) -> Result<T, RuntimeError> {
    initialize(world);
    if !world.contains_resource::<Access>() {
        let state = SystemState::new(world);
        world.insert_resource(Access(state));
    }
    world.resource_scope(|world, mut access: Mut<Access>| {
        let mut params = access.0.get_mut(world);
        run(&mut params)
    })
}
pub fn initialize(world: &mut World) {
    world.init_resource::<Owners>();
}
pub(super) fn state(world: &World, id: u32) -> Option<&FleetState> {
    let Owner::Events(handle) = world.get_resource::<Owners>()?.entries.get(&id)? else {
        return None;
    };
    if handle.world != world.id() {
        return None;
    }
    world
        .get::<FleetState>(handle.entity)
        .filter(|state| state.id == id && state.world == world.id())
}
pub(super) fn giant_scales(world: &World, id: u32) -> BTreeMap<u32, [f64; 3]> {
    // A bounded read projection at the external observation seam. The frame
    // path never copies mode authority; its advance/rows kernels do not use it.
    state(world, id)
        .into_iter()
        .flat_map(|state| state.events.peers())
        .filter_map(|peer| peer.giant)
        .filter_map(|id| crate::race_modes::giant_scale(world, id).map(|scale| (id, scale)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(world: &mut World) -> (u32, Vec<u32>) {
        fixture_with_observation(world, None)
    }

    fn fixture_with_observation(world: &mut World, observation: Option<u32>) -> (u32, Vec<u32>) {
        let motion = create(world, 6, &[100.], "").unwrap();
        let scale = create(world, 14, &[1.], "").unwrap();
        let control = create(world, 10, &[2.], "").unwrap();
        let fleet = create(
            world,
            13,
            &[],
            &json!({"roomId":"room", "raceId":"race", "peers":[{
                "id":"remote", "motion":motion, "scale":scale, "presentation":control,
                "observation":observation,
                "parameters":{"mass":100.,"halfWidth":1.,"halfLength":2.}
            }]})
            .to_string(),
        )
        .unwrap();
        (fleet, vec![motion, scale, control])
    }
    #[test]
    fn resident_fleet_keeps_identity_and_partial_error_state_without_removing_dependencies() {
        let mut world = World::new();
        let (id, dependencies) = fixture(&mut world);
        let handle = match world.resource::<Owners>().entries[&id] {
            Owner::Events(handle) => handle,
            _ => unreachable!(),
        };
        let address = world.get::<FleetState>(handle.entity).unwrap() as *const FleetState as usize;
        with_params(&mut world, |params| {
            let mut frame = params.frame(id)?;
            frame.command(0, &[0.], "", &BTreeMap::new()).unwrap();
            assert!(dependencies.iter().all(|id| frame.entries.contains_key(id)));
            let effect = json!({"roomId":"room","raceId":"race","playerId":"remote","sequence":1,
                "effect":{"kind":"scale","atMs":"invalid"}});
            assert_eq!(
                frame
                    .command(2, &[100.], &effect.to_string(), &BTreeMap::new())
                    .unwrap_err(),
                "Invalid motion clock"
            );
            // Sequence acceptance precedes clock expansion in the original
            // handler. An error must retain that already accepted edge.
            assert_eq!(
                frame.command(7, &[], "", &BTreeMap::new()).unwrap()["effects"],
                json!({"remote":1.})
            );
            frame.advance(100., FleetAdvance::default()).unwrap();
            assert!(frame.rows(None).unwrap().is_empty());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            world.get::<FleetState>(handle.entity).unwrap() as *const FleetState as usize,
            address
        );
        assert!(dependencies
            .iter()
            .all(|id| world.resource::<Owners>().entries.contains_key(id)));
        assert!(matches!(
            world.resource::<Owners>().entries[&id],
            Owner::Events(_)
        ));
        assert!(remove(&mut world, id));
        assert!(world.get::<FleetState>(handle.entity).is_none());
        assert!(!remove(&mut world, id));
        for dependency in dependencies {
            assert!(remove(&mut world, dependency));
        }
        assert_eq!(stats(&world), vec![0.; 21]);
        assert_eq!(world.entities().len(), 0);
    }
    #[test]
    fn fleet_wire_motion_keeps_screening_and_partial_update_order() {
        let mut world = World::new();
        let observation = create(&mut world, 3, &[], "").unwrap();
        let (id, dependencies) = fixture_with_observation(&mut world, Some(observation));
        let world_values = BTreeMap::new();
        let mut packet = json!({
            "roomId":"room", "raceId":"race", "playerId":"remote", "sequence":1,
            "payload":{
                "kind":"kinematic", "tick":100, "position":"invalid", "quaternion":[1,0,0,0],
                "linearVelocity":[0,0,0], "angularVelocity":[0,0,0],
                "vector5C":[0,0,0], "vector68":[0,0,0],
                "presentation":{"animation":{"physicsState":3},"testExtension":[1,"kept"]},
                "testExtension":{"enabled":true}
            }
        });
        with_params(&mut world, |params| {
            let mut frame = params.frame(id)?;
            let observation_history = |entries: &mut BTreeMap<u32, Owner>| {
                dependency_command(entries, observation, 2, &[], "").unwrap()
            };
            assert_eq!(
                frame
                    .command(1, &[100.], &packet.to_string(), &world_values)
                    .unwrap(),
                Value::Null
            );
            frame.command(0, &[0.], "", &world_values).unwrap();
            packet["roomId"] = json!("another-room");
            assert_eq!(
                frame
                    .command(1, &[100.], &packet.to_string(), &world_values)
                    .unwrap(),
                Value::Null
            );
            packet["roomId"] = json!("room");
            packet["payload"]["tick"] = json!("invalid");
            assert_eq!(
                frame
                    .command(1, &[100.], &packet.to_string(), &world_values)
                    .unwrap_err(),
                "Invalid motion clock"
            );
            assert_eq!(observation_history(frame.entries), json!([]));

            packet["payload"]["tick"] = json!(100);
            assert_eq!(
                frame
                    .command(1, &[100.], &packet.to_string(), &world_values)
                    .unwrap_err(),
                "Invalid remote motion snapshot"
            );
            let rejected_pose_capture =
                json!([{"sequence":1, "time":100., "payload":packet["payload"]}]);
            assert_eq!(observation_history(frame.entries), rejected_pose_capture);
            let control = dependencies[2];
            assert_eq!(
                dependency_command(frame.entries, control, 3, &[], "").unwrap()["state"],
                Value::Null
            );

            packet["payload"]["position"] = json!([0, 0, 0]);
            let reply = frame
                .command(1, &[100.], &packet.to_string(), &world_values)
                .unwrap();
            assert_eq!(reply["accepted"], true);
            assert_eq!(reply["presentation"], packet["payload"]["presentation"]);
            assert_eq!(observation_history(frame.entries), rejected_pose_capture);

            packet["sequence"] = json!(2);
            packet["payload"]["tick"] = json!(164);
            packet["payload"]["resetStartedAt"] = Value::Null;
            packet["payload"]["presentation"]["landingSequence"] = json!(2);
            assert_eq!(
                frame
                    .command(1, &[164.], &packet.to_string(), &world_values)
                    .unwrap_err(),
                "Invalid motion clock"
            );
            let display = dependency_command(frame.entries, control, 3, &[], "").unwrap();
            assert_eq!(display["landingPending"], true);
            assert_eq!(display["state"], packet["payload"]["presentation"]);
            assert_eq!(
                observation_history(frame.entries)[1]["payload"],
                packet["payload"]
            );
            assert_eq!(
                frame
                    .command(1, &[164.], &packet.to_string(), &world_values)
                    .unwrap(),
                Value::Null
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn fleet_pose_and_rank_follow_the_existing_remote_snapshots() {
        let mut world = World::new();
        let (id, dependencies) = fixture(&mut world);
        let world_values = BTreeMap::new();
        with_params(&mut world, |params| {
            let mut frame = params.frame(id)?;
            frame.command(0, &[0.], "", &world_values).unwrap();
            assert_eq!(
                frame.command(8, &[], "remote", &world_values).unwrap(),
                Value::Null
            );
            let packet = json!({"roomId":"room","raceId":"race","playerId":"remote","sequence":1,
                "payload":{"kind":"kinematic","tick":100,"collision":{"active":true},
                    "position":[1.,2.,3.],"quaternion":[0.,0.,0.,1.],"linearVelocity":[4.,0.,0.],
                    "angularVelocity":[0.,0.,0.],"vector5C":[0.,0.,0.],"vector68":[0.,0.,0.]}});
            frame
                .command(1, &[100.], &packet.to_string(), &world_values)
                .unwrap();
            assert_eq!(
                frame.command(8, &[], "remote", &world_values).unwrap(),
                Value::Null
            );
            let waiting = frame.command(9, &[100.], "", &world_values).unwrap();
            assert_eq!(waiting[0]["pose"], Value::Null);
            assert_eq!(waiting[0]["speedKmh"], Value::Null);
            let order = r#"{"order":["missing","remote","remote"]}"#;
            assert_eq!(
                frame.command(10, &[], order, &world_values).unwrap(),
                json!([])
            );
            frame.command(3, &[100.], "{}", &world_values).unwrap();
            let expected = |state: Value, display: bool| {
                let position = remote::array::<3>(&state["position"]).unwrap();
                let velocity = remote::array::<3>(&state["velocity"]).unwrap();
                let r = |i: usize, field: &str| state["rotation"][i][field].as_f64().unwrap();
                let f = crate::actor_math::f;
                let z = |v: f64| if display { -v } else { f(-v) };
                json!({"right":{"x":r(0,"x"),"y":r(2,"x"),"z":f(-r(1,"x"))},
                    "forward":{"x":f(-r(0,"y")),"y":f(-r(2,"y")),"z":r(1,"y")},
                    "up":{"x":r(0,"z"),"y":r(2,"z"),"z":f(-r(1,"z"))},
                    "position":{"x":position[0],"y":position[2],"z":z(position[1])},
                    "velocity":{"x":velocity[0],"y":velocity[2],"z":z(velocity[1])},
                    "visualScale":{"x":1.,"y":1.,"z":1.}})
            };
            let motion = dependencies[0];
            let raw = dependency_command(frame.entries, motion, 2, &[], "").unwrap();
            let contact = json!({"id":"remote","contactRevision":raw["contactRevision"],
                "position":raw["position"],"rotation":raw["rotation"],"velocity":raw["velocity"],
                "angularVelocity":raw["angular"],"collision":raw["snapshot"]["collision"],"scale":1.});
            assert_eq!(
                frame.command(10, &[], order, &world_values).unwrap(),
                json!([contact, contact])
            );
            let pose = frame.command(8, &[], "remote", &world_values).unwrap();
            assert_eq!(pose, expected(raw.clone(), false));
            assert_eq!(
                frame.command(19, &[], "remote", &world_values).unwrap(),
                pose
            );
            let rank = frame.command(9, &[100.], "", &world_values).unwrap();
            assert_eq!(rank[0]["pose"], pose);
            let velocity = remote::array(&raw["velocity"]).unwrap();
            assert_eq!(
                rank[0]["speedKmh"],
                openkart_simulation::app_runtime::hypot3(velocity) * 3.6
            );
            let display =
                dependency_command(frame.entries, motion, 16, &[100., 0., 0., 0.], "").unwrap();
            assert_eq!(
                frame.command(19, &[], "remote", &world_values).unwrap(),
                expected(display, true)
            );
            assert_eq!(
                frame.command(8, &[], "remote", &world_values).unwrap(),
                pose
            );
            Ok(())
        })
        .unwrap();
    }
    #[test]
    fn magnet_rows_share_fleet_pose_progress_and_admission() {
        let mut world = World::new();
        let (id, _) = fixture(&mut world);
        let scales = BTreeMap::new();
        let mut packet = json!({
            "roomId":"room", "raceId":"race", "playerId":"remote", "sequence":1,
            "payload":{
                "kind":"kinematic", "tick":100, "position":[1,2,3], "quaternion":[1,0,0,0],
                "linearVelocity":[0,0,0], "angularVelocity":[0,0,0],
                "vector5C":[0,0,0], "vector68":[0,0,0], "raceProgress":{"distance":8,"lap":1}
            }
        });
        with_params(&mut world, |params| {
            params.command(id, 0, &[0.], "", &scales)?;
            params.command(id, 1, &[100.], &packet.to_string(), &scales)?;

            let waiting = params.magnet_rows(id, 100.)?;
            assert_eq!(waiting.len(), 1);
            assert!(waiting[0].position.is_none());
            assert!(matches!(waiting[0].capture, RankCapture::Current(_)));
            assert!(matches!(RankCapture::from_wire(&Value::Bool(false)), RankCapture::Suppressed));
            params.command(id, 3, &[100.], "{}", &scales)?;

            let rank_rows = params.magnet_rows(id, 1100.)?;
            let wire_rows = params.command(id, 9, &[1100.], "", &scales)?;
            let observed = &rank_rows[0];
            let [x, y, z] = observed.position.unwrap();
            assert_eq!(wire_rows[0]["id"], observed.id);
            assert_eq!(wire_rows[0]["pose"]["position"], json!({"x":x,"y":y,"z":z}));
            assert_eq!(wire_rows[0]["progress"], packet["payload"]["raceProgress"]);
            assert!(params.magnet_rows(id, 1101.)?.is_empty());
            assert!(params.magnet_rows(id, 99.)?.is_empty());

            packet["sequence"] = json!(2);
            packet["payload"]["tick"] = json!(164);
            packet["payload"]["raceProgress"] = Value::Null;
            params.command(id, 1, &[164.], &packet.to_string(), &scales)?;
            assert!(matches!(params.magnet_rows(id, 164.)?[0].capture, RankCapture::Missing));

            packet["sequence"] = json!(3);
            packet["payload"]["tick"] = json!(228);
            packet["payload"]["resetStartedAt"] = json!(228);
            params.command(id, 1, &[228.], &packet.to_string(), &scales)?;
            assert!(params.magnet_rows(id, 228.)?.is_empty());

            packet["sequence"] = json!(4);
            packet["payload"]["tick"] = json!(292);
            packet["payload"].as_object_mut().unwrap().remove("resetStartedAt");
            packet["payload"]["raceProgress"] = json!({"distance":15,"lap":2});
            params.command(id, 1, &[292.], &packet.to_string(), &scales)?;
            assert!(matches!(params.magnet_rows(id, 292.)?[0].capture, RankCapture::Current(_)));
            params.command(
                id, 4, &[],
                r#"{"roomId":"room","race":{"raceId":"race"},"localId":"local","members":[{"playerId":"local"}]}"#,
                &scales,
            )?;
            assert!(params.magnet_rows(id, 292.)?.is_empty());
            assert_eq!(params.command(id, 9, &[292.], "", &scales)?, json!([]));
            Ok(())
        }).unwrap();
    }

    #[test]
    fn fleet_spectator_latches_presentation_at_the_same_sample_as_the_wire_reader() {
        let mut world = World::new();
        let (_, dependencies) = fixture(&mut world);
        let observation = create(&mut world, 3, &[], "").unwrap();
        let presentation = create(&mut world, 10, &[2.], "").unwrap();
        let reference = create(&mut world, 10, &[2.], "").unwrap();
        let id = create(&mut world, 13, &[], &json!({"roomId":"room","raceId":"race","peers":[{
            "id":"remote","motion":dependencies[0],"scale":dependencies[1],"presentation":dependencies[2],
            "observation":observation,"observationPresentation":presentation,
            "parameters":{"mass":100.,"halfWidth":1.,"halfLength":2.}
        }]}).to_string()).unwrap();
        let scales = BTreeMap::new();
        with_params(&mut world, |params| {
            let mut fleet = params.frame(id)?;
            fleet.command(0, &[0.], "", &scales).unwrap();
            let packet = json!({"roomId":"room","raceId":"race","playerId":"remote","sequence":1,
                "payload":{"kind":"kinematic","tick":100,"collision":{"active":true},
                    "position":[1.,2.,3.],"quaternion":[0.,0.,0.,1.],"linearVelocity":[4.,5.,6.],
                    "angularVelocity":[0.,0.,0.],"vector5C":[0.,0.,0.],"vector68":[0.,0.,0.],
                    "presentation":{"animation":{"physicsState":2,"extension":true},
                        "frontLamp":true,"boosterState":5,"instantAccelerationActive":true,
                        "landingSequence":1,"collisionSequence":2}}});
            fleet
                .command(1, &[100.], &packet.to_string(), &scales)
                .unwrap();
            let wire = dependency_command(fleet.entries, observation, 1, &[250., 0.], "").unwrap();
            let input = wire["frame"]["payload"]["presentation"].to_string();
            dependency_command(fleet.entries, reference, 0, &[], &input).unwrap();
            let expected = dependency_command(fleet.entries, reference, 1, &[], "").unwrap();
            let sample = fleet.command(15, &[250.], "remote", &scales).unwrap();
            assert_eq!(sample["atMs"], wire["time"]);
            assert_eq!(sample["presentation"], expected);
            assert_eq!(sample["presentation"]["motion"]["landingTrigger"], true);
            assert_eq!(sample["presentation"]["motion"]["collisionHit"], true);
            assert_eq!(sample["camera"], json!({"stateCode":5,"action8":true}));
            assert_eq!(sample["pose"]["position"], json!({"x":1.,"y":3.,"z":-2.}));
            assert_eq!(sample["pose"]["velocity"], json!({"x":4.,"y":6.,"z":-5.}));
            let repeat = fleet.command(15, &[250.], "remote", &scales).unwrap();
            assert_eq!(repeat["presentation"]["motion"]["landingTrigger"], false);
            assert_eq!(repeat["presentation"]["motion"]["collisionHit"], false);
            assert_eq!(repeat["camera"], sample["camera"]);
            Ok(())
        })
        .unwrap();
    }
    #[test]
    fn fleet_query_rejects_missing_dependencies_reused_entities_and_foreign_world() {
        let mut world = World::new();
        let (id, dependencies) = fixture(&mut world);
        let old = match world.resource::<Owners>().entries[&id] {
            Owner::Events(handle) => handle,
            _ => unreachable!(),
        };
        assert!(remove(&mut world, dependencies[0]));
        with_params(&mut world, |params| {
            assert_eq!(
                params.try_frame(id, true).err(),
                Some("Released frame fleet dependency")
            );
            // An unrelated ingress query does not eagerly require the removed
            // motion owner. Its own validation remains at its original phase.
            assert!(params.try_frame(id, false).is_ok());
            Ok(())
        })
        .unwrap();
        assert!(remove(&mut world, id));
        let (fresh, _) = fixture(&mut world);
        assert!(fresh > id);
        world
            .resource_mut::<Owners>()
            .entries
            .insert(id, Owner::Events(old));
        with_params(&mut world, |params| {
            assert_eq!(
                params.try_frame(id, false).err(),
                Some("Released frame fleet")
            );
            assert!(params.try_frame(fresh, true).is_ok());
            Ok(())
        })
        .unwrap();
        let mut foreign = World::new();
        initialize(&mut foreign);
        foreign
            .resource_mut::<Owners>()
            .entries
            .insert(id, Owner::Events(old));
        with_params(&mut foreign, |params| {
            assert_eq!(
                params.try_frame(id, false).err(),
                Some("Released frame fleet")
            );
            Ok(())
        })
        .unwrap();
    }
}
