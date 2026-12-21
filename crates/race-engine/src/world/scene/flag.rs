//! Flag presentation borrows sources and resident participant poses from the
//! existing race view. Go alone accepts possession, phase, times and scores.
use super::*;
use serde::Deserialize;
const GOLDEN_GRID_LEAD_MS: f64 = 5000.;
const FLAG_SOURCES: usize = 3;
const PORTAL_TEAMS: usize = 2;
const TEAM_SOURCES: usize = FLAG_SOURCES + PORTAL_TEAMS * 2;
const CAPTURE_PORTAL_MS: u32 = 2000;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    race_id: String,
    generation: u32,
    sources: Vec<usize>,
    arrow: Option<usize>,
    portals: Vec<[f64; 3]>,
    players: Vec<(String, usize, u32)>,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct State {
    position: [f64; 3],
    carrier: Option<String>,
    picked_at: Option<f64>,
    available_at: Option<f64>,
    dropped: Option<bool>,
    golden_at: Option<f64>,
    end_at: Option<f64>,
    held_ms: BTreeMap<String, u32>,
    captures: BTreeMap<String, u32>,
    scores: [u32; 2],
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Snapshot {
    race_id: String,
    generation: u32,
    sequence: u64,
    clock_offset: Option<f64>,
    state: Option<State>,
}
pub(super) struct Flag {
    config: Config,
    sequence: u64,
    state: Option<State>,
    clock_offset: Option<f64>,
    closed: bool,
    carrier_matrix: Option<[f64; 16]>,
    viewer_position: Option<[f64; 3]>,
    arrow_started: bool,
    previous: Option<(usize, Option<String>)>,
    portals_started: bool,
    portals: [PortalPlayback; PORTAL_TEAMS],
}

#[derive(Default)]
struct PortalPlayback {
    score: Option<u32>,
    captured_at: Option<u32>,
}

impl PortalPlayback {
    fn sample(&mut self, score: u32, time: u32) -> (bool, bool) {
        // PARITY-LOCK(p872-flag-portal): advance only on a committed score
        // increase, then keep the capture scene through the 2000 ms boundary.
        let previous = self.score.get_or_insert(score);
        let restart = score > *previous;
        if restart {
            *previous = score;
            self.captured_at = Some(time);
        }
        let active = self
            .captured_at
            .is_some_and(|started| time.wrapping_sub(started) <= CAPTURE_PORTAL_MS);
        if !active {
            self.captured_at = None;
        }
        (active, restart)
    }
}
fn identity(v: &str) -> bool {
    !v.is_empty() && v.len() <= 128
}
fn finite_time(v: Option<f64>) -> bool {
    v.is_none_or(|v| v.is_finite() && v >= 0.)
}
fn choose(state: &State, time: f64, clock: Option<f64>, carrier: bool) -> Option<usize> {
    if state.end_at.is_some() {
        return None;
    }
    if state.carrier.is_some() {
        return carrier.then_some(2);
    }
    if state.dropped == Some(true) {
        return Some(1);
    }
    let available = state.available_at.is_none()
        || clock.is_some_and(|offset| time + offset >= state.available_at.unwrap());
    let golden = state.golden_at.is_some_and(|golden| {
        state.available_at == Some(golden)
            && clock.is_some_and(|offset| time + offset >= golden - GOLDEN_GRID_LEAD_MS)
    });
    (available || golden).then_some(0)
}
fn client_anchor(position: [f64; 3], columns: [[f64; 3]; 3]) -> [f64; 16] {
    // One client-to-world conversion, without participant visual/body scale.
    let mut out = [0.; 16];
    for col in 0..3 {
        out[col * 4..col * 4 + 3].copy_from_slice(&[
            columns[col][0],
            columns[col][2],
            -columns[col][1],
        ]);
    }
    out[12..15].copy_from_slice(&[position[0], position[2], -position[1]]);
    out[15] = 1.;
    out
}
fn ground(position: [f64; 3]) -> [f64; 16] {
    client_anchor(position, [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]])
}
// PARITY-LOCK(p872-flag-arrow): the two original flag stages use the
// same z-up basis and store each intermediate vector in binary32.
fn arrow_height(carried: bool, time: u32) -> f32 {
    let elapsed = time % 400;
    let displacement = if elapsed < 250 {
        -(elapsed as f64) * f64::from(0.012_f32)
    } else {
        -((400 - elapsed) as f64) * f64::from(0.02_f32)
    } as f32;
    let height = if carried { 9. } else { 14. };
    height + displacement
}

fn arrow_basis_axis(x: f32, y: f32) -> Option<[f32; 2]> {
    let length = ((f64::from(x).powi(2) + f64::from(y).powi(2)) as f32).sqrt();
    (length.is_finite() && length != 0.).then(|| [x / length, y / length])
}

fn arrow_matrix(
    flag_position: [f64; 3],
    viewer_position: [f64; 3],
    carried: bool,
    time: u32,
) -> Option<[f64; 16]> {
    let [x, y, z] = flag_position.map(|value| value as f32);
    let [viewer_x, viewer_y, _] = viewer_position.map(|value| value as f32);
    // The native basis is ground side, ground facing axis, then up. A directly
    // overhead arrow has no ground direction to submit to the renderer.
    let [side_x, side_y] = arrow_basis_axis(-(y - viewer_y), x - viewer_x)?;
    let [face_x, face_y] = arrow_basis_axis(side_y, -side_x)?;
    let scale = 2.;
    Some(client_anchor(
        [
            f64::from(x),
            f64::from(y),
            f64::from(z + arrow_height(carried, time)),
        ],
        [
            [scale * f64::from(side_x), scale * f64::from(side_y), 0.],
            [scale * f64::from(face_x), scale * f64::from(face_y), 0.],
            [0., 0., scale],
        ],
    ))
}

pub fn flag_sources(world: &mut World, view: u32, text: &str) -> Result<(), RuntimeError> {
    if text.len() > 8192 {
        return Err(error("Flag source budget"));
    }
    let config: Config =
        serde_json::from_str(text).map_err(|_| error("Flag source configuration"))?;
    let model = get_model(world, view).ok_or_else(|| error("Stale flag view"))?;
    simulation::validate(world, model.session)?;
    let source_ids = || config.sources.iter().copied().chain(config.arrow);
    if model.view.sealed
        || model.instance.flag.is_some()
        || !identity(&config.race_id)
        || config.generation == 0
        || !matches!(
            (config.sources.len(), config.portals.len()),
            (FLAG_SOURCES, 0) | (TEAM_SOURCES, PORTAL_TEAMS)
        )
        || config.portals.iter().flatten().any(|v| !v.is_finite())
        || config.players.is_empty()
        || config.players.len() > 9
        || source_ids().any(|i| i >= model.instance.sources.len() || model.instance.sources[i].sky)
        || source_ids()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != source_ids().count()
        || config.players.iter().any(|(id, actor, pose)| {
            !identity(id)
                || *actor >= model.instance.actors.len()
                || (*actor == 0) != (*pose == 0)
                || *pose == u32::MAX
        })
        || config
            .players
            .iter()
            .map(|p| &p.0)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != config.players.len()
        || config
            .players
            .iter()
            .map(|p| p.1)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != config.players.len()
    {
        return Err(error("Flag sources, roster or generation binding"));
    }
    let model = get_native_model_mut(world, view).unwrap();
    for source in source_ids() {
        model.instance.sources[source].visible = false;
    }
    model.instance.flag = Some(Flag {
        config,
        sequence: 0,
        state: None,
        clock_offset: None,
        closed: false,
        carrier_matrix: None,
        viewer_position: None,
        arrow_started: false,
        previous: None,
        portals_started: false,
        portals: Default::default(),
    });
    Ok(())
}
pub fn flag_snapshot(world: &mut World, view: u32, text: &str) -> Result<bool, RuntimeError> {
    if text.len() > 16384 {
        return Err(error("Flag snapshot budget"));
    }
    let snapshot: Snapshot =
        serde_json::from_str(text).map_err(|_| error("Flag snapshot configuration"))?;
    let model = get_model(world, view).ok_or_else(|| error("Stale flag view"))?;
    simulation::validate(world, model.session)?;
    let flag = model
        .instance
        .flag
        .as_ref()
        .ok_or_else(|| error("Flag sources not bound"))?;
    if flag.closed
        || snapshot.race_id != flag.config.race_id
        || snapshot.generation != flag.config.generation
        || snapshot.sequence <= flag.sequence
    {
        return Ok(false);
    }
    if snapshot.clock_offset.is_some_and(|v| !v.is_finite()) {
        return Err(error("Flag snapshot clock"));
    }
    if let Some(state) = &snapshot.state {
        let member = |id: &String| flag.config.players.iter().any(|p| &p.0 == id);
        if state.position.iter().any(|v| !v.is_finite())
            || [
                state.picked_at,
                state.available_at,
                state.golden_at,
                state.end_at,
            ]
            .iter()
            .any(|v| !finite_time(*v))
            || state.carrier.as_ref().is_some_and(|id| !member(id))
            || state
                .held_ms
                .iter()
                .any(|(id, time)| !member(id) || *time > 180000)
            || state
                .captures
                .iter()
                .any(|(id, count)| !member(id) || *count > 99)
            || state.scores.iter().any(|v| *v > 99)
            || state.carrier.is_some()
                && (state.picked_at.is_none()
                    || state.available_at.is_some()
                    || state.dropped.is_some()
                    || state.end_at.is_some())
            || state.carrier.is_none() && state.picked_at.is_some()
            || state.dropped == Some(false)
        {
            return Err(error("Invalid accepted flag snapshot"));
        }
    }
    let model = get_native_model_mut(world, view).unwrap();
    let flag = model.instance.flag.as_mut().unwrap();
    flag.sequence = snapshot.sequence;
    flag.clock_offset = snapshot.clock_offset;
    flag.closed = snapshot.state.is_none();
    flag.state = snapshot.state;
    if flag.closed {
        for source in flag.config.sources.iter().copied().chain(flag.config.arrow) {
            model.instance.sources[source].visible = false;
        }
        flag.previous = None;
        flag.carrier_matrix = None;
        flag.viewer_position = None;
    }
    Ok(true)
}
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct FlagPreparation<'w, 's> {
    index: Res<'w, crate::views::Handles>,
    models: Query<
        'w,
        's,
        (
            &'static Model,
            &'static SceneAssets,
            &'static mut SceneInstance,
            &'static ViewPacket,
        ),
    >,
    physics: core::physics::PhysicsReadParams<'w, 's>,
    replay: crate::replay_runtime::ReplayReadParams<'w>,
    drivers: crate::race_lifecycle::DriverParams<'w, 's>,
    modes: crate::race_modes::ModeParams<'w, 's>,
}
impl FlagPreparation<'_, '_> {
    pub(crate) fn refresh(&mut self, view: u32) -> Result<(), RuntimeError> {
        let entity = *self
            .index
            .models
            .get(&view)
            .ok_or_else(|| error("Stale flag view"))?;
        let (identity, _, mut instance, _) = self
            .models
            .get_mut(entity)
            .map_err(|_| error("Stale flag view"))?;
        if instance.race_enabled && instance.race_paused && !instance.race_sampled {
            return Ok(());
        }
        let Some(flag) = &mut instance.flag else {
            return Ok(());
        };
        flag.carrier_matrix = None;
        flag.viewer_position = None;
        let Some(state) = &flag.state else {
            return Ok(());
        };
        let local_body = || {
            let physics = self.physics.read().map_err(error)?;
            let body = physics.numbers();
            let client = |at: usize| [body[at], -body[at + 2], body[at + 1]];
            Ok::<_, RuntimeError>((client(0), [client(9), client(12).map(|v| -v), client(15)]))
        };
        let local = flag.config.arrow.map(|_| local_body()).transpose()?;
        flag.viewer_position = local.map(|(position, _)| position);
        let Some(carrier) = &state.carrier else {
            return Ok(());
        };
        let pose = flag
            .config
            .players
            .iter()
            .find(|p| &p.0 == carrier)
            .ok_or_else(|| error("Unbound flag carrier"))?
            .2;
        let body = if pose == 0 {
            Some(match local {
                Some(pose) => pose,
                None => local_body()?,
            })
        } else if pose & 0x80000000 != 0 {
            self.drivers
                .ai_pose(identity.session, pose & 0x7fffffff, &self.modes)
        } else {
            self.replay
                .actor_pose(pose, &self.modes, &self.drivers)
                .map(|p| (p.position, p.basis))
        };
        flag.carrier_matrix = body.map(|(position, basis)| client_anchor(position, basis));
        Ok(())
    }
}
pub(super) fn after_actors(
    model: &mut ModelParts<'_, impl AssetAccess>,
    scenes: &mut preparation::Scenes<'_, '_, '_>,
    time: u32,
) -> Result<(), &'static str> {
    let SceneInstance {
        flag,
        sources,
        actors,
        ..
    } = model.instance;
    let Some(flag) = flag else { return Ok(()) };
    let state = flag.state.as_ref();
    let carrier_visible = state
        .and_then(|s| s.carrier.as_ref())
        .and_then(|carrier| flag.config.players.iter().find(|p| &p.0 == carrier))
        .map(|p| scenes.actor(actors[p.1]).map(|a| a.input[41] != 0.))
        .transpose()?
        .unwrap_or(false);
    let selected = state.and_then(|s| {
        choose(
            s,
            time as f64,
            flag.clock_offset,
            carrier_visible && flag.carrier_matrix.is_some(),
        )
    });
    let next = selected.map(|index| (index, state.unwrap().carrier.clone()));
    let portal_playback: [(bool, bool); PORTAL_TEAMS] = std::array::from_fn(|team| {
        state.map_or((false, false), |state| {
            flag.portals[team].sample(state.scores[team], time)
        })
    });
    for (index, source) in flag.config.sources.iter().enumerate() {
        let row = &mut sources[*source];
        if flag.closed {
            row.visible = false;
            continue;
        }
        if let Some(portal) = index.checked_sub(FLAG_SOURCES) {
            let team = portal % PORTAL_TEAMS;
            let capture_scene = portal >= PORTAL_TEAMS;
            let (capture_active, restart_capture) = portal_playback[team];
            row.visible = capture_scene == capture_active;
            if row.visible {
                row.parent = ground(flag.config.portals[team]);
                let start = if capture_scene {
                    restart_capture
                } else {
                    !flag.portals_started
                };
                if start {
                    scenes.play(row.scene, time as f64)?;
                }
            }
            continue;
        }
        row.visible = Some(index) == selected;
        if row.visible {
            row.parent = if index == 2 {
                flag.carrier_matrix.unwrap()
            } else {
                ground(state.unwrap().position)
            };
            if next != flag.previous {
                scenes.play(row.scene, time as f64)?;
            }
        }
    }
    if let Some(source) = flag.config.arrow {
        let row = &mut sources[source];
        let placement = selected
            .zip(flag.viewer_position)
            .and_then(|(kind, viewer)| {
                let carried = kind == 2;
                let anchor = if carried {
                    let body = flag.carrier_matrix?;
                    [body[12], -body[14], body[13]]
                } else {
                    state?.position
                };
                arrow_matrix(anchor, viewer, carried, time)
            });
        row.visible = !flag.closed && placement.is_some();
        if let Some(matrix) = placement {
            row.parent = matrix;
            if !flag.arrow_started {
                scenes.play(row.scene, time as f64)?;
                flag.arrow_started = true;
            }
        }
    }
    flag.previous = next;
    flag.portals_started = true;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn state() -> State {
        serde_json::from_value(
            serde_json::json!({"position":[1,2,3],"heldMs":{},"captures":{},"scores":[0,0]}),
        )
        .unwrap()
    }
    #[test]
    fn snapshot_clock_controls_golden_grid_without_inventing_possession() {
        let mut s = state();
        assert_eq!(choose(&s, 0., None, false), Some(0));
        s.available_at = Some(10000.);
        s.golden_at = Some(10000.);
        assert_eq!(choose(&s, 8000., None, false), None);
        assert_eq!(choose(&s, 4999., Some(0.), false), None);
        assert_eq!(choose(&s, 5000., Some(0.), false), Some(0));
        s.carrier = Some("a".into());
        assert_eq!(choose(&s, 10000., Some(0.), false), None);
        assert_eq!(choose(&s, 10000., Some(0.), true), Some(2));
        s.end_at = Some(11000.);
        assert_eq!(choose(&s, 11000., Some(0.), true), None);
    }
    #[test]
    fn portal_replays_only_on_a_new_score_and_keeps_the_exact_native_deadline() {
        let mut red = PortalPlayback::default();
        let mut blue = PortalPlayback::default();
        assert_eq!(red.sample(1, 400), (false, false)); // Initial snapshot is a baseline.
        assert_eq!(blue.sample(0, 400), (false, false));
        assert_eq!(red.sample(2, 900), (true, true));
        assert_eq!(blue.sample(0, 900), (false, false));
        assert_eq!(red.sample(2, 2200), (true, false));
        assert_eq!(blue.sample(1, 2200), (true, true));
        assert_eq!(red.sample(2, 2900), (true, false));
        assert_eq!(red.sample(2, 2901), (false, false));
        assert_eq!(blue.sample(1, 4200), (true, false));
        assert_eq!(blue.sample(1, 4201), (false, false));
        assert_eq!(red.sample(1, 4201), (false, false));
        assert_eq!(red.sample(2, 4202), (false, false));
        assert_eq!(red.sample(3, 4203), (true, true));
    }

    #[test]
    fn arrow_uses_original_bob_seam_and_carrier_height() {
        assert_eq!(arrow_height(false, 0), 14.);
        assert_eq!(arrow_height(true, 0), 9.);
        assert_eq!(arrow_height(false, 249), 14. - 2.988_f32);
        assert_eq!(arrow_height(false, 250), 11.);
        assert_eq!(arrow_height(true, 399), 9. - 0.02_f32);
        assert_eq!(arrow_height(true, 400), 9.);
    }

    #[test]
    fn arrow_keeps_world_up_and_faces_the_local_kart_in_the_ground_plane() {
        let position = [12., 8., 3.];
        let matrix = arrow_matrix(position, [0., 8., 1.], false, 250).unwrap();
        assert_eq!(&matrix[0..3], &[0., 0., -2.]);
        assert_eq!(&matrix[4..7], &[2., 0., 0.]);
        assert_eq!(&matrix[8..11], &[0., 2., 0.]);
        assert_eq!(&matrix[12..15], &[12., 14., -8.]);
        assert_eq!(arrow_matrix(position, [12., 8., 0.], true, 0), None);
        let reverse = arrow_matrix(position, [24., 8., 1.], true, 250).unwrap();
        assert_eq!(&reverse[0..3], &[0., 0., 2.]);
        assert_eq!(&reverse[4..7], &[-2., 0., 0.]);
        assert_eq!(&reverse[12..15], &[12., 9., -8.]);
    }

    #[test]
    fn ground_and_carrier_use_one_client_conversion() {
        let matrix = ground([1., 2., 3.]);
        assert_eq!(&matrix[12..15], &[1., 3., -2.]);
        assert_eq!(&matrix[4..7], &[0., 0., -1.]);
        assert_eq!(&matrix[8..11], &[0., 1., 0.]);
    }
}
