//! NativeUI bindings are scoped to the existing race entity.
use super::{FramePass, NormalRaceFrame};
use crate::{engine_frame, race_lifecycle, RuntimeError, RuntimeErrorExt};
use bevy::prelude::{Component, World};
use openkart_race_hud::{
    commands::{dashboard_panel_draw, retained_paint, RetainedLayer, RetainedPaint, RewindOverviewDraw},
    finish::FinishNodes,
    presentation::HudPresentationNodes,
    rewind_overview::{self, RewindOverviewInput, RewindOverviewPaintState},
    solo::{Binding, FramePlan, HistoricalFrame, Metrics, Observation, SoloRaceHud},
    HudStyle,
};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    tree: u32,
    bind: Option<Binding>,
    metrics: Metrics,
    observation: Option<Observation>,
    historical_observation: Option<Observation>,
    #[serde(default)]
    refresh: bool,
    #[serde(skip)]
    historical: Option<HistoricalFrame>,
}

impl Request {
    pub(super) fn select_observation(mut self, historical: Option<HistoricalFrame>) -> Result<Self, RuntimeError> {
        if historical.is_some() {
            self.observation = self.historical_observation.take();
        }
        if self.observation.is_none() {
            return Err(error("Missing selected solo HUD observation"));
        }
        Ok(self)
    }

    pub(super) fn touch_nitro_slots(&self) -> [bool; 3] {
        self.observation.as_ref().map_or([false; 3], Observation::touch_nitro_slots)
    }

    pub(super) fn with_historical(mut self, historical: Option<HistoricalFrame>) -> Self {
        self.historical = historical;
        self
    }
}

#[derive(Component)]
struct BoundHud {
    tree: u32,
    hud: SoloRaceHud,
    overview: RewindOverviewPaintState,
}

fn error(message: &str) -> RuntimeError {
    RuntimeError::message(message)
}

pub(super) fn paint_order(
    world: &mut World,
    session: u32,
    race: u32,
    version: u32,
    wall_time_ms: f64,
    historical: Option<HistoricalFrame>,
    input: Option<&RewindOverviewInput>,
) -> Result<(Vec<RetainedPaint>, bool), RuntimeError> {
    if !wall_time_ms.is_finite() || wall_time_ms < 0. {
        return Err(error("Invalid rewind overview render clock"));
    }
    let entity = race_lifecycle::race_entity(world, session, race)
        .ok_or_else(|| error("Foreign or stale solo HUD race"))?;
    let bound = world
        .get::<BoundHud>(entity)
        .ok_or_else(|| error("Missing solo HUD binding for retained paint"))?;
    let revision = engine_frame::revision(world, session, race)?;
    let node = bound.hud.rewind_overview_for(revision.generation, historical).map_err(error)?;
    let mut state = bound.overview;
    let (draw, reset) = if let (Some(_), Some(history)) = (node, historical) {
        let composition = input.map(|input| rewind_overview::compose(history.time_ms, input))
            .transpose().map_err(error)?;
        (Some(RewindOverviewDraw {
            world_time_ms: history.time_ms,
            panel_time_ms: openkart_simulation::app_runtime::number_word(wall_time_ms),
            composition,
            enter: state.enter(revision.generation),
        }), false)
    } else {
        (None, state.hide())
    };
    let barriers = openkart_native_ui::tree_paint::paint_barriers(world, bound.tree, version)
        .map_err(|message| error(&message))?;
    let ids = barriers.iter().flat_map(|barrier| [barrier.node, barrier.kind]).collect::<Vec<_>>();
    let mut layers = retained_paint(&ids, node.map(|node| (node, draw))).map_err(error)?;
    for row in &mut layers {
        if let RetainedLayer::Panel { segment } = row.layer {
            let barrier = &barriers[segment as usize];
            if let Some(paint) = bound.hud.dashboard_panel_paint(barrier.node) {
                if barrier.kind != 0 {
                    return Err(error("Invalid dashboard scene paint owner"));
                }
                row.dashboard_panel = Some(dashboard_panel_draw(barrier, paint, historical.is_none()));
            }
        }
    }
    world.get_mut::<BoundHud>(entity).expect("retained HUD is bound").overview = state;
    Ok((layers, reset))
}

pub(super) fn hide_overview(world: &mut World, session: u32, race: u32) -> bool {
    race_lifecycle::race_entity(world, session, race)
        .and_then(|entity| world.get_mut::<BoundHud>(entity))
        .is_some_and(|mut bound| bound.overview.hide())
}

pub(super) fn plan(
    world: &mut World,
    session: u32,
    race: u32,
    frame: &NormalRaceFrame,
    request: Request,
    classic_timing: bool,
    nodes: Option<HudPresentationNodes>,
    finish: Option<FinishNodes>,
) -> Result<Option<FramePlan>, RuntimeError> {
    let entity = race_lifecycle::race_entity(world, session, race)
        .ok_or_else(|| error("Foreign or stale solo HUD race"))?;
    if !race_lifecycle::read(world, session, race).is_some_and(|life| life.is_ordinary_solo()) {
        return Err(error("Bound HUD requires an ordinary solo race"));
    }
    let tree = openkart_native_ui::tree::get(world, request.tree).map_err(|err| error(&err))?;
    let revision = engine_frame::revision(world, session, race)?;
    let observation = request.observation.ok_or_else(|| error("Missing solo HUD observation"))?;
    let sample = |hud: &mut SoloRaceHud| match request.historical {
        Some(historical) => hud.plan_historical(
            revision.generation,
            historical,
            frame.hud,
            &request.metrics,
            observation,
            request.refresh,
        ),
        None => hud.plan(
            [revision.generation, revision.simulation],
            frame.hud,
            &request.metrics,
            observation,
            request.refresh,
        ),
    };
    let ready = frame
        .passes
        .iter()
        .any(|pass| matches!(pass, FramePass::NativeUi { .. }));
    if let Some(binding) = request.bind {
        let nodes = nodes.unwrap_or_default();
        let finish = finish.unwrap_or_default();
        binding
            .validate_nodes(nodes, finish, |id| tree.nodes.contains_key(&id))
            .map_err(|err| error(&err))?;
        let used_by_another_race = world
            .query::<(bevy::prelude::Entity, &BoundHud)>()
            .iter(world)
            .any(|(owner, hud)| owner != entity && hud.tree == request.tree);
        if used_by_another_race {
            return Err(error("Retained HUD tree belongs to another race"));
        }
        let mut hud = SoloRaceHud::new(
            binding,
            HudStyle::from_modern_layout(!classic_timing),
            nodes,
            finish,
        )
        .map_err(|err| error(&err))?;
        let planned = ready.then(|| sample(&mut hud)).transpose().map_err(|err| error(&err))?;
        let overview = world.get::<BoundHud>(entity).map_or_else(
            RewindOverviewPaintState::default, |bound| bound.overview,
        );
        world.entity_mut(entity).insert(BoundHud {
            tree: request.tree,
            hud,
            overview,
        });
        return Ok(planned);
    }

    if nodes.is_some() || finish.is_some() {
        return Err(error("Changing HUD node bindings requires soloHud.bind"));
    }
    let mut bound = world
        .get_mut::<BoundHud>(entity)
        .filter(|hud| hud.tree == request.tree)
        .ok_or_else(|| error("Missing solo HUD binding for the retained tree"))?;
    ready
        .then(|| sample(&mut bound.hud))
        .transpose()
        .map_err(|err| error(&err))
}

pub(crate) fn release_tree(world: &mut World, tree: u32) {
    let owner = world
        .query::<(bevy::prelude::Entity, &BoundHud)>()
        .iter(world)
        .find_map(|(entity, hud)| (hud.tree == tree).then_some(entity));
    if let Some(entity) = owner {
        world.entity_mut(entity).remove::<BoundHud>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::race_frame_presentation::{FrameCapabilities, FrameSettings, FrameStage};
    use openkart_race_hud::presentation::HudTiming;
    use serde_json::json;

    fn make_tree(world: &mut World, name: &str) -> u32 {
        openkart_native_ui::tree::create(world, &json!({"root":1,"nodes":[
            {"id": 1, "kind": "Window", "attrs": [], "meta": {}, "children": [10, 12, 14]},
            {"id": 10, "kind": "Panel", "attrs": [["name",name],["text","old"]], "meta": {}, "children": []},
            {"id": 12, "kind": "Panel", "attrs": [["name","pause"]], "meta": {}, "children": []},
            {"id": 14, "kind": "Panel", "attrs": [["name","finish"]], "meta": {}, "children": []},
        ]}).to_string()).unwrap()
    }

    fn request(tree: u32, bind: Option<u32>) -> Request {
        serde_json::from_value(json!({
            "tree": tree, "bind": bind.map(|node| json!({"pack":{"lap":node}})),
            "metrics": {"physicalSize":[800,600],"logicalSize":[800,600],"scaleFactor":1,"adaptive":false},
            "observation": {"lap":2,"totalLaps":3,"bestLapMs":0,"speedKmh":0,"gaugeRatio":0,
                "gaugeFull":false,"slots":[-1,-1,0],"slotDisabled":[false,false,false],
                "slotCount":2,"slotReordered":false,"slotWindowStartMs":-1}
        })).unwrap()
    }

    #[test]
    fn rewind_hud_selects_captured_slots_and_requires_the_historical_observation() {
        let historical = HistoricalFrame { time_ms: 3219., animation_time_ms: 4100. };
        assert!(request(1, None).select_observation(Some(historical)).is_err());
        let alternatives = || {
            let mut input = request(1, None);
            input.historical_observation = Some(serde_json::from_value(json!({
                "lap":1,"totalLaps":3,"bestLapMs":0,"speedKmh":0,"gaugeRatio":0,"gaugeFull":false,
                "slots":[6,-1,-1],"slotDisabled":[false,false,false],
                "slotCount":2,"slotReordered":false,"slotWindowStartMs":-1
            })).unwrap());
            input
        };
        assert_eq!(alternatives().select_observation(Some(historical)).unwrap().touch_nitro_slots(), [true, false, false]);
        assert_eq!(alternatives().select_observation(None).unwrap().touch_nitro_slots(), [false; 3]);
    }

    fn frame(surface_ready: bool) -> NormalRaceFrame {
        NormalRaceFrame::plan(
            FrameStage::Ready,
            None,
            600,
            FrameCapabilities {
                surface_ready,
                native_ui: true,
                ..Default::default()
            },
            FrameSettings {
                hud_screen_visible: true,
                ..Default::default()
            },
            HudTiming::default(),
            None,
        )
    }

    #[test]
    fn dashboard_panels_use_the_native_barriers_and_skip_scenes_in_history() {
        use openkart_native_ui::{tree, tree_paint};
        use openkart_race_hud::{commands::PanelPass, document::dashboard_paint_metadata};

        let mut world = World::new();
        world.init_resource::<crate::simulation::Owner>();
        crate::simulation::initialize(&mut world);
        world.init_resource::<race_lifecycle::Sessions>();
        let session = crate::simulation::begin(&mut world).unwrap();
        let race = race_lifecycle::create(&mut world, session, &[], false).unwrap();
        let mut source = json!({"root":1,"nodes":[
            {"id":1,"kind":"Window","attrs":[["windowSize","800 600"]],"children":[2,3,4],"meta":{}},
            {"id":2,"kind":"Play1SPanel","attrs":[["name","testPanel"],["windowRect","10 20 50 60"],
                ["clearZBefore","true"],["hudSourceTemplate","fixture"]],"children":[],"meta":{}},
            {"id":3,"kind":"Panel","attrs":[["windowRect","30 40 70 80"]],"children":[],"meta":{"owner":true}},
            {"id":4,"kind":"Play1SPanel","attrs":[["name","testLater"],["windowRect","20 30 40 50"],
                ["hudSourceTemplate","fixture"]],"children":[],"meta":{}}
        ]});
        dashboard_paint_metadata(&mut source, "fixture").unwrap();
        let id = tree::create(&mut world, &source.to_string()).unwrap();
        let mut request = request(id, None);
        request.bind = Some(serde_json::from_value(json!({
            "pack":{}, "dashboard":{"template":"fixture","source":source}
        })).unwrap());
        assert!(plan(&mut world, session, race, &frame(false), request, false, None, None)
            .unwrap().is_none());
        let ui = tree_paint::advance(&mut world, id, 0.,
            &[800., 600., 800., 600., 1., 0., 0., 0., 0.], &[0; 3], &[]).unwrap();
        let version = ui[1] as u32;
        let (live, _) = paint_order(&mut world, session, race, version, 0., None, None).unwrap();
        let rows = live.iter().map(|row| row.layer).collect::<Vec<_>>();
        assert_eq!(rows, openkart_race_hud::commands::retained_layers(3).collect::<Vec<_>>());
        let first = live[1].dashboard_panel.as_ref().unwrap();
        assert_eq!(first.node, 2);
        assert_eq!(first.viewport, [10., 20., 40., 40.]);
        assert_eq!(first.steps, [PanelPass::ClearDepth, PanelPass::Draw, PanelPass::ClearDepth]);
        assert!(live[3].dashboard_panel.is_none());
        assert_eq!(live[5].dashboard_panel.as_ref().unwrap().steps, [PanelPass::Draw, PanelPass::ClearDepth]);
        let historical = HistoricalFrame { time_ms: 4200., animation_time_ms: 4100. };
        let (history, _) = paint_order(&mut world, session, race, version, 1., Some(historical), None).unwrap();
        assert!(history.into_iter().filter_map(|row| row.dashboard_panel).all(|draw| draw.steps.is_empty()));
    }

    #[test]
    fn ghost_rank_motion_and_overview_use_the_retained_native_tree() {
        use openkart_native_ui::{tree, tree_paint};
        use openkart_race_hud::DisplayLayout;

        let mut world = World::new();
        world.init_resource::<crate::simulation::Owner>();
        crate::simulation::initialize(&mut world);
        world.init_resource::<race_lifecycle::Sessions>();
        let session = crate::simulation::begin(&mut world).unwrap();
        let race = race_lifecycle::create(&mut world, session, &[], false).unwrap();
        let tree_id = tree::create(&mut world, &json!({"root":1,"nodes":[
            {"id":1,"kind":"Window","attrs":[["windowSize","800 600"]],"meta":{},"children":[5,10,11,15]},
            {"id":5,"kind":"Panel","attrs":[["windowRect","0 0 80 80"],["visible","false"]],"meta":{"owner":true},"children":[]},
            {"id":10,"kind":"Panel","attrs":[["windowRect","0 0 80 75"]],"meta":{},"children":[]},
            {"id":11,"kind":"Panel","attrs":[["windowRect","0 0 80 23"]],"meta":{},"children":[12]},
            {"id":12,"kind":"Panel","attrs":[["windowRect","0 0 20 20"]],"meta":{"owner":true},"children":[]},
            {"id":15,"kind":"Panel","attrs":[["windowRect","30 30 50 50"]],"meta":{"owner":true},"children":[]}
        ]}).to_string()).unwrap();
        let request = |bind, local, ghost| {
            serde_json::from_value::<Request>(json!({
                "tree":tree_id, "bind":bind,
                "metrics":{"physicalSize":[800,600],"logicalSize":[800,600],"scaleFactor":1,"adaptive":false},
                "observation":{"lap":1,"totalLaps":3,"bestLapMs":0,"speedKmh":0,"gaugeRatio":0,
                    "gaugeFull":false,"slots":[-1,-1,0],"slotDisabled":[false,false,false],
                    "slotCount":2,"slotReordered":false,"slotWindowStartMs":-1,
                    "ghostRank":{"timeMs":0,"participants":[
                        {"id":"local","distance":local,"finished":false},
                        {"id":"ghost","distance":ghost,"finished":false}
                    ]}}
            })).unwrap()
        };
        let bind = json!({"pack":{},"rewindOverview":5,"rankBoard":{"gap":2,"rows":[
            {"id":"local","row":10,"height":75},
            {"id":"ghost","row":11,"height":23,"marker":12}
        ]}});
        let sample = |world: &mut World, request: Request, enter, reset| {
            let historical = request.historical;
            let result = plan(world, session, race, &frame(true), request, true, None, None)
                .unwrap().unwrap();
            tree::patch(world, tree_id, &result.patch.to_string()).unwrap();
            let layout = DisplayLayout::from_metrics([800, 600], 1., [800., 600.], false);
            let ui = tree_paint::advance(world, tree_id, 0., &layout.frame(), &[0, 0, 0], &[]).unwrap();
            let barriers = tree_paint::barriers(world, tree_id, ui[1] as u32).unwrap();
            let geometry = tree::geometry(world, tree_id).unwrap();
            let y = |node| tree::decode_geometry_bounds(&geometry, node).unwrap()[1];
            let (order, hidden) = paint_order(world, session, race, ui[1] as u32, 8200.75, historical, None)
                .unwrap();
            assert_eq!(hidden, reset);
            assert_eq!(order.len(), barriers.len() + 1);
            let draws = order
                .iter()
                .filter_map(|step| step.rewind_overview.clone().map(|draw| (step.layer, draw)))
                .collect::<Vec<_>>();
            if let Some(history) = historical {
                assert_eq!(draws, [(
                    openkart_race_hud::commands::RetainedLayer::Panel { segment: 0 },
                    RewindOverviewDraw { world_time_ms: history.time_ms, panel_time_ms: 8200, composition: None, enter }
                )]);
                assert!(paint_order(world, session, race, ui[1] as u32, 8200.75, None, None).is_err());
            } else {
                assert!(draws.is_empty());
            }
            (result.signals["localRank"].as_u64().unwrap(), barriers, [y(10), y(11)])
        };

        assert_eq!(sample(&mut world, request(bind, 20., 15.), false, false), (1, vec![12, 0, 15, 0], [0., 77.]));
        let historical = HistoricalFrame { time_ms: 0., animation_time_ms: 5. };
        assert_eq!(
            sample(&mut world, request(serde_json::Value::Null, 10., 15.).with_historical(Some(historical)), true, false),
            (2, vec![5, 0, 12, 0, 15, 0], [25., 0.])
        );
        assert_eq!(
            sample(&mut world, request(serde_json::Value::Null, 10., 15.).with_historical(Some(historical)), false, false),
            (2, vec![5, 0, 12, 0, 15, 0], [25., 0.])
        );
        assert_eq!(sample(&mut world, request(serde_json::Value::Null, 20., 15.), false, true), (1, vec![12, 0, 15, 0], [0., 77.]));
        assert_eq!(sample(&mut world, request(serde_json::Value::Null, 20., 15.), false, false), (1, vec![12, 0, 15, 0], [0., 77.]));
    }

    #[test]
    fn actual_native_tree_uses_stable_ids_and_race_owns_the_binding() {
        let mut world = World::new();
        world.init_resource::<crate::simulation::Owner>();
        crate::simulation::initialize(&mut world);
        world.init_resource::<race_lifecycle::Sessions>();
        let session = crate::simulation::begin(&mut world).unwrap();
        let race = race_lifecycle::create(&mut world, session, &[], false).unwrap();
        let other = race_lifecycle::create(&mut world, session, &[], false).unwrap();
        let tree = make_tree(&mut world, "lap");
        let nodes = HudPresentationNodes {
            pause: Some(12),
            ..Default::default()
        };
        let finish = FinishNodes {
            banner: Some(14),
            ..Default::default()
        };

        assert!(plan(
            &mut world,
            session,
            race,
            &frame(true),
            request(tree, Some(999)),
            false,
            Some(nodes),
            Some(finish)
        )
        .is_err());
        let unpresented = plan(
            &mut world,
            session,
            race,
            &frame(false),
            request(tree, Some(10)),
            false,
            Some(nodes),
            Some(finish),
        )
        .unwrap();
        assert!(unpresented.is_none());
        assert!(plan(
            &mut world,
            session,
            other,
            &frame(true),
            request(tree, Some(10)),
            false,
            None,
            None
        )
        .is_err());
        let initial = plan(
            &mut world,
            session,
            race,
            &frame(true),
            request(tree, None),
            false,
            None,
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(initial.signals["resetPanels"], true);
        assert_eq!(initial.signals["resetMinimap"], false);
        assert_eq!(initial.signals["minimapPass"], "viewport");
        assert_eq!(
            initial.patch["nodes"],
            json!([
                {"id":10,"attrsPatch":{"text":"2"}},
                {"id":12,"attrsPatch":{"visible":"false"}},
                {"id":14,"attrsPatch":{"visible":"false"}},
            ])
        );
        openkart_native_ui::tree::patch(&mut world, tree, &initial.patch.to_string()).unwrap();
        let repeat = plan(
            &mut world,
            session,
            race,
            &frame(true),
            request(tree, None),
            false,
            None,
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(repeat.patch["nodes"], json!([]));

        crate::engine_frame::discontinuity(&mut world, session, race).unwrap();
        let retry = plan(
            &mut world,
            session,
            race,
            &frame(true),
            request(tree, None),
            false,
            None,
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(retry.signals["resetPanels"], true);
        assert_eq!(retry.signals["resetMinimap"], true);
        assert_eq!(retry.patch, initial.patch);

        let replacement = make_tree(&mut world, "replacement");
        plan(
            &mut world,
            session,
            race,
            &frame(true),
            request(replacement, Some(10)),
            false,
            Some(nodes),
            Some(finish),
        )
        .unwrap();
        assert!(plan(
            &mut world,
            session,
            race,
            &frame(true),
            request(tree, None),
            false,
            None,
            None
        )
        .is_err());
        release_tree(&mut world, tree);
        assert!(plan(
            &mut world,
            session,
            race,
            &frame(true),
            request(replacement, None),
            false,
            None,
            None
        )
        .is_ok());
        release_tree(&mut world, replacement);
        assert!(plan(
            &mut world,
            session,
            race,
            &frame(true),
            request(replacement, None),
            false,
            None,
            None
        )
        .is_err());

        let entity = race_lifecycle::race_entity(&world, session, race).unwrap();
        plan(
            &mut world,
            session,
            race,
            &frame(true),
            request(replacement, Some(10)),
            false,
            Some(nodes),
            None,
        )
        .unwrap();
        let history = HistoricalFrame {
            time_ms: 20219.,
            animation_time_ms: 24500.,
        };
        let historical_request = || {
            let mut request = request(replacement, None).with_historical(Some(history));
            request.observation = serde_json::from_value(json!({
                "lap":1,"totalLaps":3,"bestLapMs":0,"speedKmh":92.2,"gaugeRatio":1,
                "gaugeFull":true,"slots":[-1,-1,0],"slotDisabled":[false,false,false],
                "slotCount":2,"slotReordered":true,"slotWindowStartMs":-1
            }))
            .unwrap();
            request
        };
        let revision = engine_frame::revision(&world, session, race).unwrap();
        let preview = plan(
            &mut world,
            session,
            race,
            &frame(true),
            historical_request(),
            false,
            None,
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            preview.patch["nodes"][0],
            json!({"id":10,"attrsPatch":{"text":"1"}})
        );
        assert_eq!(preview.signals["panelTimeMs"], 24500);
        assert_eq!(preview.signals["boost"]["full"], false);
        assert_eq!(
            engine_frame::revision(&world, session, race).unwrap(),
            revision
        );
        openkart_native_ui::tree::patch(&mut world, replacement, &preview.patch.to_string()).unwrap();

        // A retired tree releases both the bound live cache and the scratch
        // preview. The native race can bind a new tree and preview immediately.
        release_tree(&mut world, replacement);
        openkart_native_ui::tree::remove(&mut world, replacement).unwrap();
        assert!(world.get::<BoundHud>(entity).is_none());
        let mut rebound = historical_request();
        rebound.tree = make_tree(&mut world, "after preview release");
        rebound.bind = request(rebound.tree, Some(10)).bind;
        let preview = plan(
            &mut world,
            session,
            race,
            &frame(true),
            rebound,
            false,
            Some(nodes),
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(preview.signals["resetPanels"], true);
        race_lifecycle::command(&mut world, session, race, 9, &[]).unwrap();
        assert!(world.get::<BoundHud>(entity).is_none());
    }
}
