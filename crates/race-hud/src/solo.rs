//! Lifetime and wire inputs for a bound ordinary solo HUD.
use crate::{
    dashboard::Dashboard,
    finish::FinishNodes,
    orchestrator::{retained_sample_needs_reset, AttributeKind, MapPass, NodePatch},
    presentation::{HudPresentation, HudPresentationNodes},
    rank, tachometer, DisplayLayout, HudGroup, HudInput, HudStyle, OverlayNodes, PackNodes,
    RaceHud, Rect, SlotDefinitions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Binding {
    pack: PackNodes,
    #[serde(default)]
    overlay: OverlayNodes,
    #[serde(default)]
    groups: Vec<Group>,
    #[serde(default)]
    slot_definitions: Option<SlotDefinitions>,
    #[serde(default)]
    combined_lap: bool,
    #[serde(default)]
    dashboard: Option<DashboardBinding>,
    #[serde(default)]
    independent_boost: IndependentBoost,
    rank_board: Option<rank::Board>,
    rank_local: Option<LocalRankBinding>,
    nine_boost: Option<RetainedBoostBinding>,
    rewind_overview: Option<u32>,
    scoped_minimap: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    node: u32,
    rect: Rect,
    anchor: Option<Anchor>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Anchor {
    Left,
    Center,
    Minimap,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DashboardBinding {
    template: String,
    source: Value,
    #[serde(default)]
    geometry: Vec<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LocalRankBinding {
    row: u32,
    authored_visible: bool,
    ancestors_visible: Option<bool>,
    portrait_rect: Option<[f64; 4]>,
    anchor_group: Option<u32>,
}

impl LocalRankBinding {
    fn validate(&self, groups: &[Group], board: Option<&rank::Board>) -> Result<(), String> {
        if self
            .portrait_rect
            .is_some_and(|rect| !crate::rider_portrait::valid_rect(rect))
            || self
                .anchor_group
                .is_some_and(|node| !groups.iter().any(|group| group.node == node))
            || board.is_some_and(|board| !board.is_local_row(self.row))
        {
            return Err("Invalid ordinary local rank row binding".into());
        }
        Ok(())
    }

    fn add_signals(
        &self,
        signals: &mut Value,
        hud: &RaceHud,
        screen: bool,
        rank: Option<&rank::BoardFrame>,
    ) {
        let visible = crate::rider_portrait::visible(
            screen && self.ancestors_visible.unwrap_or(true),
            rank.is_some() || self.authored_visible,
        );
        signals["localRowVisible"] = visible.into();
        if let Some(mut rect) = self.portrait_rect.filter(|_| visible) {
            rect[0] += self
                .anchor_group
                .map_or(0., |node| hud.horizontal_offset(node));
            rect[1] += rank.map_or(0., |rank| rank.local_y);
            signals["portraitRect"] = json!(rect);
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetainedBoostBinding {
    template: Option<String>,
    source: Value,
    geometry: Vec<f64>,
}

impl RetainedBoostBinding {
    fn build(&self) -> Result<crate::retained_boost::RetainedNineBoost, String> {
        use crate::retained_boost::{RetainedNineBoost, NINE_SOLO_TEMPLATE};
        let template = self.template.as_deref().unwrap_or(NINE_SOLO_TEMPLATE);
        RetainedNineBoost::bind_template(&self.source, template, &self.geometry)?
            .ok_or_else(|| format!("{template}: missing retained boost nodes"))
    }
}

impl Binding {
    /// Check node identities against the actual retained tree before accepting
    /// this binding. Dashboard source rows use that same ID space.
    pub fn validate_nodes(
        &self,
        hud: HudPresentationNodes,
        finish: FinishNodes,
        contains: impl Fn(u32) -> bool,
    ) -> Result<(), String> {
        let p = &self.pack;
        let ids = [
            p.lap,
            p.total_lap,
            p.speed_text,
            p.speed_hand,
            p.mq_gauge,
            p.classic_rank,
            finish.banner,
            finish.panel,
            finish.times,
            finish.record,
            hud.screen,
            hud.pause,
            hud.cancel,
            hud.countdown,
            self.overlay.countdown,
            self.overlay.slot_background.map(|background| background.node),
            self.overlay.rank_number,
            self.overlay.rank_suffix,
            self.rewind_overview,
            self.rank_local.as_ref().map(|binding| binding.row),
        ]
        .into_iter()
        .chain(p.time)
        .chain(p.best)
        .chain(finish.time)
        .chain(finish.best)
        .flatten()
        .chain(self.overlay.slot_frames.iter().copied())
        .chain(self.overlay.slot_icons.iter().flat_map(|icons| {
            [
                icons.item6,
                icons.item14,
                icons.item_disabled6,
                icons.item_disabled14,
            ]
            .into_iter()
            .flatten()
            .chain(icons.extra_items.values().copied())
        }))
        .chain(self.groups.iter().map(|group| group.node))
        .chain(self.rank_board.iter().flat_map(rank::Board::nodes));
        for id in ids {
            if !contains(id) {
                return Err(format!("HUD node {id} is outside the retained tree"));
            }
        }
        if let Some(dashboard) = &self.dashboard {
            let nodes = dashboard.source["nodes"]
                .as_array()
                .ok_or("Missing dashboard rows")?;
            if !nodes.iter().any(|node| {
                crate::document::row_attr(node, "hudSourceTemplate") == Some(&dashboard.template)
            }) {
                return Err("No retained nodes for the selected dashboard template".into());
            }
            for node in nodes {
                let id = node["id"]
                    .as_u64()
                    .and_then(|value| u32::try_from(value).ok())
                    .ok_or("Invalid dashboard node ID")?;
                if !contains(id) {
                    return Err(format!("Dashboard node {id} is outside the retained tree"));
                }
            }
        }
        if let Some(binding) = &self.nine_boost {
            for id in binding.build()?.nodes() {
                if !contains(id) {
                    return Err(format!("HUD node {id} is outside the retained tree"));
                }
            }
        }
        Ok(())
    }

    fn build(
        &self,
        style: HudStyle,
        hud_nodes: HudPresentationNodes,
        finish: FinishNodes,
    ) -> Result<RaceHud, String> {
        let mut pack = self.pack.clone();
        pack.finish_panel = finish.banner;
        pack.result_panel = finish.panel;
        pack.result_times = finish.times;
        pack.new_record = finish.record;
        pack.result_time = finish.time;
        pack.result_best = finish.best;
        let mut overlay = self.overlay.clone();
        if let Some(background) = overlay.slot_background {
            if style.slot_style() != crate::SlotStyle::Classic
                || !background.valid()
                || overlay.slot_frames.contains(&background.node)
                || overlay
                    .slot_icons
                    .iter()
                    .any(|icons| icons.all().contains(&Some(background.node)))
            {
                return Err("Invalid classic slot background binding".into());
            }
        }
        if let Some(countdown) = hud_nodes.countdown {
            overlay.countdown = Some(countdown);
        }
        let groups = self
            .groups
            .iter()
            .map(|group| HudGroup {
                node: group.node,
                authored_rect: group.rect,
                anchor: group.anchor.map(|anchor| match anchor {
                    Anchor::Left => "left",
                    Anchor::Center => "center",
                    Anchor::Minimap => "minimap",
                }),
            })
            .collect();
        let mut hud = RaceHud::new(style, pack, overlay, groups);
        hud.set_combined_lap(self.combined_lap);
        if let Some(slots) = self.slot_definitions {
            hud.slot_definitions = slots;
        }
        if let Some(dashboard) = &self.dashboard {
            hud.bind_dashboard(
                Dashboard::bind(
                    &dashboard.source,
                    Some(&dashboard.template),
                    &dashboard.geometry,
                )?
                .ok_or("Missing HUD dashboard binding")?,
            );
        }
        if let Some(binding) = &self.nine_boost {
            if hud.dashboard_owns_boost() {
                return Err("Nine boost conflicts with a dashboard-owned gauge".into());
            }
            hud.bind_retained_boost(binding.build()?);
        }
        Ok(hud)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Metrics {
    physical_size: [u32; 2],
    logical_size: [f64; 2],
    scale_factor: f64,
    adaptive: bool,
    surface: Option<crate::display::HudSurface>,
}

impl Metrics {
    fn layout(&self) -> Result<DisplayLayout, String> {
        if self.physical_size.contains(&0)
            || !self
                .logical_size
                .iter()
                .all(|&value| value.is_finite() && value > 0.)
            || !self.scale_factor.is_finite()
            || self.scale_factor <= 0.
        {
            return Err("Invalid solo HUD viewport".into());
        }
        if let Some(surface) = self.surface {
            return surface.layout(self.physical_size, self.logical_size, self.adaptive);
        }
        Ok(DisplayLayout::from_metrics(
            self.physical_size,
            self.scale_factor,
            self.logical_size,
            self.adaptive,
        ))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Observation {
    lap: u32,
    total_laps: u32,
    best_lap_ms: f64,
    speed_kmh: f64,
    gauge_ratio: f64,
    gauge_full: bool,
    slots: [f64; 3],
    slot_disabled: [bool; 3],
    slot_count: usize,
    slot_reordered: bool,
    slot_window_start_ms: f64,
    dashboard: Option<tachometer::Input>,
    ghost_rank: Option<rank::Observation>,
}

/// The captured sample clock and the host's visual playback clock.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoricalFrame {
    pub time_ms: f64,
    pub animation_time_ms: f64,
}

impl HistoricalFrame {
    pub fn validate(self) -> Result<Self, String> {
        let range = 0.0..=f64::from(u32::MAX);
        if !range.contains(&self.time_ms) || !range.contains(&self.animation_time_ms) {
            return Err("Invalid historical race clocks".into());
        }
        Ok(self)
    }
}

impl Observation {
    pub fn touch_nitro_slots(&self) -> [bool; 3] {
        crate::touch::nitro_slots(
            self.slots
                .into_iter()
                .zip(self.slot_disabled)
                .take(self.slot_count),
        )
    }

    fn input(&self, presentation: HudPresentation, rank: Option<&rank::BoardFrame>) -> HudInput {
        HudInput {
            lap: self.lap,
            total_laps: self.total_laps,
            best_lap_ms: self.best_lap_ms,
            speed_kmh: self.speed_kmh,
            gauge_ratio: self.gauge_ratio,
            gauge_full: self.gauge_full,
            slots: self.slots,
            slot_disabled: self.slot_disabled,
            slot_count: self.slot_count,
            slot_reordered: self.slot_reordered,
            slot_window_start_ms: self.slot_window_start_ms,
            finished: presentation.finish.is_some(),
            rank: rank.map_or(1, |rank| rank.local_rank),
            ..HudInput::default()
        }
    }
}

/// The adapter registers where an independently loaded gauge draws.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
enum IndependentBoost {
    #[default]
    Scene,
    Retained,
    None,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
enum BoostUpdate {
    LiveScene,
    HistoricalScene,
    LiveRetained,
    HistoricalRetained,
}

#[derive(Clone, Copy)]
enum PresentationSample {
    Live,
    Historical,
}

impl PresentationSample {
    fn boost_update(self, independent: IndependentBoost, dashboard: bool) -> Option<BoostUpdate> {
        if dashboard {
            return None;
        }
        Some(match (independent, self) {
            (IndependentBoost::None, _) => return None,
            (IndependentBoost::Scene, Self::Live) => BoostUpdate::LiveScene,
            (IndependentBoost::Scene, Self::Historical) => BoostUpdate::HistoricalScene,
            (IndependentBoost::Retained, Self::Live) => BoostUpdate::LiveRetained,
            (IndependentBoost::Retained, Self::Historical) => BoostUpdate::HistoricalRetained,
        })
    }
}

pub struct FramePlan {
    pub patch: Value,
    pub signals: Value,
    boost_update: Option<BoostUpdate>,
}

struct MinimapPlan {
    scoped: bool,
    reset: bool,
}

impl FramePlan {
    pub fn uses_boost_overlay(&self) -> bool {
        matches!(
            self.boost_update,
            Some(BoostUpdate::LiveScene | BoostUpdate::HistoricalScene)
        )
    }

    fn from_hud(
        hud: &RaceHud,
        mut plan: crate::orchestrator::HudFramePlan,
        sample: PresentationSample,
        independent_boost: IndependentBoost,
        panel_time_ms: Option<u32>,
        reset_panels: bool,
        minimap: MinimapPlan,
        rank: Option<rank::BoardFrame>,
        rewind_overview: Option<(u32, bool)>,
        local_rank: Option<(&LocalRankBinding, bool)>,
    ) -> Result<Self, String> {
        let dashboard_owns_boost = hud.dashboard_owns_boost();
        let retained_boost = hud.has_retained_boost();
        let boost_update =
            sample.boost_update(independent_boost, dashboard_owns_boost || retained_boost);
        if let Some((node, visible)) = rewind_overview {
            plan.patches.push(NodePatch {
                node,
                kind: AttributeKind::Visible,
                value: visible.to_string(),
            });
        }
        let mut signals = json!({
            "panelPlays": plan.dashboard_plays,
            "panelTimeMs": panel_time_ms,
            "paintPlayPanels": matches!(sample, PresentationSample::Live),
            "minimapPass": MapPass::for_bounds(minimap.scoped, plan.minimap_rect.is_some()),
            "minimapRect": plan.minimap_rect,
            "resetMinimap": minimap.reset,
            "boost": {
                "dashboardOwned": dashboard_owns_boost,
                "ratio": plan.gauge_ratio,
                "full": plan.request_gauge_full && !retained_boost,
                "update": boost_update,
            },
            "resetPanels": reset_panels,
        });
        if let Some((binding, screen)) = local_rank {
            binding.add_signals(&mut signals, hud, screen, rank.as_ref());
        }
        let motions = if let Some(rank) = rank {
            signals["localRank"] = rank.local_rank.into();
            plan.patches.extend(rank.patches);
            rank.motions
        } else {
            Vec::new()
        };
        Ok(Self {
            patch: crate::presentation::native_ui_patch_with_motion(
                plan.patches,
                plan.horizontal_offsets,
                motions,
            ),
            signals,
            boost_update,
        })
    }
}

struct Preview {
    hud: RaceHud,
    frame: HistoricalFrame,
    generation: u32,
    dashboard_sample: Option<tachometer::Input>,
    rank_layout: rank::BoardLayout,
}

/// The actual race entity owns this adapter. Bind again when the NativeUI
/// identity or declared template bindings change.
pub struct SoloRaceHud {
    // The bound template is already decoded. Resets only copy its initial
    // HUD state, even when the scrub cursor moves back on every frame.
    seed: RaceHud,
    requires_dashboard: bool,
    nodes: HudPresentationNodes,
    hud: RaceHud,
    sample: Option<[u32; 2]>,
    panel_time_ms: Option<u32>,
    preview: Option<Preview>,
    rank_board: Option<rank::Board>,
    rank_layout: rank::BoardLayout,
    rank_local: Option<LocalRankBinding>,
    rewind_overview: Option<u32>,
    independent_boost: IndependentBoost,
    scoped_minimap: bool,
}

impl SoloRaceHud {
    pub fn dashboard_panel_paint(&self, node: u32) -> Option<crate::dashboard::PanelPaint> {
        self.hud.dashboard_panel_paint(node)
    }

    /// Resolve the retained overview only for the main HUD sample just planned.
    pub fn rewind_overview_for(
        &self,
        generation: u32,
        historical: Option<HistoricalFrame>,
    ) -> Result<Option<u32>, &'static str> {
        let Some(node) = self.rewind_overview else {
            return Ok(None);
        };
        let planned = self
            .preview
            .as_ref()
            .map(|preview| (preview.generation, preview.frame));
        if planned != historical.map(|frame| (generation, frame))
            || self.sample.is_none() && planned.is_none()
            || historical.is_none() && self.sample.is_some_and(|sample| sample[0] != generation)
        {
            return Err("Rewind overview requires the current bound HUD sample");
        }
        Ok(Some(node))
    }

    pub fn new(
        binding: Binding,
        style: HudStyle,
        nodes: HudPresentationNodes,
        finish: FinishNodes,
    ) -> Result<Self, String> {
        let hud = binding.build(style, nodes, finish)?;
        if let Some(board) = &binding.rank_board {
            board.validate()?;
        }
        if let Some(local) = &binding.rank_local {
            local.validate(&binding.groups, binding.rank_board.as_ref())?;
        }
        let scoped_minimap = binding.scoped_minimap.unwrap_or_else(|| {
            binding
                .groups
                .iter()
                .any(|group| matches!(group.anchor, Some(Anchor::Minimap)))
        });
        Ok(Self {
            seed: hud.clone(),
            requires_dashboard: binding.dashboard.is_some(),
            nodes,
            hud,
            sample: None,
            panel_time_ms: None,
            preview: None,
            rank_board: binding.rank_board,
            rank_layout: rank::BoardLayout::default(),
            rank_local: binding.rank_local,
            rewind_overview: binding.rewind_overview,
            independent_boost: binding.independent_boost,
            scoped_minimap,
        })
    }

    fn minimap_plan(&self, generation: u32, historical: bool, time: f64) -> MinimapPlan {
        // Both timelines draw into one minimap scene. Its selected sample
        // clock is truncated by the renderer and independent of panel playback.
        let previous = if let Some(preview) = &self.preview {
            Some((preview.generation, true, preview.frame.time_ms))
        } else {
            self.sample
                .zip(self.hud.last_presentation_time())
                .map(|([generation, _], time)| (generation, false, time))
        };
        MinimapPlan {
            scoped: self.scoped_minimap,
            reset: previous.is_some_and(|(prior_generation, prior_historical, prior_time)| {
                prior_generation != generation
                    || retained_sample_needs_reset(
                        (prior_historical, prior_time.trunc()),
                        (historical, time.trunc()),
                    )
            }),
        }
    }

    pub fn plan(
        &mut self,
        revision: [u32; 2],
        presentation: HudPresentation,
        metrics: &Metrics,
        observation: Observation,
        refresh: bool,
    ) -> Result<FramePlan, String> {
        let layout = metrics.layout()?;
        if self.requires_dashboard && observation.dashboard.is_none() {
            return Err("Missing admitted dashboard observation".into());
        }
        let returned_live = self.preview.is_some();
        let restarted = self.sample.is_some_and(|sample| sample[0] != revision[0]);
        let minimap = self.minimap_plan(revision[0], false, presentation.timing.time_ms);
        if restarted {
            self.hud = self.seed.clone();
            self.panel_time_ms = None;
            self.rank_layout = rank::BoardLayout::default();
        }
        if refresh || restarted || returned_live {
            self.hud.invalidate_patches();
        }
        let new_sample = self.sample != Some(revision);
        // Cancel and restore may both deliver another revision before the
        // next driving frame. Its edges belong to a sample already shown.
        let emit_edges = new_sample && !presentation.timing.paused && !returned_live;
        let dashboard = observation
            .dashboard
            .as_ref()
            .filter(|_| emit_edges || self.panel_time_ms.is_none());
        let rank = plan_rank(
            self.rank_board.as_ref(),
            &mut self.rank_layout,
            &observation,
            presentation.timing.time_ms,
            presentation.timing.time_ms,
            refresh || returned_live,
        )?;
        let plan = self.hud.plan_solo_sampled(
            observation.input(presentation, rank.as_ref()),
            dashboard,
            &layout,
            presentation,
            self.nodes,
            emit_edges,
        )?;
        if let Some(dashboard) = dashboard {
            self.panel_time_ms = Some(dashboard.frame_tick_ms);
        }
        let reset_panels = self.sample.is_none() || restarted;
        self.sample = Some(revision);
        self.preview = None;
        let overview = self
            .rewind_overview
            .filter(|_| reset_panels || refresh || returned_live)
            .map(|node| (node, false));
        FramePlan::from_hud(
            &self.hud,
            plan,
            PresentationSample::Live,
            self.independent_boost,
            self.panel_time_ms,
            reset_panels,
            minimap,
            rank,
            overview,
            self.rank_local
                .as_ref()
                .map(|row| (row, presentation.screen_visible)),
        )
    }

    pub fn plan_historical(
        &mut self,
        generation: u32,
        frame: HistoricalFrame,
        presentation: HudPresentation,
        metrics: &Metrics,
        mut observation: Observation,
        refresh: bool,
    ) -> Result<FramePlan, String> {
        let frame = frame.validate()?;
        let layout = metrics.layout()?;
        if self.requires_dashboard && observation.dashboard.is_none() {
            return Err("Missing historical dashboard observation".into());
        }
        let minimap = self.minimap_plan(generation, true, frame.time_ms);

        // Dashboard state uses the selected timeline. The panel clock is the
        // separate playback clock, which can rebase at a scrub landing.
        let reset = self.preview.as_ref().is_none_or(|preview| {
            preview.generation != generation
                || frame.time_ms < preview.frame.time_ms
                || frame.animation_time_ms < preview.frame.animation_time_ms
        });
        if reset {
            // The dashboard resets when selected time goes backward. Seats
            // use the playback clock and only reset when that clock rebases.
            let rank_layout = self
                .preview
                .take()
                .filter(|preview| {
                    preview.generation == generation
                        && frame.animation_time_ms >= preview.frame.animation_time_ms
                })
                .map(|preview| preview.rank_layout)
                .unwrap_or_default();
            self.preview = Some(Preview {
                hud: self.seed.clone(),
                frame,
                generation,
                dashboard_sample: None,
                rank_layout,
            });
        }
        let preview = self.preview.as_mut().expect("historical HUD owner");
        if reset || refresh {
            preview.hud.invalidate_patches();
        }
        if let Some(dashboard) = &mut observation.dashboard {
            dashboard.frame_tick_ms = frame.time_ms as u32;
            dashboard.drain = None;
        }
        let sample_dashboard = preview.dashboard_sample != observation.dashboard;
        let rank = plan_rank(
            self.rank_board.as_ref(),
            &mut preview.rank_layout,
            &observation,
            frame.time_ms,
            frame.animation_time_ms,
            refresh,
        )?;
        let plan = preview.hud.plan_solo_sampled(
            observation.input(presentation, rank.as_ref()),
            observation.dashboard.as_ref().filter(|_| sample_dashboard),
            &layout,
            presentation,
            self.nodes,
            false,
        )?;
        preview.frame = frame;
        preview.dashboard_sample = observation.dashboard;
        FramePlan::from_hud(
            &preview.hud,
            plan,
            PresentationSample::Historical,
            self.independent_boost,
            Some(frame.animation_time_ms as u32),
            reset,
            minimap,
            rank,
            self.rewind_overview
                .filter(|_| reset || refresh)
                .map(|node| (node, true)),
            self.rank_local
                .as_ref()
                .map(|row| (row, presentation.screen_visible)),
        )
    }
}

fn plan_rank(
    board: Option<&rank::Board>,
    layout: &mut rank::BoardLayout,
    observation: &Observation,
    sample_time: f64,
    layout_time: f64,
    refresh: bool,
) -> Result<Option<rank::BoardFrame>, String> {
    match (board, observation.ghost_rank.as_ref()) {
        (Some(board), Some(observation)) => board
            .plan(layout, observation, sample_time, layout_time, refresh)
            .map(Some),
        (None, None) => Ok(None),
        _ => Err("Ghost rank samples require the bound roster on each frame".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::{HudTiming, PauseMenuInput};

    fn request(tick: u32, speed: f64) -> Observation {
        serde_json::from_value(json!({
            "lap": 1, "totalLaps": 3, "bestLapMs": 0, "speedKmh": speed,
            "gaugeRatio": 0.4, "gaugeFull": false, "slots": [-1, -1, 0],
            "slotDisabled": [false, false, false], "slotCount": 2,
            "slotReordered": false, "slotWindowStartMs": -1,
            "dashboard": {"frameTickMs": tick, "displaySpeed": speed, "autoChargeLowSpeed": 80}
        }))
        .unwrap()
    }

    fn patch(plan: &FramePlan, node: u32, attribute: &str) -> Option<String> {
        plan.patch["nodes"]
            .as_array()?
            .iter()
            .find(|row| row["id"] == node)?["attrsPatch"][attribute]
            .as_str()
            .map(str::to_owned)
    }

    fn nine_hud() -> SoloRaceHud {
        let template = "gui_/tachometer/nine/tacho.bml";
        let rows: Vec<_> = ["kmh", "kmh2", "sideEffect"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                json!({"id": 2 + index, "kind": if index == 2 {"Play1SPanel"} else {"Panel"},
                "attrs": [["name", name], ["hudSourceTemplate", template]], "children": []})
            })
            .collect();
        let binding = serde_json::from_value(json!({
            "pack": {"speedText": 2, "lap": 1},
            "overlay": {"slotIcons":[{"item6":8}]},
            "dashboard": {"template": template, "source": {"nodes": rows}}
        }))
        .unwrap();
        SoloRaceHud::new(
            binding,
            HudStyle::Modern,
            HudPresentationNodes {
                pause: Some(7),
                ..Default::default()
            },
            FinishNodes::default(),
        )
        .unwrap()
    }

    fn metrics() -> Metrics {
        Metrics {
            physical_size: [1200, 900],
            logical_size: [800., 600.],
            scale_factor: 2.,
            adaptive: false,
            surface: None,
        }
    }

    fn presentation(time_ms: f64, paused: bool) -> HudPresentation {
        HudPresentation::new(
            HudTiming {
                phase: if paused { 5 } else { 2 },
                time_ms,
                paused,
                ..Default::default()
            },
            true,
            PauseMenuInput::default(),
        )
    }

    #[test]
    fn solo_minimap_pass_matches_legacy_scope_and_retains_projected_bounds() {
        use crate::orchestrator::RetainedDocument;

        for (scoped, has_window) in [(false, false), (true, false), (true, true)] {
            let groups = if has_window {
                json!([{"node": 1, "anchor": "minimap", "rect": {
                    "x": 20, "y": 10, "width": 120, "height": 100
                }}])
            } else {
                json!([])
            };
            let binding = serde_json::from_value(json!({
                "pack": {}, "groups": groups, "scopedMinimap": scoped
            }))
            .unwrap();
            let mut hud = SoloRaceHud::new(
                binding, HudStyle::Classic, HudPresentationNodes::default(), FinishNodes::default(),
            )
            .unwrap();
            let mut metrics = metrics();
            metrics.physical_size = [800, 600];
            metrics.scale_factor = 1.;
            let frame = hud
                .plan([0, 0], presentation(0., false), &metrics, request(0, 0.), false)
                .unwrap();
            let legacy = RetainedDocument {
                scoped_map: scoped,
                modern_slots: false,
                hidden: false,
                custom_art: false,
                item_race: false,
            };
            assert_eq!(frame.signals["minimapPass"], json!(legacy.map_pass(has_window)));
            assert_eq!(
                frame.signals["minimapRect"],
                if has_window { json!([20., 10., 120., 100.]) } else { Value::Null }
            );
        }
    }

    #[test]
    fn solo_minimap_reset_uses_selected_samples_without_resetting_live_panels() {
        let mut hud = nine_hud();
        let metrics = metrics();
        let live = |hud: &mut SoloRaceHud, generation, revision, time, paused| {
            hud.plan(
                [generation, revision],
                presentation(time, paused),
                &metrics,
                request(time as u32, 60.),
                false,
            )
            .unwrap()
            .signals
        };
        let preview = |hud: &mut SoloRaceHud, time, animation_time_ms| {
            hud.plan_historical(
                0,
                HistoricalFrame { time_ms: time, animation_time_ms },
                presentation(time, true),
                &metrics,
                request(time as u32, 35.),
                false,
            )
            .unwrap()
            .signals
        };
        let first = live(&mut hud, 0, 1, 5285., false);
        assert_eq!(first["resetPanels"], true);
        assert_eq!(first["resetMinimap"], false);
        assert_eq!(live(&mut hud, 0, 2, 5285., true)["resetMinimap"], false);
        assert_eq!(preview(&mut hud, 3219.9, 6000.)["resetMinimap"], true);
        let rebase = preview(&mut hud, 3219.1, 5900.);
        assert_eq!(rebase["resetPanels"], true);
        assert_eq!(rebase["resetMinimap"], false);
        assert_eq!(preview(&mut hud, 3220., 6000.)["resetMinimap"], false);
        assert_eq!(preview(&mut hud, 3219., 6100.)["resetMinimap"], true);
        let cancel = live(&mut hud, 0, 3, 5285., false);
        assert_eq!(cancel["resetMinimap"], true);
        assert_eq!(cancel["resetPanels"], false);
        assert_eq!(cancel["panelTimeMs"], 5285);
        assert_eq!(live(&mut hud, 0, 3, 5285., false)["resetMinimap"], false);
        assert_eq!(preview(&mut hud, 3219., 6200.)["resetMinimap"], true);
        assert_eq!(live(&mut hud, 1, 4, 3219., false)["resetMinimap"], true);
        assert_eq!(live(&mut hud, 1, 4, 3219., false)["resetMinimap"], false);
        assert_eq!(live(&mut hud, 2, 5, 0., false)["resetMinimap"], true);
    }

    #[test]
    fn p1243_rank_portrait_uses_authored_child_and_selected_seat() {
        let create = |rank_board: Value, authored_visible: bool, ancestors_visible: bool| {
            let binding: Binding = serde_json::from_value(json!({
                "pack": {"classicRank":7},
                "rankBoard": rank_board,
                "rankLocal": {"row": 21, "authoredVisible": authored_visible,
                    "ancestorsVisible": ancestors_visible, "portraitRect": [36,181,58,58], "anchorGroup": 10},
                "groups":[
                    {"node":10,"rect":{"x":30,"y":179,"width":100,"height":62}},
                    {"node":11,"rect":{"x":900,"y":120,"width":100,"height":80},"anchor":"minimap"}
                ]
            })).unwrap();
            let nodes = HudPresentationNodes::default();
            let finish = FinishNodes::default();
            assert!(binding
                .validate_nodes(nodes, finish, |id| id != 21)
                .is_err());
            SoloRaceHud::new(binding, HudStyle::Classic, nodes, finish).unwrap()
        };
        let mut plain = create(Value::Null, true, true);
        let mut native = metrics();
        native.logical_size = [1024., 768.];
        let first = plain
            .plan(
                [0, 0],
                presentation(0., false),
                &native,
                request(0, 0.),
                false,
            )
            .unwrap();
        assert_eq!(first.signals["portraitRect"], json!([36., 181., 58., 58.]));
        assert_eq!(first.signals["localRowVisible"], true);
        let mut hidden = create(Value::Null, false, true);
        let plain_hidden = hidden
            .plan(
                [0, 0],
                presentation(0., false),
                &native,
                request(0, 0.),
                false,
            )
            .unwrap();
        assert_eq!(plain_hidden.signals["localRowVisible"], false);
        assert!(plain_hidden.signals.get("portraitRect").is_none());

        let board = json!({"gap":6,"rows":[
            {"id":"local","row":21,"height":62},
            {"id":"ghost","row":22,"height":20}
        ]});
        let mut ghost = create(board.clone(), false, true);
        native.adaptive = true;
        native.surface = Some(crate::display::HudSurface {
            size: [1360., 768.],
            origin: [164., 0.],
            ratio: 1.,
        });
        let observe = |time: f64, local: f64, ghost: f64| {
            let mut obs = request(time as u32, 30.);
            obs.ghost_rank = Some(
                serde_json::from_value(json!({"timeMs":time,"participants":[
                    {"id":"local","distance":local,"finished":false},
                    {"id":"ghost","distance":ghost,"finished":false}
                ]}))
                .unwrap(),
            );
            obs
        };
        let mut hidden_board = create(board, true, false);
        let hidden = hidden_board
            .plan(
                [0, 1],
                presentation(600., false),
                &native,
                observe(600., 30., 40.),
                false,
            )
            .unwrap();
        assert_eq!(hidden.signals["localRank"], 2);
        assert_eq!(hidden.signals["localRowVisible"], false);
        let live = ghost
            .plan(
                [0, 1],
                presentation(600., false),
                &native,
                observe(600., 30., 40.),
                false,
            )
            .unwrap();
        let rect = |plan: &FramePlan| {
            plan.signals["portraitRect"]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| n.as_f64().unwrap())
                .collect::<Vec<_>>()
        };
        let wide_x = 36. + 30. * (1360. / 1024. - 1.) - 164.;
        assert_eq!(rect(&live), [wide_x, 207., 58., 58.]);
        assert_eq!(live.signals["localRowVisible"], true);
        assert_eq!(live.signals["localRank"], 2);
        assert_eq!(
            live.signals["minimapRect"][0],
            1360. - 24. * 1360. / 1024. - 100.
        );
        let history = ghost
            .plan_historical(
                0,
                HistoricalFrame {
                    time_ms: 300.,
                    animation_time_ms: 660.,
                },
                presentation(300., false),
                &native,
                observe(300., 60., 20.),
                false,
            )
            .unwrap();
        assert_eq!(rect(&history), [wide_x, 181., 58., 58.]);
        let cancel = ghost
            .plan(
                [0, 2],
                presentation(610., false),
                &native,
                observe(610., 40., 30.),
                false,
            )
            .unwrap();
        assert_eq!(cancel.signals["localRank"], 1);
        assert_eq!(rect(&cancel), [wide_x, 207., 58., 58.]);
        let mut end = presentation(630., false);
        end.screen_visible = false;
        let off = ghost
            .plan([0, 3], end, &native, observe(630., 40., 30.), false)
            .unwrap();
        assert_eq!(off.signals["localRowVisible"], false);
        assert!(off.signals.get("portraitRect").is_none());
        native.adaptive = false;
        native.surface = None;
        let retry = ghost
            .plan(
                [1, 4],
                presentation(0., false),
                &native,
                observe(0., 40., 30.),
                false,
            )
            .unwrap();
        assert_eq!(rect(&retry), [36., 181., 58., 58.]);
    }

    #[test]
    fn solo_ht_slot_background_uses_the_leftmost_authored_seat() {
        let binding = || {
            serde_json::from_value::<Binding>(json!({
                "pack": {}, "overlay": {
                    "slotFrames": [2, 3], "slotIcons": [{"item6": 4}],
                    "slotBackground": {"node": 1, "width": 160, "height": 93, "offset": [-12, -12]}
                }
            }))
            .unwrap()
        };
        let nodes = HudPresentationNodes::default();
        let finish = FinishNodes::default();
        assert!(binding().validate_nodes(nodes, finish, |id| id != 1).is_err());
        assert!(SoloRaceHud::new(binding(), HudStyle::Modern, nodes, finish).is_err());
        let mut hud = SoloRaceHud::new(binding(), HudStyle::Classic, nodes, finish).unwrap();
        let mut frame = |revision, tick, count, reorder| {
            let mut obs = request(tick, 60.);
            obs.slots[0] = 6.;
            obs.slot_count = count;
            obs.slot_reordered = reorder;
            hud.plan(
                [0, revision],
                presentation(f64::from(tick), false),
                &metrics(),
                obs,
                false,
            )
            .unwrap()
        };
        let first = frame(1, 100, 2, false);
        assert_eq!(patch(&first, 1, "windowRect").as_deref(), Some("18 -2 178 91"));
        assert_eq!(patch(&first, 1, "visible").as_deref(), Some("true"));
        assert_eq!(patch(&first, 2, "windowRect").as_deref(), Some("94 10 166 82"));
        let swap = frame(2, 200, 2, true);
        assert_ne!(patch(&swap, 4, "windowRect"), patch(&first, 4, "windowRect"));
        assert_eq!(patch(&swap, 1, "windowRect"), None);
        assert_eq!(patch(&frame(3, 300, 0, false), 1, "visible").as_deref(), Some("false"));
        assert_eq!(patch(&frame(4, 400, 1, false), 1, "visible").as_deref(), Some("true"));
    }

    #[test]
    fn solo_retained_boost_patches_history_without_a_host_gauge_update() {
        for template in [
            None,
            Some("stage_/speedIndiGame/boostGaugeTransformer.bml"),
            Some("stage_/speedIndiGame/boostGauge.bml"),
        ] {
            check_retained_boost(template);
        }
    }

    fn check_retained_boost(template: Option<&str>) {
        let source_template = template.unwrap_or(crate::retained_boost::NINE_SOLO_TEMPLATE);
        let rows = ["gauge", "bar", "full"].iter().enumerate().map(|(index, name)| {
            json!({"id": index+1,"attrs":[["name",name],["hudSourceTemplate",source_template]]})
        }).collect::<Vec<_>>();
        let mut geometry = vec![0.; 34];
        geometry[..5].copy_from_slice(&[1., 34., 10., 149., 14.]);
        geometry[17..22].copy_from_slice(&[2., 0., 6., 8., 19.]);
        let binding: Binding = serde_json::from_value(json!({
            "pack": {}, "nineBoost":{"template":template,"source":{"nodes":rows},"geometry":geometry}
        }))
        .unwrap();
        let nodes = HudPresentationNodes::default();
        let finish = FinishNodes::default();
        assert!(binding.validate_nodes(nodes, finish, |id| id != 3).is_err());
        let mut hud = SoloRaceHud::new(binding, HudStyle::Classic, nodes, finish).unwrap();
        let replay = |time: u32, ratio: f64, full: bool| {
            let mut obs = request(time, 70.);
            obs.dashboard = None;
            obs.gauge_ratio = ratio;
            obs.gauge_full = full;
            obs
        };
        let half = hud
            .plan(
                [0, 1],
                presentation(100., false),
                &metrics(),
                replay(100, 0.5, false),
                false,
            )
            .unwrap();
        assert_eq!(patch(&half, 1, "hudFillX").as_deref(), Some("0.495"));
        assert_eq!(patch(&half, 3, "visible").as_deref(), Some("false"));
        assert_eq!(half.signals["boost"]["update"], Value::Null);
        let pending = hud
            .plan(
                [0, 2],
                presentation(200., false),
                &metrics(),
                replay(200, 1., false),
                false,
            )
            .unwrap();
        assert_eq!(patch(&pending, 1, "hudFillX").as_deref(), Some("0.99"));
        assert_eq!(patch(&pending, 3, "visible"), None);
        let full = hud
            .plan(
                [0, 3],
                presentation(400., false),
                &metrics(),
                replay(400, 0., true),
                false,
            )
            .unwrap();
        assert_eq!(patch(&full, 1, "hudFillX"), None);
        assert_eq!(patch(&full, 3, "visible").as_deref(), Some("true"));
        assert_eq!(full.signals["boost"]["full"], false);
        let redraw = hud
            .plan(
                [0, 3],
                presentation(500., false),
                &metrics(),
                replay(400, 0., true),
                false,
            )
            .unwrap();
        assert_eq!(
            patch(&redraw, 1, "hudFillX").unwrap().parse::<f32>().unwrap(),
            0.99 * 0.9
        );
        let history = hud
            .plan_historical(
                0,
                HistoricalFrame {
                    time_ms: 150.,
                    animation_time_ms: 950.,
                },
                presentation(150., true),
                &metrics(),
                replay(150, 0., true),
                false,
            )
            .unwrap();
        assert_eq!(patch(&history, 1, "hudFillX").as_deref(), Some("0"));
        assert_eq!(patch(&history, 3, "visible").as_deref(), Some("false"));
        assert_eq!(history.signals["boost"]["update"], Value::Null);
        let cancel = hud
            .plan(
                [0, 4],
                presentation(500., false),
                &metrics(),
                replay(500, 0., false),
                false,
            )
            .unwrap();
        assert_eq!(patch(&cancel, 3, "visible").as_deref(), Some("true"));
        let retry = hud
            .plan(
                [1, 5],
                presentation(0., false),
                &metrics(),
                replay(0, 0., false),
                false,
            )
            .unwrap();
        assert_eq!(patch(&retry, 3, "visible").as_deref(), Some("false"));
    }

    #[test]
    fn solo_x_dashboard_fills_before_settlement_and_drains_only_on_receipt() {
        let template = "gui_/tachometer/dual/tacho.bml";
        let rows: Vec<_> = [
            "indiBoostBar",
            "indiBoostFullFrame",
            "indiBoostMask1",
            "indiBoostMask2",
            "indiBoostMask3",
            "teamBoostBar",
            "teamBoostMask1",
            "teamBoostMask2",
            "teamBoostMask3",
        ]
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            json!({"id": index + 1, "attrs": [["name", name], ["visible", "false"],
                ["hudSourceTemplate", template], ["indiGaugeDegree", "194"]]})
        })
        .collect();
        for pending_ratio in [1., 0.9992] {
            let binding = serde_json::from_value(json!({
                "pack": {}, "dashboard": {"template": template, "source": {"nodes": rows}}
            }))
            .unwrap();
            let mut hud = SoloRaceHud::new(
                binding,
                HudStyle::Classic,
                HudPresentationNodes::default(),
                FinishNodes::default(),
            )
            .unwrap();
            let mut frame = |revision, tick: u32, ratio, full| {
                let mut obs = request(tick, 70.);
                obs.gauge_ratio = ratio;
                obs.gauge_full = full;
                obs.dashboard.as_mut().unwrap().main_ratio = ratio;
                hud.plan(
                    [0, revision],
                    presentation(tick.into(), false),
                    &metrics(),
                    obs,
                    false,
                )
                .unwrap()
            };
            let pending = frame(1, 100, pending_ratio, false);
            let arc = patch(&pending, 1, "defaultVal")
                .unwrap()
                .parse::<f32>()
                .unwrap();
            assert_eq!(arc, pending_ratio as f32 * 194.);
            assert_eq!(patch(&pending, 2, "visible").as_deref(), Some("false"));
            assert_eq!(pending.signals["boost"]["full"], false);

            let settled = frame(2, 116, 0., true);
            assert_eq!(patch(&settled, 2, "visible").as_deref(), Some("true"));
            assert_eq!(settled.signals["boost"]["full"], true);
            let sweep = |elapsed: f32| (1. - elapsed / 500.) * 194.;
            let assert_arc = |plan: &FramePlan, expected: f32| {
                for node in [1, 3, 4, 5] {
                    let value = patch(plan, node, "defaultVal").unwrap().parse::<f32>().unwrap();
                    assert_eq!(value, expected);
                }
            };
            assert_arc(&settled, sweep(16.));
            let redraw = frame(2, 116, 0., true);
            assert_eq!(redraw.signals["boost"]["full"], false);
            assert_eq!(patch(&redraw, 2, "visible"), None);
            assert_eq!(patch(&redraw, 1, "defaultVal"), None);
            let draining = frame(3, 592, 0.4, false);
            assert_arc(&draining, sweep(492.));
            let expired = frame(4, 600, 0.41, false);
            assert_eq!(patch(&expired, 2, "visible").as_deref(), Some("false"));
            assert_arc(&expired, 0.);
            let charging = frame(5, 616, 0.42, false);
            assert_arc(&charging, 0.42_f32 * 194.);
        }
    }

    #[test]
    fn solo_samples_emit_one_play_and_keep_paused_dashboard_and_retry_in_sync() {
        let mut hud = nine_hud();
        let metrics = metrics();
        let first = hud
            .plan(
                [0, 1],
                presentation(1., false),
                &metrics,
                request(1, 89.9),
                false,
            )
            .unwrap();
        assert_eq!(patch(&first, 3, "text").as_deref(), Some("089"));
        assert_eq!(first.signals["resetPanels"], true);
        assert_eq!(first.signals["paintPlayPanels"], true);
        let alarm = hud
            .plan(
                [0, 2],
                presentation(401., false),
                &metrics,
                request(401, 89.9),
                false,
            )
            .unwrap();
        assert_eq!(alarm.signals["panelPlays"][0]["node"], 4);
        assert_eq!(alarm.signals["panelPlays"][0]["name"], "sideEffect");
        let repeat = hud
            .plan(
                [0, 2],
                presentation(401., false),
                &metrics,
                request(401, 89.9),
                false,
            )
            .unwrap();
        assert_eq!(repeat.signals["panelPlays"], json!([]));
        assert_eq!(repeat.patch["nodes"], json!([]));

        // A new engine revision while paused does not advance the panel clock
        // or sample dashboard values from behind the overlay.
        let paused = hud
            .plan(
                [0, 3],
                presentation(401., true),
                &metrics,
                request(640, 5.),
                true,
            )
            .unwrap();
        assert_eq!(paused.signals["panelTimeMs"], 401);
        assert_eq!(patch(&paused, 3, "text").as_deref(), Some("089"));
        assert_eq!(patch(&paused, 7, "visible").as_deref(), Some("true"));
        assert_eq!(paused.signals["panelPlays"], json!([]));

        let retry = hud
            .plan(
                [1, 3],
                presentation(1., false),
                &metrics,
                request(1, 5.),
                false,
            )
            .unwrap();
        assert_eq!(retry.signals["resetPanels"], true);
        assert_eq!(retry.signals["panelTimeMs"], 1);
        assert_eq!(patch(&retry, 2, "text").as_deref(), Some("005"));
        assert_eq!(patch(&retry, 7, "visible").as_deref(), Some("false"));
        assert_eq!(retry.signals["panelPlays"], json!([]));
    }

    #[test]
    fn historical_sampling_is_silent_and_leaves_the_live_dashboard_in_place() {
        let mut hud = nine_hud();
        let metrics = metrics();
        let live = |hud: &mut SoloRaceHud, revision, time: u32, observation| {
            hud.plan(
                revision,
                presentation(time.into(), false),
                &metrics,
                observation,
                false,
            )
            .unwrap()
        };
        let preview = |hud: &mut SoloRaceHud, time: f64, animation_time_ms, speed| {
            let mut observation = request(1, speed);
            observation.gauge_ratio = 1.;
            observation.gauge_full = true;
            observation.slot_reordered = true;
            observation.slots[0] = 6.;
            let frame = HistoricalFrame {
                time_ms: time,
                animation_time_ms,
            };
            let mut p = presentation(time, true);
            p.timing.phase = 2;
            p.pause_menu_visible = false;
            let plan = hud
                .plan_historical(0, frame, p, &metrics, observation, false)
                .unwrap();
            assert_eq!(plan.signals["boost"]["full"], false);
            assert_eq!(plan.signals["boost"]["ratio"], 1.);
            assert_eq!(plan.signals["panelTimeMs"], animation_time_ms as u32);
            assert_eq!(plan.signals["panelPlays"], json!([]));
            assert_eq!(plan.signals["paintPlayPanels"], false);
            assert_eq!(plan.signals["boost"]["update"], "historicalScene");
            plan
        };
        live(&mut hud, [0, 99], 21885, request(21885, 180.));
        let active = live(&mut hud, [0, 100], 22285, request(22285, 180.));
        assert_eq!(active.signals["panelPlays"][0]["name"], "sideEffect");

        let first = preview(&mut hud, 20219., 24400., 89.9);
        assert_eq!(patch(&first, 3, "text").as_deref(), Some("089"));
        assert_eq!(patch(&first, 4, "visible").as_deref(), Some("false"));
        assert_eq!(
            patch(&first, 8, "windowRect").as_deref(),
            Some("110 28 194 112")
        );
        assert_eq!(first.signals["resetPanels"], true);
        let advanced = preview(&mut hud, 20619., 24800., 89.9);
        assert_eq!(patch(&advanced, 4, "visible").as_deref(), Some("true"));
        assert_eq!(advanced.signals["resetPanels"], false);
        let reverse = preview(&mut hud, 19500., 25919., 55.);
        assert_eq!(patch(&reverse, 2, "text").as_deref(), Some("055"));
        assert_eq!(reverse.signals["resetPanels"], true);
        let landed = preview(&mut hud, 19500., 19500., 55.);
        assert_eq!(landed.signals["resetPanels"], true);
        let held = preview(&mut hud, 19500., 19500., 55.);
        assert_eq!(held.signals["resetPanels"], false);
        assert_eq!(held.patch["nodes"], json!([]));
        let other_point = preview(&mut hud, 19500., 19500., 60.);
        assert_eq!(patch(&other_point, 2, "text").as_deref(), Some("060"));

        // Native pause/resume controls may increment the simulation revision.
        let mut cancel_observation = request(22285, 180.);
        cancel_observation.gauge_full = true;
        let cancelled = live(&mut hud, [0, 102], 22285, cancel_observation);
        assert_eq!(patch(&cancelled, 3, "text").as_deref(), Some("180"));
        assert_eq!(patch(&cancelled, 4, "visible").as_deref(), Some("true"));
        assert_eq!(cancelled.signals["panelTimeMs"], 22285);
        assert_eq!(cancelled.signals["resetPanels"], false);
        assert_eq!(cancelled.signals["paintPlayPanels"], true);
        assert_eq!(cancelled.signals["boost"]["update"], "liveScene");
        assert_eq!(cancelled.signals["panelPlays"], json!([]));
        assert_eq!(cancelled.signals["boost"]["full"], false);
        assert!(hud.preview.is_none());
        let next = live(&mut hud, [0, 103], 22300, request(22300, 185.));
        assert_eq!(patch(&next, 3, "text").as_deref(), Some("185"));
        assert_eq!(next.signals["panelPlays"], json!([]));

        preview(&mut hud, 20219., 20219., 89.9);
        let mut restored_observation = request(20219, 89.9);
        restored_observation.gauge_ratio = 1.;
        restored_observation.gauge_full = true;
        let restored = live(&mut hud, [1, 104], 20219, restored_observation);
        assert_eq!(patch(&restored, 3, "text").as_deref(), Some("089"));
        assert_eq!(restored.signals["panelTimeMs"], 20219);
        assert_eq!(restored.signals["resetPanels"], true);
        assert_eq!(restored.signals["panelPlays"], json!([]));
        assert_eq!(restored.signals["boost"]["full"], false);
        assert!(hud.preview.is_none());
        let mut next_observation = request(20619, 89.9);
        next_observation.gauge_full = true;
        let next = live(&mut hud, [1, 105], 20619, next_observation);
        assert_eq!(next.signals["panelPlays"][0]["name"], "sideEffect");
        assert_eq!(next.signals["boost"]["full"], true);
    }

    #[test]
    fn historical_flat_dashboard_does_not_start_a_full_gauge_drain() {
        let template = "gui_/tachometer/v1/tacho.bml";
        let rows = [(1, "kmh"), (2, "indiBoostGauge"), (3, "indiBoostFullFrame"), (4, "boostFeatures")].map(|(id, name)| {
            json!({"id": id,
                "kind":"Panel","attrs":[["name",name],["hudSourceTemplate",template]],"children":[]})
        });
        let binding = serde_json::from_value(json!({
            "pack": {},
            "dashboard": {"template": template, "source": {"nodes": rows}}
        }))
        .unwrap();
        let mut hud = SoloRaceHud::new(
            binding,
            HudStyle::Modern,
            HudPresentationNodes::default(),
            FinishNodes::default(),
        )
        .unwrap();
        let observation = || {
            let mut observation = request(20000, 90.);
            observation.gauge_full = true;
            observation.gauge_ratio = 1.;
            let dashboard = observation.dashboard.as_mut().unwrap();
            dashboard.main_ratio = 0.4;
            dashboard.drain = Some(20000);
            observation
        };

        let live = hud
            .plan(
                [0, 100],
                presentation(20000., false),
                &metrics(),
                observation(),
                false,
            )
            .unwrap();
        assert_eq!(patch(&live, 3, "visible").as_deref(), Some("true"));
        let historical = hud
            .plan_historical(
                0,
                HistoricalFrame {
                    time_ms: 20000.,
                    animation_time_ms: 20000.,
                },
                presentation(20000., true),
                &metrics(),
                observation(),
                false,
            )
            .unwrap();
        assert_eq!(patch(&historical, 3, "visible").as_deref(), Some("false"));
        assert_eq!(historical.signals["boost"]["full"], false);
        assert_eq!(historical.signals["boost"]["dashboardOwned"], true);
        assert_eq!(historical.signals["boost"]["update"], Value::Null);
        assert!(!historical.uses_boost_overlay());
    }

    #[test]
    fn independent_boost_uses_one_paint_owner_for_live_and_history() {
        let metrics = metrics();
        for (binding, live_update, historical_update, overlay) in [
            ("scene", json!("liveScene"), json!("historicalScene"), true),
            (
                "retained",
                json!("liveRetained"),
                json!("historicalRetained"),
                false,
            ),
            ("none", Value::Null, Value::Null, false),
        ] {
            let binding = serde_json::from_value(json!({
                "pack": {}, "independentBoost": binding
            }))
            .unwrap();
            let mut hud = SoloRaceHud::new(
                binding,
                HudStyle::Classic,
                Default::default(),
                Default::default(),
            )
            .unwrap();
            let observation = |ratio, full| {
                let mut observed = request(22000, 100.);
                observed.gauge_full = full;
                observed.gauge_ratio = ratio;
                observed
            };
            let pending = hud
                .plan([0, 1], presentation(21900., false), &metrics, observation(1., false), false)
                .unwrap();
            assert_eq!(pending.signals["boost"]["ratio"], 1.);
            assert_eq!(pending.signals["boost"]["update"], live_update);
            assert_eq!(pending.signals["boost"]["full"], false);
            let live = hud
                .plan([0, 2], presentation(22000., false), &metrics, observation(0., true), false)
                .unwrap();
            assert_eq!(live.uses_boost_overlay(), overlay);
            assert_eq!(live.signals["boost"]["update"], live_update);
            assert_eq!(live.signals["boost"]["full"], true);
            let repeated = hud
                .plan([0, 2], presentation(22000., false), &metrics, observation(0., true), false)
                .unwrap();
            assert_eq!(repeated.signals["boost"]["full"], false);

            let history = hud
                .plan_historical(
                    0,
                    HistoricalFrame {
                        time_ms: 19000.,
                        animation_time_ms: 23000.,
                    },
                    presentation(19000., true),
                    &metrics,
                    observation(0.25, true),
                    false,
                )
                .unwrap();
            assert_eq!(history.uses_boost_overlay(), overlay);
            assert_eq!(history.signals["boost"]["update"], historical_update);
            assert_eq!(history.signals["boost"]["ratio"], 0.25);
            assert_eq!(history.signals["boost"]["full"], false);

            let cancel = hud
                .plan([0, 3], presentation(22000., false), &metrics, observation(0.75, true), false)
                .unwrap();
            assert_eq!(cancel.signals["boost"]["update"], live_update);
            assert_eq!(cancel.signals["boost"]["ratio"], 0.75);
            assert_eq!(cancel.signals["boost"]["full"], false);
            assert_eq!(cancel.signals["resetPanels"], false);
        }
    }

    #[test]
    fn ghost_rank_historical_motion_republishes_live_seats_and_resets_on_confirm() {
        for style in [HudStyle::Classic, HudStyle::Modern] {
            let classic = style == HudStyle::Classic;
            let binding = serde_json::from_value(json!({
                "pack":{"classicRank": if classic { Some(20) } else { None }},
                "overlay":{
                    "rankNumber": if classic { None } else { Some(20) },
                    "rankSuffix": if classic { None } else { Some(21) }
                },
                "rankBoard": {"gap":2,"rows":[
                    {"id":"local","row":10,"height":75,"rank": if classic { None } else { Some(22) }},
                    {"id":"ghost","row":11,"height":23,"name":12,"marker":13,
                        "rank": if classic { None } else { Some(23) }}
                ]},
                "rewindOverview":30
            })).unwrap();
            let mut hud = SoloRaceHud::new(
                binding,
                style,
                HudPresentationNodes::default(),
                FinishNodes::default(),
            )
            .unwrap();
            let observation = |time, distances: [f64; 2], finished| {
                let mut obs = request(time as u32, 100.);
                obs.ghost_rank = Some(
                    serde_json::from_value(json!({
                        "timeMs":time, "participants":[
                            {"id":"local", "distance":distances[0], "finished":false},
                            {"id":"ghost", "distance":distances[1], "finished":finished},
                        ],
                    }))
                    .unwrap(),
                );
                obs
            };
            let live = |hud: &mut SoloRaceHud, revision, time, distances: [f64; 2]| {
                hud.plan(
                    revision,
                    presentation(time, false),
                    &metrics(),
                    observation(time, distances, false),
                    false,
                )
                .unwrap()
            };
            let preview =
                |hud: &mut SoloRaceHud, time, visual_time, distances: [f64; 2], finished| {
                    hud.plan_historical(
                        0,
                        HistoricalFrame {
                            time_ms: time,
                            animation_time_ms: visual_time,
                        },
                        presentation(time, true),
                        &metrics(),
                        observation(time, distances, finished),
                        false,
                    )
                    .unwrap()
                };
            let seat = |frame: &FramePlan, node| {
                frame.patch["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|row| row["id"] == node)
                    .and_then(|row| row["metaPatch"]["motion"]["offset"][1].as_f64())
            };
            let first = live(&mut hud, [0, 1], 18561., [55.86, 8.06]);
            assert_eq!(first.signals["localRank"], 1);
            assert_eq!(seat(&first, 11), Some(77.));
            assert_eq!(patch(&first, 13, "visible").as_deref(), Some("true"));
            assert_eq!(patch(&first, 30, "visible").as_deref(), Some("false"));
            let overtaken = live(&mut hud, [0, 2], 18700., [175.62, 210.93]);
            assert_eq!(overtaken.signals["localRank"], 2);
            assert_eq!(
                patch(&overtaken, 20, "text").as_deref(),
                Some(if classic { "1" } else { "2" })
            );
            assert_eq!(seat(&overtaken, 10), None);
            let entry = live(&mut hud, [0, 3], 23161., [175.62, 210.93]);
            assert_eq!(seat(&entry, 10), Some(25.));

            let selected = preview(&mut hud, 23161., 23161., [175.62, 210.93], false);
            assert_eq!(patch(&selected, 30, "visible").as_deref(), Some("true"));
            // During playback the rank value changes immediately, but the
            // preview layout observes its own 500 ms cadence.
            let reverse_near = preview(&mut hud, 23151., 23171., [175.62, 175.40], false);
            assert_eq!(reverse_near.signals["localRank"], 1);
            assert_eq!(seat(&reverse_near, 10), None);
            let backwards = preview(&mut hud, 22547.877952, 23774.122048, [162.57, 175.40], true);
            assert_eq!(backwards.signals["localRank"], 2);
            assert_eq!(seat(&backwards, 10), None);
            assert_eq!(patch(&backwards, 12, "textColor2").as_deref(), Some("blue"));
            if !classic {
                assert_eq!(patch(&backwards, 23, "text").as_deref(), Some("1"));
            }
            let landed = preview(&mut hud, 22161., 22161., [156.48, 153.40], false);
            assert_eq!(landed.signals["localRank"], 1);
            assert_eq!(seat(&landed, 10), Some(0.));

            let cancel = live(&mut hud, [0, 4], 23211., [175.62, 213.57]);
            assert_eq!(cancel.signals["localRank"], 2);
            assert_eq!(seat(&cancel, 10), Some(25.));
            assert_eq!(patch(&cancel, 30, "visible").as_deref(), Some("false"));
            assert_eq!(patch(&cancel, 12, "textColor2").as_deref(), Some("black"));
            let after_cancel = live(&mut hud, [0, 5], 23660., [175.62, 175.40]);
            assert_eq!(after_cancel.signals["localRank"], 1);
            assert_eq!(seat(&after_cancel, 10), None);
            let after_deadline = live(&mut hud, [0, 6], 23661., [175.62, 175.40]);
            assert_eq!(seat(&after_deadline, 10), Some(0.));

            preview(&mut hud, 22761., 22761., [168.35, 187.76], false);
            let confirm = live(&mut hud, [1, 7], 22761., [168.35, 187.76]);
            assert_eq!(confirm.signals["localRank"], 2);
            assert_eq!(seat(&confirm, 10), Some(25.));
            assert_eq!(patch(&confirm, 30, "visible").as_deref(), Some("false"));
            assert_eq!(confirm.signals["resetPanels"], true);

            assert!(hud
                .plan(
                    [1, 8],
                    presentation(22762., false),
                    &metrics(),
                    observation(22761., [168.35, 187.76], false),
                    false,
                )
                .is_err());
        }
    }
}
