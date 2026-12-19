//! Recorded-route consumers of the existing track table and transition solver.
use super::*;
fn valid(w: &World, actor: usize, surfaces: &[String]) -> Result<(), &'static str> {
    if !w.configured || actor < 8 || actor >= ACTORS || surfaces.len() != w.geometry.section_count()
    {
        return Err("Native replay route requires the bound track table");
    }
    Ok(())
}
fn state_in(w: &World, actor: u32) -> Result<[f64; 9], &'static str> {
    if !w.configured || actor as usize >= ACTORS {
        return Err("Native replay route actor is unavailable");
    }
    Ok(w.actors.read(actor as usize).into_wire())
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub fn state(actor: u32) -> Result<[f64; 9], &'static str> {
    WORLD.with(|c| state_in(&c.borrow(), actor))
}
fn seed_in(
    w: &mut World,
    actor: u32,
    position: V,
    surfaces: &[String],
) -> Result<usize, &'static str> {
    valid(w, actor as usize, surfaces)?;
    w.io.set_vector(route_io::POSITION, position);
    if track_query_state(w, 5, actor) != 0 {
        return Err("Native replay route reset rejected");
    }
    Ok(state_in(w, actor)?[0] as usize)
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub fn seed(actor: u32, position: V, surfaces: &[String]) -> Result<usize, &'static str> {
    WORLD.with(|c| seed_in(&mut c.borrow_mut(), actor, position, surfaces))
}
fn warp_in(
    w: &mut World,
    actor: u32,
    from: V,
    to: V,
    surfaces: &[String],
) -> Result<bool, &'static str> {
    let selected = (|| {
        valid(&w, actor as usize, surfaces)?;
        let section = w.actors.read(actor as usize).section();
        let mut candidates = Vec::new();
        if surfaces[section] == "warpnext" {
            candidates.push(vec![section]);
        } else {
            let s = w.geometry.section(section);
            for edge in s.encoded_outgoing() {
                let next = w.geometry.edge(edge).destination();
                if surfaces[next] == "warpnext" {
                    candidates.push(vec![section, next]);
                }
            }
        }
        if candidates.is_empty() {
            return Ok(None);
        }
        let (Some(before), Some(after)) = (nearest(w, from), nearest(w, to)) else {
            return Ok(None);
        };
        let mut matches = Vec::new();
        for path in candidates {
            let last = *path.last().unwrap();
            let s = w.geometry.section(last);
            if path.contains(&before)
                && s.raw_outgoing_count() > 0.
                && w.geometry.edge(s.outgoing_start()).destination() == after
            {
                matches.push(path);
            }
        }
        if matches.len() != 1 {
            return Ok(None);
        }
        Ok(Some((matches.pop().unwrap(), after)))
    })()?;
    let Some((path, after)) = selected else {
        return Ok(false);
    };
    {
        w.io[route_io::PATH_DESTINATION] = after as f64;
        w.io[route_io::PATH_COUNT] = path.len() as f64;
        w.io[route_io::PATH_INTERMEDIATE] = path.get(1).copied().unwrap_or(0) as f64;
        w.io.set_vector(route_io::OTHER_POSITION, to);
    }
    if track_query_state(w, 18, actor) != 0 {
        return Err("Native recorded warp route rejected");
    }
    Ok(true)
}
/// Surface notifications retain the original transition/callback ordering.
fn advance_in(
    w: &mut World,
    actor: u32,
    from: V,
    to: V,
    surfaces: &[String],
) -> Result<Vec<String>, &'static str> {
    if warp_in(w, actor, from, to, surfaces)? {
        return Ok(Vec::new());
    }
    advance_plain_in(w, actor, from, to, surfaces)
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub fn advance(
    actor: u32,
    from: V,
    to: V,
    surfaces: &[String],
) -> Result<Vec<String>, &'static str> {
    WORLD.with(|c| advance_in(&mut c.borrow_mut(), actor, from, to, surfaces))
}
fn advance_plain_in(
    w: &mut World,
    actor: u32,
    from: V,
    to: V,
    surfaces: &[String],
) -> Result<Vec<String>, &'static str> {
    valid(w, actor as usize, surfaces)?;
    w.positions[..3].copy_from_slice(&from);
    w.positions[3..6].copy_from_slice(&to);
    let job = route_begin(w, actor, 2);
    if job < 0 {
        return Err("Native route job capacity exceeded");
    }
    let mut tags = Vec::new();
    let result = (|| loop {
        let status = route_step(w, job as usize);
        if status < 0 {
            return Err(match status {
                -6 => "route forward transition cycle did not converge.",
                -7 => "route reverse transition cycle did not converge.",
                _ => "Invalid native route job.",
            });
        }
        if status == 0 {
            return Ok(tags);
        }
        let (section, forward) = (
            w.io[route_io::TRANSITION_SECTION] as usize,
            w.io[route_io::TRANSITION_DIRECTION] > 0.,
        );
        let surface = surfaces
            .get(section)
            .ok_or("Native route surface is unavailable")?;
        if surface.is_empty() {
            return Err("Native route surface notification is empty");
        }
        tags.push(format!(
            "{}:{}:{}",
            surface,
            if status == 1 { "out" } else { "in" },
            if forward { "next" } else { "prev" }
        ));
    })();
    if result.is_err() {
        if let Some(mut job_guard) = w.jobs.get_mut(job as usize) {
            let job = job_guard.deref_mut();
            job.active = false;
            job.pending = None;
        }
    }
    result
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub fn advance_plain(
    actor: u32,
    from: V,
    to: V,
    surfaces: &[String],
) -> Result<Vec<String>, &'static str> {
    WORLD.with(|c| advance_plain_in(&mut c.borrow_mut(), actor, from, to, surfaces))
}
// Deferred optimization (replay-route-table): reuse nearest/project/route_step and
// warp commit; no new geometry solver or World. Resident history cursor gains are
// not yet measured; verify branch/final gates, warp candidates, callback order, seek,
// actors/release and independent route/CPU/full-frame GPU A/B before optimization.

#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub fn validate(actor: u32, surfaces: &[String]) -> Result<(), &'static str> {
    WORLD.with(|c| {
        let w = c.borrow();
        valid(&w, actor as usize, surfaces)?;
        validate_section_surface_bindings(&w, surfaces)
    })
}

// The replay consumers use these phase-local borrows from Kernel::route. No
// global World/TLS selection or component loan occurs on the native path.
#[cfg(feature = "app-world")]
impl super::native::TrackPhase<'_> {
    pub fn replay_state(&self, actor: u32) -> Result<[f64; 9], &'static str> {
        state_in(self.state, actor)
    }
    pub fn replay_validate(&self, actor: u32, surfaces: &[String]) -> Result<(), &'static str> {
        valid(self.state, actor as usize, surfaces)?;
        self.validate_section_surface_bindings(surfaces)
    }
    pub fn replay_seed(
        &mut self,
        actor: u32,
        position: V,
        surfaces: &[String],
    ) -> Result<usize, &'static str> {
        seed_in(self.state, actor, position, surfaces)
    }
    pub fn replay_advance(
        &mut self,
        actor: u32,
        from: V,
        to: V,
        surfaces: &[String],
    ) -> Result<Vec<String>, &'static str> {
        advance_in(self.state, actor, from, to, surfaces)
    }
    pub fn replay_advance_plain(
        &mut self,
        actor: u32,
        from: V,
        to: V,
        surfaces: &[String],
    ) -> Result<Vec<String>, &'static str> {
        advance_plain_in(self.state, actor, from, to, surfaces)
    }
}

#[cfg(all(test, feature = "app-world"))]
mod tests {
    use super::*;
    #[test]
    fn resident_replay_matches_legacy_progress_and_cancels_failed_notifications() {
        let mut world = bevy_ecs::world::World::new();
        let surfaces = vec!["road".to_owned(), "other".to_owned()];
        let empty = vec![String::new(), String::new()];
        let from = [0., 0., 25.];
        let to = [0., 0., 30.];
        let crossing = [0., 0., 125.];
        let (expected_seed, expected_tags, expected_state, expected_error, expected_error_state) =
            crate::app_runtime::in_world(&mut world, || {
                assert_eq!(track_configure(2, 4, 1, 1, 0, 0), 0);
                WORLD.with(|cell| {
                    let mut w = cell.borrow_mut();
                    Arc::make_mut(&mut w.geometry).sections.copy_from_slice(&[
                        100., 0., 2., 0., 1., 0., 0., 2., 100., 2., 2., 1., 0., 0., 0., 3.,
                    ]);
                    Arc::make_mut(&mut w.geometry)
                        .edges
                        .copy_from_slice(&[1, 0]);
                    Arc::make_mut(&mut w.geometry).frames.copy_from_slice(&[
                        0., 0., 0., 0., 0., 1., 0., 1., 0., 0., 0., 100., 0., 0., 1., 0., 1., 0.,
                        0., 0., 100., 0., 0., 1., 0., 1., 0., 0., 0., 200., 0., 0., 1., 0., 1., 0.,
                    ]);
                    Arc::make_mut(&mut w.geometry).gates.copy_from_slice(&[
                        -10., -10., 100., 10., -10., 100., 10., 10., 100., -10., -10., 100., 10.,
                        10., 100., -10., 10., 100., 0., 0., 1., 0.,
                    ]);
                });
                let seeded = seed(8, from, &surfaces).unwrap();
                let tags = advance(8, from, to, &surfaces).unwrap();
                let progressed = state(8).unwrap();
                seed(8, from, &empty).unwrap();
                let error = advance_plain(8, from, crossing, &empty).unwrap_err();
                (seeded, tags, progressed, error, state(8).unwrap())
            });
        assert!(!crate::ecs_storage::app_scope_active());
        let mut query = world.query::<&mut super::super::native::TrackColumns>();
        let mut columns = query.single_mut(&mut world).unwrap();
        let mut phase = columns.phase().unwrap();
        let pointer = phase.state.actors.as_ptr();
        assert_eq!(phase.replay_seed(9, from, &surfaces), Ok(expected_seed));
        assert_eq!(
            phase.replay_advance(9, from, to, &surfaces),
            Ok(expected_tags)
        );
        let exact = |a: [f64; 9], b: [f64; 9]| {
            assert_eq!(a.map(f64::to_bits), b.map(f64::to_bits));
        };
        exact(phase.replay_state(9).unwrap(), expected_state);
        phase.replay_seed(9, from, &empty).unwrap();
        assert_eq!(
            phase.replay_advance_plain(9, from, crossing, &empty),
            Err(expected_error)
        );
        exact(phase.replay_state(9).unwrap(), expected_error_state);
        assert!(phase.state.jobs.iter().all(|job| !job.active));
        assert_eq!(phase.state.actors.as_ptr(), pointer);
        assert_eq!(
            phase.replay_validate(7, &surfaces),
            Err("Native replay route requires the bound track table")
        );
        assert!(phase.replay_validate(9, &[]).is_err());
    }
}
