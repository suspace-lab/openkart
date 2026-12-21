//! Local route and map item state; route geometry and other actors stay resident.
use super::{ActorRouteState, DenseRows, MapState, TrackIo, World};
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone)]
pub(crate) struct Checkpoint {
    actor: usize,
    #[cfg(feature = "app-world")]
    epoch: u64,
    route: ActorRouteState,
    positions: Vec<f64>,
    io: TrackIo,
    prefix_enabled: bool,
    events: Vec<super::Event>,
    maps: Vec<(MapState, [f64; 32])>,
}
fn eligible(w: &World, actor: usize) -> Result<()> {
    if !w.configured {
        return Err("Practice checkpoint requires a configured track");
    }
    if w.jobs.iter().any(|job| job.active) {
        return Err("Practice checkpoint requires completed route jobs");
    }
    if actor >= w.actors.len() {
        Err("Stale practice route actor")
    } else {
        Ok(())
    }
}
impl Checkpoint {
    pub(crate) fn retained_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + (self.positions.capacity() + self.io.capacity()) * std::mem::size_of::<f64>()
            + self.maps.capacity() * std::mem::size_of::<(MapState, [f64; 32])>()
    }
}
#[cfg(feature = "app-world")]
pub(crate) fn grid_routes(w: &World, count: usize) -> Result<Vec<ActorRouteState>> {
    eligible(w, count - 1)?;

    Ok((1..count).map(|actor| *w.actors.read(actor)).collect())
}
#[cfg(feature = "app-world")]
pub(crate) fn restore_peers(w: &mut World, routes: &[ActorRouteState]) {
    for (i, route) in routes.iter().enumerate() {
        *w.actors.write(i + 1) = *route;
    }
}

pub(crate) fn capture(w: &World, actor: u32) -> Result<Checkpoint> {
    if w.events.len() != 0 {
        return Err("Practice checkpoint requires a configured track without events");
    }
    capture_grid(w, actor)
}
pub(crate) fn capture_grid(w: &World, actor: u32) -> Result<Checkpoint> {
    let actor = actor as usize;
    eligible(w, actor)?;
    let route = *w.actors.read(actor);
    Ok(Checkpoint {
        actor,
        #[cfg(feature = "app-world")]
        epoch: w.epoch,
        route,
        positions: w.positions.clone(),
        io: w.io.clone(),
        prefix_enabled: w.prefix_enabled,
        events: w.events.iter().cloned().collect(),
        maps: w.maps.iter().map(|m| (m.state, m.life)).collect(),
    })
}
pub(crate) fn validate(w: &World, x: &Checkpoint) -> Result<()> {
    eligible(w, x.actor)?;
    #[cfg(feature = "app-world")]
    if w.epoch != x.epoch {
        return Err("Practice route generation changed");
    }
    if w.events.len() != x.events.len()
        || w.maps.len() != x.maps.len()
        || w.positions.len() != x.positions.len()
        || w.io.words().len() != x.io.words().len()
    {
        return Err("Practice route or map generation changed");
    }
    Ok(())
}
pub(crate) fn restore(w: &mut World, x: &Checkpoint) {
    *w.actors.write(x.actor) = x.route;
    w.positions.copy_from_slice(&x.positions);
    w.io.words_mut().copy_from_slice(x.io.words());
    w.prefix_enabled = x.prefix_enabled;
    for (id, event) in x.events.iter().enumerate() {
        w.events.write(id).clone_from(event);
    }
    for (id, (state, life)) in x.maps.iter().enumerate() {
        let m = w.maps.write(id);
        m.state = *state;
        m.life = *life;
    }
    // All jobs are inactive. route_begin resets every behavioral field,
    // clears visited and replaces its counted position prefix before use;
    // retaining inactive per-gate scratch would only duplicate map size.
}
