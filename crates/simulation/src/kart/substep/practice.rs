//! Frame-boundary substep checkpoint. Authored triangle/road tables stay resident.
use super::{Step, V};
#[cfg(any(test, feature = "app-world"))]
use crate::kart::layout::step_word;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone)]
pub(crate) struct Checkpoint {
    io: [f64; 64],
    frame_positions: [f64; 1503],
    remaining_ms: f64,
    cursor: usize,
    positive: bool,
    negative: bool,
    dt: f64,
    last_lateral: f64,
    full: bool,
    phase: u32,
    primary: Vec<V>,
    contacts: Vec<[f64; 8]>,
    obstacle_count: usize,
    primary_placement: Option<usize>,
    primary_cursor: usize,
    primary_last: f64,
    pending_motion: V,
    pending_press: u32,
    event_inputs: super::EventInputs,
    triangle_words: usize,
    road_words: usize,
    normal_capacity: usize,
}
pub(crate) fn completed_frame(s: &Step) -> Result<()> {
    if !s.configured {
        return Err("Practice substeps are not configured");
    }
    if s.busy || s.frame_active || s.accept_pending {
        return Err("Practice checkpoint requires a completed frame");
    }
    Ok(())
}

#[cfg(any(test, feature = "app-world"))]
fn eligible(s: &Step) -> Result<()> {
    completed_frame(s)?;
    if !s.io[step_word::OBSTACLE_SNAPSHOT].is_finite()
        || !s.io[step_word::MOVING_ROAD].is_finite()
        || s.io[step_word::OBSTACLE_SNAPSHOT] >= 0.
        || s.io[step_word::MOVING_ROAD] >= 0.
        || s.io[step_word::EVENT_COUNT] != 0.
        || s.obstacle_count != 0
        || !s.contacts.is_empty()
        || !s.owned_moving_triangles.is_empty()
    {
        return Err("Practice checkpoint requires static roads without obstacles or events");
    }
    valid_collision_cursors(s)
}

fn valid_collision_cursors(s: &Step) -> Result<()> {
    if s.primary_count > s.primary.len()
        || s.primary_cursor > s.primary_count
        || s.obstacle_count > s.contacts.len()
    {
        return Err("Invalid practice collision cursor");
    }
    Ok(())
}
impl Checkpoint {
    pub(crate) fn retained_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.primary.capacity() * std::mem::size_of::<V>()
            + self.contacts.capacity() * std::mem::size_of::<[f64; 8]>()
    }
}
#[cfg(feature = "app-world")]
pub(crate) fn capture(s: &Step) -> Result<Checkpoint> {
    eligible(s)?;
    Ok(capture_state(s))
}

pub(crate) fn capture_owned(s: &Step) -> Result<Checkpoint> {
    completed_frame(s)?;
    valid_collision_cursors(s)?;
    Ok(capture_state(s))
}

fn capture_state(s: &Step) -> Checkpoint {
    Checkpoint {
        io: s.io,
        frame_positions: s.frame_positions,
        remaining_ms: s.remaining_ms,
        cursor: s.cursor,
        positive: s.positive,
        negative: s.negative,
        dt: s.dt,
        last_lateral: s.last_lateral,
        full: s.full,
        phase: s.phase,
        // Only this prefix is ever read by phase5. phase4 replaces count
        // and fills its new prefix before reading; resume rejects !busy.
        // Inactive tail values therefore have no future behavior and are
        // neither copied nor cleared. Static planes normally retain zero.
        primary: s.primary[..s.primary_count].to_vec(),
        contacts: s.contacts.clone(),
        obstacle_count: s.obstacle_count,
        primary_placement: s.primary_placement,
        primary_cursor: s.primary_cursor,
        primary_last: s.primary_last,
        pending_motion: s.pending_motion,
        pending_press: s.pending_press,
        event_inputs: s.event_inputs,
        triangle_words: s.triangles.len(),
        road_words: s.roads.len(),
        normal_capacity: s.primary.len(),
    }
}
#[cfg(feature = "app-world")]
pub(crate) fn validate(s: &Step, x: &Checkpoint) -> Result<()> {
    eligible(s)?;
    validate_shape(s, x, s.primary.len(), s.contacts.len())
}

#[cfg(feature = "app-world")]
pub(crate) fn validate_grid(s: &Step, x: &Checkpoint) -> Result<()> {
    completed_frame(s)?;
    valid_collision_cursors(s)?;
    validate_shape(s, x, s.primary.len(), s.contacts.len())
}
pub(crate) fn validate_owned(
    s: &Step,
    x: &Checkpoint,
    moving_count: usize,
    obstacles: usize,
) -> Result<()> {
    completed_frame(s)?;
    validate_shape(s, x, s.static_descriptor_count() + moving_count, obstacles)
}

fn validate_shape(s: &Step, x: &Checkpoint, normals: usize, obstacles: usize) -> Result<()> {
    if s.triangles.len() != x.triangle_words
        || s.roads.len() != x.road_words
        || normals != x.normal_capacity
        || x.primary.len() > normals
        || x.contacts.len() != obstacles
        || x.obstacle_count > obstacles
    {
        return Err("Practice substep configuration changed");
    }
    Ok(())
}
pub(crate) fn restore(s: &mut Step, x: &Checkpoint) {
    s.io = x.io;
    s.frame_positions = x.frame_positions;
    s.frame_active = false;
    s.remaining_ms = x.remaining_ms;
    s.busy = false;
    s.obstacle_count = x.obstacle_count;
    s.primary_placement = x.primary_placement;
    s.contacts.copy_from_slice(&x.contacts);
    s.cursor = x.cursor;
    s.positive = x.positive;
    s.negative = x.negative;
    s.dt = x.dt;
    s.last_lateral = x.last_lateral;
    s.full = x.full;
    s.phase = x.phase;
    s.primary[..x.primary.len()].copy_from_slice(&x.primary);
    s.primary_count = x.primary.len();
    s.primary_cursor = x.primary_cursor;
    s.primary_last = x.primary_last;
    s.pending_motion = x.pending_motion;
    s.pending_press = x.pending_press;
    s.accept_pending = false;
    s.event_inputs = x.event_inputs;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_each_unfinished_or_dynamic_step_state() {
        let mut s = super::super::fresh_step();
        s.configured = true;
        s.io[step_word::OBSTACLE_SNAPSHOT] = -1.;
        s.io[step_word::MOVING_ROAD] = -1.;
        assert!(eligible(&s).is_ok());
        s.busy = true;
        assert!(eligible(&s).is_err());
        s.busy = false;
        s.frame_active = true;
        assert!(eligible(&s).is_err());
        s.frame_active = false;
        s.accept_pending = true;
        assert!(eligible(&s).is_err());
        s.accept_pending = false;
        s.io[step_word::MOVING_ROAD] = 0.;
        assert!(eligible(&s).is_err());
        s.io[step_word::MOVING_ROAD] = -1.;
        s.io[step_word::EVENT_COUNT] = 1.;
        assert!(eligible(&s).is_err());
        s.io[step_word::EVENT_COUNT] = 0.;
        s.contacts.push([0.; 8]);
        assert!(eligible(&s).is_err());
    }
}
