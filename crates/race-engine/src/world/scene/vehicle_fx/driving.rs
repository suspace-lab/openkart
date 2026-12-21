//! Native driving particles and authored scenes, owned by the view's vehicle rows.
use super::*;
use crate::driving_particles as particles;
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DrawBinding {
    pub geometry: usize,
    pub draw: usize,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExhaustBinding {
    #[serde(flatten)]
    mesh: DrawBinding,
    root: usize,
    ports: Vec<[f64; 3]>,
    random: u32,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct WindBinding {
    #[serde(flatten)]
    mesh: DrawBinding,
    random: u32,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct SceneBinding {
    source: usize,
    local: [f64; 16],
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct CrashBinding {
    #[serde(flatten)]
    scene: SceneBinding,
    spark: DrawBinding,
    cloud: DrawBinding,
    random: u32,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct DustScene {
    #[serde(flatten)]
    scene: SceneBinding,
    name: String,
    nodes: Vec<usize>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct DustRoad {
    triangle: usize,
    name: String,
    speed: f64,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct DustBinding {
    scenes: Vec<DustScene>,
    roads: Vec<DustRoad>,
}
#[derive(Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct Driving {
    draft: Option<DraftBinding>,
    #[serde(default)]
    recorded: bool,
    exhaust: Option<ExhaustBinding>,
    wind: Option<WindBinding>,
    crash: Option<CrashBinding>,
    landing: Option<SceneBinding>,
    dust: Option<DustBinding>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftBinding {
    charge: SceneBinding,
    burst: Option<SceneBinding>,
    subject: Option<String>,
}
#[derive(Default)]
pub(super) struct State {
    draft_flags: (bool, bool),
    exhaust: particles::Exhaust,
    wind: particles::Wind,
    crash: particles::Crash,
    landing: Option<(u32, [f64; 16])>,
    dust: DustHistory,
    last: Option<u32>,
    scenes: Vec<SceneOutput>,
    active: bool,
    crash_draws: Option<[crate::process_fx::WeatherDraw; 2]>,
}
struct SceneOutput {
    source: usize,
    parent: [f64; 16],
    visible: bool,
    restart: bool,
    command: Option<u32>,
    nodes: Vec<usize>,
    positions: Vec<[f64; 3]>,
}
#[derive(Default)]
struct DustHistory {
    active: Option<usize>,
    positions: Vec<[f64; 3]>,
    previous: Option<u32>,
}
impl State {
    pub(super) fn reset(&mut self, tick: u32) {
        self.draft_flags = (false, false);
        self.exhaust.reset(tick);
        self.wind.reset();
        self.crash.reset();
        self.landing = None;
        self.dust = DustHistory::default();
        self.last = None;
        self.scenes.clear();
        self.crash_draws = None;
        self.active = false;
    }
}
impl Driving {
    pub(super) fn wind_draw(&self) -> Option<usize> {
        self.wind.as_ref().map(|wind| wind.mesh.draw)
    }

    pub(super) fn evidence_draws(&self, draws: &mut Vec<(&'static str, usize)>) {
        if let Some(exhaust) = &self.exhaust {
            draws.push(("exhaust", exhaust.mesh.draw));
        }
        if let Some(crash) = &self.crash {
            draws.extend([("crashSpark", crash.spark.draw), ("crashCloud", crash.cloud.draw)]);
        }
    }

    pub(super) fn evidence_sources(&self, sources: &mut Vec<(&'static str, usize)>) {
        if let Some(crash) = &self.crash {
            sources.push(("crash", crash.scene.source));
        }
        if let Some(landing) = &self.landing {
            sources.push(("landing", landing.source));
        }
        if let Some(draft) = &self.draft {
            sources.push(("draft", draft.charge.source));
            if let Some(burst) = &draft.burst {
                sources.push(("draftBurst", burst.source));
            }
        }
        if let Some(dust) = &self.dust {
            sources.extend(dust.scenes.iter().map(|row| ("roadDust", row.scene.source)));
        }
    }

    fn draws(&mut self) -> Vec<(&mut DrawBinding, f64)> {
        let mut rows = vec![];
        if let Some(e) = &mut self.exhaust {
            rows.push((&mut e.mesh, 6.));
        }
        if let Some(e) = &mut self.wind {
            rows.push((&mut e.mesh, 0.));
        }
        if let Some(e) = &mut self.crash {
            rows.push((&mut e.spark, 6.));
            rows.push((&mut e.cloud, 6.));
        }
        rows
    }
    fn scene_bindings(&self) -> Vec<&SceneBinding> {
        let mut rows = vec![];
        if let Some(e) = &self.draft {
            rows.push(&e.charge);
            if let Some(burst) = &e.burst {
                rows.push(burst);
            }
        }
        if let Some(e) = &self.crash {
            rows.push(&e.scene);
        }
        if let Some(e) = &self.landing {
            rows.push(e);
        }
        if let Some(e) = &self.dust {
            rows.extend(e.scenes.iter().map(|e| &e.scene));
        }
        rows
    }
    pub(super) fn validate(
        &mut self,
        world: &World,
        model: &ModelRef<'_>,
        view: u32,
        actor: usize,
        pose: u32,
        draws: &mut std::collections::BTreeSet<usize>,
    ) -> Result<(), RuntimeError> {
        let actor = super::super::actor(world, view, actor)?;
        if let Some(e) = &self.exhaust {
            if e.root >= actor.matrices.len()
                || e.ports.is_empty()
                || e.ports.len() > 2
                || e.ports.iter().flatten().any(|v| !v.is_finite())
            {
                return Err(error("Native exhaust attachment"));
            }
            crate::process_fx::validate_kind(world, e.random, "random")?;
        }
        if let Some(e) = &self.wind {
            crate::process_fx::validate_kind(world, e.random, "random")?;
        }
        if let Some(e) = &self.crash {
            crate::process_fx::validate_kind(world, e.random, "random")?;
        }
        if pose != 0 && (self.wind.is_some() || self.landing.is_some() || self.dust.is_some()) {
            return Err(error("Local driving effects require the local actor"));
        }
        for scene in self.scene_bindings() {
            if scene.source >= model.instance.sources.len()
                || scene.local.iter().any(|v| !v.is_finite())
            {
                return Err(error("Native driving scene binding"));
            }
        }
        if let Some(dust) = &self.dust {
            if dust.scenes.len() > 64 || dust.roads.len() > 200000 {
                return Err(error("Native dust binding budget"));
            }
            for e in &dust.scenes {
                if e.nodes.len() > 256
                    || e.nodes
                        .iter()
                        .any(|n| *n >= model.instance.sources[e.scene.source].parents.len())
                {
                    return Err(error("Native dust trail topology"));
                }
            }
            if dust.roads.iter().any(|r| !r.speed.is_finite()) {
                return Err(error("Native dust threshold"));
            }
        }
        for (binding, kind) in self.draws() {
            binding.draw =
                draw_binding(model, binding.draw as f64, binding.geometry).map_err(error)?;
            if !draws.insert(binding.draw)
                || model.instance.materials[model.instance.draws[binding.draw].material].values[26]
                    != kind
            {
                return Err(error("Native driving draw identity"));
            }
        }
        Ok(())
    }
    pub(super) fn has_draft(&self) -> bool {
        self.draft.is_some()
    }
    pub(super) fn draft_subject(&self) -> Option<&str> {
        self.draft.as_ref().and_then(|d| d.subject.as_deref())
    }
    pub(super) fn effect_sources(&self) -> impl Iterator<Item = usize> + '_ {
        self.scene_bindings()
            .into_iter()
            .map(|binding| binding.source)
    }
    pub(super) fn initialize(&self, instance: &mut SceneInstance) {
        for binding in self.meshes() {
            instance.draws[binding.draw].display_space_effect = true;
            instance.geometries[binding.geometry].dynamic = true;
            instance.draws[binding.draw].count = 0;
        }
        for source in self.scene_bindings() {
            instance.sources[source.source].visible = false;
        }
    }
    fn meshes(&self) -> Vec<&DrawBinding> {
        let mut rows = vec![];
        if let Some(e) = &self.exhaust {
            rows.push(&e.mesh);
        }
        if let Some(e) = &self.wind {
            rows.push(&e.mesh);
        }
        if let Some(e) = &self.crash {
            rows.extend([&e.spark, &e.cloud]);
        }
        rows
    }
}
fn output(scene: &SceneBinding, owner: [f64; 16], visible: bool, restart: bool) -> SceneOutput {
    SceneOutput {
        source: scene.source,
        parent: core::matrix_multiply(owner, scene.local),
        visible,
        restart,
        command: None,
        nodes: vec![],
        positions: vec![],
    }
}
fn exhaust_visible(input: [f64; 64], status: Option<u32>) -> bool {
    if let Some(status) = status {
        return status & 7 == 0;
    }
    let state = input[43] as u32;
    ![1, 2, 3, 4, 5, 6, 8, 9, 10, 12, 13, 14, 17, 18, 19].contains(&state) && input[48] == 0.
}
pub(super) struct Frame<'a> {
    pub tick: u32,
    pub paused: bool,
    pub active: bool,
    pub visible: bool,
    pub root: [f64; 16],
    pub input: [f64; 64],
    pub status: Option<u32>,
    pub camera: &'a crate::view_frame::ViewCamera,
    pub draft: (bool, bool),
    pub physics: Option<&'a core::physics::DrivingFxInput>,
}
pub(super) fn prepare(
    config: &Driving,
    state: &mut State,
    actor: &crate::actor_model::Actor,
    frame: Frame<'_>,
    effects: &mut crate::process_fx::FxOwners,
) -> Result<Vec<(DrawBinding, crate::process_fx::WeatherDraw, [f64; 16])>, RuntimeError> {
    let Frame {
        tick,
        paused,
        active,
        visible,
        root,
        input,
        status,
        camera,
        physics,
        draft,
    } = frame;
    let draft_enabled = active;
    let mut draws = vec![];
    let active = if paused {
        state.active
    } else {
        active && visible
    };
    if !paused
        && state
            .last
            .is_some_and(|last| tick < last && last.wrapping_sub(tick) < 0x80000000)
    {
        state.reset(tick);
    }
    let repeat = state.last == Some(tick);
    if !paused {
        state.last = Some(tick);
    }
    if let Some(e) = &config.exhaust {
        if !paused {
            if active {
                state.exhaust.step(
                    tick,
                    input[44],
                    input[28..31].try_into().unwrap(),
                    actor.matrices[e.root],
                    &e.ports,
                    &mut || effects.next_driving_random(e.random),
                )?;
            } else {
                state.exhaust.reset(tick);
            }
        }
        draws.push((
            e.mesh.clone(),
            state.exhaust.geometry(
                camera.world,
                active && exhaust_visible(input, if config.recorded { status } else { None }),
            ),
            ident(),
        ));
    }
    if let Some(e) = &config.wind {
        if !paused {
            if active {
                state.wind.step(
                    tick,
                    input[44],
                    input[28..31].try_into().unwrap(),
                    camera.view,
                    &mut || effects.next_driving_random(e.random),
                )?;
            } else {
                state.wind.reset();
            }
        }
        // The client draws this mesh in view space using the race projection.
        // Cancel the exact view matrix instead of rebuilding it from a quaternion.
        draws.push((e.mesh.clone(), state.wind.geometry(active), camera.world));
    }
    if !paused {
        state.scenes.clear();
        if let Some(binding) = &config.draft {
            prepare_draft(
                binding,
                state,
                root,
                visible,
                if draft_enabled { draft } else { (false, false) },
            );
        }
    }
    if let Some(e) = &config.crash {
        let trigger = active
            && (physics
                .map(|p| p.crash)
                .unwrap_or(input[10] != 0. && input[8] > 10.));
        if !paused {
            if !active {
                state.crash.reset();
            } else if trigger {
                state
                    .crash
                    .start(tick, &mut || effects.next_driving_random(e.random))?;
            }
        }
        if !paused {
            state.crash_draws = Some(state.crash.geometry(tick, root, camera.world));
        }
        let [spark, cloud] = state.crash_draws.clone().unwrap_or_default();
        draws.push((e.spark.clone(), spark, root));
        draws.push((e.cloud.clone(), cloud, root));
        if !paused {
            state.scenes.push(output(
                &e.scene,
                root,
                active && state.crash.visible(tick),
                trigger,
            ));
            if active {
                state
                    .crash
                    .step(tick, &mut || effects.next_driving_random(e.random))?;
            }
        }
    }
    if !paused {
        if let Some(e) = &config.landing {
            if !active
                || state
                    .landing
                    .is_some_and(|(start, _)| tick.wrapping_sub(start) > 1000)
            {
                state.landing = None;
            }
            let trigger =
                active && !repeat && physics.is_some_and(|p| p.landing) && state.landing.is_none();
            if trigger {
                state.landing = Some((tick, root));
            }
            state.scenes.push(output(
                e,
                state.landing.map(|(_, matrix)| matrix).unwrap_or(root),
                state.landing.is_some(),
                trigger,
            ));
        }
        if let Some(e) = &config.dust {
            let selected = physics
                .filter(|p| active && p.grounded)
                .and_then(|p| {
                    usize::try_from(p.triangle)
                        .ok()
                        .and_then(|id| e.roads.get(id))
                        .filter(|r| r.triangle as i32 == p.triangle)
                })
                .filter(|r| input[44] > r.speed)
                .and_then(|r| e.scenes.iter().position(|s| s.name == r.name));
            let changed = state.dust.active != selected;
            if changed {
                state.dust = DustHistory {
                    active: selected,
                    ..Default::default()
                };
            }
            let mut body = ident();
            if let Some(p) = physics {
                body[..3].copy_from_slice(&p.body[9..12]);
                body[4..7].copy_from_slice(&p.body[15..18]);
                body[8..11].copy_from_slice(&p.body[12..15]);
                body[12..15].copy_from_slice(&p.body[..3]);
            }
            if selected.is_some() && state.dust.previous != Some(tick) {
                if state.dust.positions.len() == 30 {
                    state.dust.positions.pop();
                }
                state
                    .dust
                    .positions
                    .insert(0, body[12..15].try_into().unwrap());
                state.dust.previous = Some(tick);
            }
            for (index, scene) in e.scenes.iter().enumerate() {
                let mut row = output(
                    &scene.scene,
                    body,
                    selected == Some(index),
                    changed && selected == Some(index),
                );
                if row.visible {
                    let inverse = core::matrix_inverse(row.parent);
                    row.nodes = scene.nodes.clone();
                    row.positions = state
                        .dust
                        .positions
                        .iter()
                        .map(|p| particles::point(inverse, *p))
                        .collect();
                }
                state.scenes.push(row);
            }
        }
    }
    if !paused {
        state.active = active;
    }
    Ok(draws)
}
fn prepare_draft(
    binding: &DraftBinding,
    state: &mut State,
    root: [f64; 16],
    visible: bool,
    flags: (bool, bool),
) {
    for (scene, current, previous) in [
        Some((&binding.charge, flags.0, state.draft_flags.0)),
        binding
            .burst
            .as_ref()
            .map(|s| (s, flags.1, state.draft_flags.1)),
    ]
    .into_iter()
    .flatten()
    {
        let mut row = output(scene, root, visible && current, false);
        if current != previous {
            row.command = Some(if current { 1 } else { 3 });
        }
        state.scenes.push(row);
    }
    state.draft_flags = flags;
}
pub(crate) fn before_sources(
    model: &mut ModelParts<'_, impl AssetAccess>,
    scenes: &mut preparation::Scenes<'_, '_, '_>,
    time: u32,
) -> Result<(), &'static str> {
    let SceneInstance {
        vehicle_fx,
        sources,
        geometries,
        materials,
        animations,
        controllers,
        morphs,
        ..
    } = model.instance;
    let Some(vehicles) = vehicle_fx else {
        return Ok(());
    };
    for state in &mut vehicles.states {
        for row in &mut state.scenes {
            sources[row.source].parent = row.parent;
            sources[row.source].visible = row.visible;
            if let Some(op) = row.command.take() {
                source_command_columns(
                    sources,
                    geometries,
                    materials,
                    animations,
                    controllers,
                    morphs,
                    scenes,
                    row.source,
                    op,
                    time,
                    0.,
                )?;
            }
            if row.restart {
                restart_source_columns(
                    sources,
                    geometries,
                    materials,
                    animations,
                    controllers,
                    morphs,
                    scenes,
                    row.source,
                    time,
                )?;
                row.restart = false;
            }
            if !row.nodes.is_empty() {
                scenes.instance(sources[row.source].scene, |s| {
                    s.road_trail(&row.nodes, &row.positions)
                })?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cold_bootstrap_deserializes_each_registered_effect() {
        let value = serde_json::json!({"recorded":false,"exhaust":{"geometry":0,"draw":0,"root":0,"ports":[[1.,2.,3.]],"random":1},"wind":{"geometry":1,"draw":1,"random":2},"crash":{"source":2,"local":ident(),"spark":{"geometry":2,"draw":2},"cloud":{"geometry":3,"draw":3},"random":3},"landing":{"source":3,"local":ident()},"dust":{"scenes":[{"source":4,"local":ident(),"name":"desertdust","nodes":[1,2]}],"roads":[{"triangle":0,"name":"desertdust","speed":155.}]}});
        let config: Driving = serde_json::from_value(value).unwrap();
        assert_eq!(config.scene_bindings().len(), 3);
        assert_eq!(config.meshes().len(), 4);
    }
    #[test]
    fn recorded_status_and_live_physics_state_use_separate_visibility_rules() {
        let mut input = [0.; 64];
        assert!(exhaust_visible(input, None));
        for state in 0..24 {
            input[43] = state as f64;
            assert_eq!(
                exhaust_visible(input, None),
                ![1, 2, 3, 4, 5, 6, 8, 9, 10, 12, 13, 14, 17, 18, 19].contains(&state)
            );
            for status in 0..16 {
                assert_eq!(exhaust_visible(input, Some(status)), status & 7 == 0);
            }
        }
        input[48] = 1.;
        assert!(!exhaust_visible(input, None));
        assert!(exhaust_visible(input, Some(0)));
    }

    #[test]
    fn landing_edge_keeps_the_impact_position_until_the_authored_lifetime_ends() {
        let config = Driving {
            landing: Some(SceneBinding { source: 7, local: ident() }),
            ..Default::default()
        };
        let actor = crate::actor_model::actor_component_tests::actor();
        let camera = ViewCamera {
            projection: ident(), view: ident(), world: ident(), frustum: [0.; 4], occlusion: 0.,
        };
        let mut state = State::default();
        let mut owners = crate::process_fx::FxOwners::default();
        for (tick, x, landing, shown, restart, position) in [
            (100, 1., false, false, false, 1.),
            (116, 2., true, true, true, 2.),
            (116, 2., true, true, false, 2.),
            (200, 3., false, true, false, 2.),
            (1117, 4., false, false, false, 4.),
        ] {
            let mut root = ident();
            root[12] = x;
            let physics = core::physics::DrivingFxInput {
                body: [0.; 18], grounded: true, triangle: 0, crash: false, landing,
            };
            prepare(&config, &mut state, &actor, Frame {
                tick, paused: false, active: true, visible: true, root,
                input: [0.; 64], status: None, camera: &camera, physics: Some(&physics), draft: (false, false),
            }, &mut owners).unwrap();
            let row = &state.scenes[0];
            assert_eq!((row.source, row.visible, row.restart, row.parent[12]), (7, shown, restart, position));
        }
    }
}

#[cfg(test)]
mod draft_tests {
    use super::*;
    #[test]
    fn draft_clock_edges_visibility_and_reset_preserve_authored_scenes() {
        let binding = DraftBinding {
            charge: SceneBinding {
                source: 2,
                local: ident(),
            },
            burst: Some(SceneBinding {
                source: 3,
                local: ident(),
            }),
            subject: Some("peer".to_owned()),
        };
        let mut state = State::default();
        for (flags, visible, commands, shown) in [
            ((false, false), true, [None, None], [false, false]),
            ((true, false), true, [Some(1), None], [true, false]),
            ((true, false), false, [None, None], [false, false]),
            ((true, false), true, [None, None], [true, false]),
            ((false, true), true, [Some(3), Some(1)], [false, true]),
            ((false, false), true, [None, Some(3)], [false, false]),
        ] {
            state.scenes.clear();
            prepare_draft(&binding, &mut state, ident(), visible, flags);
            assert_eq!(
                state.scenes.iter().map(|r| r.command).collect::<Vec<_>>(),
                commands
            );
            assert_eq!(
                state.scenes.iter().map(|r| r.visible).collect::<Vec<_>>(),
                shown
            );
            assert_eq!(
                state.scenes.iter().map(|r| r.source).collect::<Vec<_>>(),
                [2, 3]
            );
        }
        state.reset(42);
        assert_eq!(state.draft_flags, (false, false));
        assert!(state.scenes.is_empty());
    }
    #[test]
    fn draft_binding_retains_remote_identity_and_both_scene_ids() {
        let value = serde_json::json!({"draft":{"charge":{"source":2,"local":ident()},"burst":{"source":3,"local":ident()},"subject":"remote"}});
        let config: Driving = serde_json::from_value(value).unwrap();
        assert!(config.has_draft());
        assert_eq!(config.draft_subject(), Some("remote"));
        assert_eq!(
            config
                .scene_bindings()
                .iter()
                .map(|b| b.source)
                .collect::<Vec<_>>(),
            [2, 3]
        );
    }
}
