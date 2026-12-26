//! Thin HUD host adapter marshaling local `--client` pack assets into
//! `crates/race-engine`'s `hud_scene` (minimap) and `ui_tree` (`NativeUI`), while
//! delegating CSS color parsing, quad encoding, dialect/include expansion,
//! authored bitmap-font rasterization, and layout-bounds decoding to
//! `openkart-native-ui`.
use crate::{
    assets::Client,
    host::{
        bootstrap::MinimapProjection,
        session::FrameObservation,
        textures::{decode_image, decode_texture, pack_texture, TextureBinding, TextureSampler},
        world::ViewportMetrics,
    },
};
use openkart_native_ui::{
    host_tree::resolve_node_bounds,
    quads::{encode_solid_response, encode_source_response},
    raster::FontBank,
};
use openkart_race_engine::{
    race_frame_presentation::{ActionWindows, NormalRaceFrame},
    resources::ResourceAsset,
    BevyRenderer, RuntimeError,
};
use openkart_race_hud::{
    document::ScreenGroupMeta,
    presentation::{HudPresentation, HudPresentationNodes, PauseButtons, PauseIntent},
    scene::{minimap_rect, scene_updates, MarkerPose, MinimapFrame, SceneUpdate},
    DisplayLayout, HudGroup, HudInput, HudStyle, RaceHud, Rect,
};
use openkart_resources::{binary_xml, text_xml_root, Reader};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
pub(crate) use ui::room_notice::{RoomNotice, RoomNoticeAction};

impl FrameObservation {
    /// Project the accepted driver sample and lifecycle clock once for both
    /// dashboard styles. Edge deduplication and roster rank belong to the view.
    pub(crate) fn hud_input(&self, presentation: HudPresentation, total_laps: u32) -> HudInput {
        HudInput {
            phase: presentation.timing.phase,
            time_ms: presentation.timing.time_ms,
            elapsed_ms: presentation.timing.elapsed_ms,
            countdown_start_ms: presentation.countdown_start_ms(),
            best_lap_ms: self.best_lap_ms,
            results: presentation.finish.and_then(|finish| finish.results),
            lap: self.lap,
            total_laps,
            speed_kmh: self.speed_kmh,
            gauge_ratio: self.gauge_ratio,
            gauge_full: self.gauge_full,
            slot_reordered: self.slot_reordered,
            slot_window_start_ms: self.slot_window_start_ms,
            slots: self.slots,
            slot_disabled: self.slot_disabled,
            slot_count: self.slot_count as usize,
            finished: self.finished,
            ..HudInput::default()
        }
    }
}

const MAX_REQUEST_ROUNDS: usize = 8;

const IDENTITY_PARENT: [f64; 17] = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, 0.0, 0.0, 1.0, //
    0.0,
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SceneManifest {
    nodes: Vec<ManifestNode>,
    textures: Vec<TextureBinding>,
    #[serde(default)]
    root_object: Option<u16>,
    #[serde(default)]
    duration: f64,
    #[serde(default)]
    authored_camera: Option<AuthoredCamera>,
}

#[derive(Deserialize)]
struct ManifestNode {
    node: usize,
    object: u16,
    name: String,
    #[serde(default)]
    parent: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthoredCamera {
    object: u16,
    #[serde(default)]
    projection_mode: Option<u64>,
    #[serde(default)]
    field_of_view_degrees: Option<Value>,
    #[serde(default)]
    near_clip: Option<Value>,
    #[serde(default)]
    far_clip: Option<Value>,
}

struct MinimapHud {
    group_id: u32,
    views: [u32; 2],
    window_rect: [f64; 4],
    local_tint: Option<u32>,
}

struct UiHud {
    story: crate::story::hud::Panels,
    tree_id: u32,
    opening: ui::OpeningWindows,
    lap_action_nodes: BTreeMap<&'static str, u32>,
    active_lap_action: Option<(u32, f64)>,

    minimap_bounds: Option<[f64; 4]>,
    minimap_physical: Option<[f64; 4]>,
    classic_rank_list: Option<[f64; 4]>,
    classic_rank_digit: Option<[f64; 4]>,
    classic_rank_group: Option<u32>,
    classic_rank_offset: f64,
    classic_rider_y: f64,
    scan_rows: Vec<ui::ScanRow>,
    rank_sizes: BTreeMap<u32, [f64; 2]>,
    rank_board: Option<openkart_race_hud::rank::Board>,
    podium_names: Option<ui::podium_names::Bindings>,
    team_boost: Option<ui::team_boost::Bindings>,
    room_notices: Option<ui::room_notice::Bindings>,
    observer_nodes: Vec<(usize, u32)>,
    rank_team_nodes: Vec<(usize, u32)>,
    results: Option<ui::results::Bindings>,
    rank_layout: openkart_race_hud::rank::BoardLayout,
    logical_size: [f64; 2],
    pack: String,
    stage_path: String,
    optional_sources: BTreeSet<String>,
    required_sources: BTreeMap<String, openkart_race_hud::assets::AuthoredSource>,
    roots: Vec<String>,
    fonts: FontBank,
    white_image: u32,
    uploaded_images: HashMap<String, (u32, [u32; 2])>,
    // Non-owning references to the slot textures in uploaded_images.
    pickup_images: BTreeMap<u8, u32>,
    text_images: ui::TextImages,
    version: u32,
    barriers: u32,
    pause_interaction: [u32; 3],
    room_notice_interaction: [u32; 3],
    hud: RaceHud,
    presentation_nodes: HudPresentationNodes,
    pause_buttons: PauseButtons,
    panels: panels::Panels,
    dashboard_source: Option<String>,
    dashboard_clock: Option<ui::DashboardClock>,
    node_values: ui::HudNodeValues,
    manual_dual_boost: bool,
    layout: DisplayLayout,
}

pub(crate) struct VehicleDashboard<'a> {
    pub observer: bool,
    pub room_mode: Option<crate::RaceMode>,
    pub primary_slot: usize,
    pub kart_items_by_seat: &'a [Option<u16>],
    pub item_mode: bool,
    pub animal_icon: Option<u16>,
    pub story: Option<&'a crate::story::Mission>,
    pub has_live_peers: bool,
    pub driver_name: &'a str,
    pub rank_colors: &'a [Option<u32>],
    pub opening_tunes: &'a [u16],
    pub path: Option<&'a str>,
    pub nine_faces: Option<[&'static str; 2]>,
    pub manual_dual_boost: bool,
    pub item_slot: &'a str,
    pub boost_gauge: &'a str,
}

struct BoostHud {
    widgets: Vec<u32>,
    group_id: u32,
    views: Vec<u32>,
}

#[derive(Default)]
pub struct HudRenderer {
    pub(crate) room: crate::desktop::room::Results,
    room_overlay: crate::desktop::hud::room_overlay::RoomOverlay,
    pub(crate) story_failure_age_ms: Option<u32>,
    minimap: Option<MinimapHud>,
    ui: Option<UiHud>,
    ghost_markers: Vec<(u32, Option<u32>)>,
    boost: Option<BoostHud>,
    last_gauge_full_revision: Option<u32>,
    classic_start: Option<scene::ClassicAction>,
    classic_finish: Option<scene::ClassicAction>,
    lap_scenes: BTreeMap<&'static str, scene::ClassicAction>,
    wrong_way: Option<scene::ClassicAction>,
    zone_countdown: Option<scene::ClassicAction>,
    zone_action_ms: Option<u32>,
    classic_rider: Option<ClassicRider>,
}

/// The local driver occupies the first HUD row. Recorded comparisons come
/// next. Live rivals retain their grid order independently of who is driving.
pub(crate) struct ParticipantProgress {
    pub(crate) receipt: Option<[Option<u8>; 8]>,
    pub(crate) dnf: [bool; 8],
    pub(crate) teams: [u8; 8],
    pub(crate) rider_name_positions: [Option<[f64; 2]>; 8],
    primary_slot: usize,
    pub(crate) scanned: Vec<Vec<f64>>,
    pub(crate) slot_lock: Option<openkart_race_hud::slots::SlotLockOverlay>,
    rows: Vec<ProgressRow>,
    markers: Vec<Option<MarkerPose>>,
    observed_marker: Option<MarkerPose>,
    observed_lap: Option<u32>,
}

#[derive(Clone, Copy)]
struct ProgressRow {
    distance: f64,
    finish: Option<f64>,
    out: bool,
}

impl ProgressRow {
    fn primary(obs: &FrameObservation, presentation: HudPresentation) -> Self {
        // A pause hides the personal results panel while the other driver races.
        // Its empty panel does not mean the primary driver retired.
        let out = obs.finished
            && !presentation.timing.paused
            && presentation.finish.is_some_and(|f| {
                f.stage == openkart_race_hud::finish::FinishStage::Results && f.results.is_none()
            });
        Self {
            distance: obs.continuous_distance,
            finish: (obs.finished && !out)
                .then_some(obs.results.map_or(obs.elapsed_ms, |r| r.finish_ms)),
            out,
        }
    }
}

impl ParticipantProgress {
    pub(crate) fn new(primary_slot: usize, count: usize) -> Self {
        Self {
            receipt: None,
            dnf: [false; 8],
            teams: [0; 8],
            rider_name_positions: [None; 8],
            primary_slot,
            scanned: vec![],
            slot_lock: None,
            rows: Vec::with_capacity(count),
            markers: Vec::new(),
            observed_marker: None,
            observed_lap: None,
        }
    }

    fn rank_team_color(&self, row: usize) -> Option<[u8; 3]> {
        let slot = crate::desktop::room::grid_slot(self.primary_slot, row);
        openkart_race_hud::rank::team_color(*self.teams.get(slot)?)
    }

    pub(crate) fn replay(&mut self, distance: f64, finish: Option<f64>) {
        self.rows.push(ProgressRow {
            distance,
            finish,
            out: false,
        });
    }
    pub(crate) fn story_driver(&mut self, distance: f64) {
        // Fleet drivers break ties in grid order, unlike recorded ghosts.
        self.rows.push(ProgressRow {
            distance,
            finish: None,
            out: false,
        });
        self.markers.push(None);
    }
    pub(crate) fn driver(&mut self, f: &crate::RolloutFrame, hidden: bool) {
        self.rows.push(ProgressRow {
            distance: f.continuous_distance,
            finish: f.finish_ms,
            out: f.phase == 4 && f.finish_ms.is_none(),
        });
        self.markers.push((!hidden).then_some(MarkerPose {
            position: f.position,
            right: f.right,
            forward: f.forward,
            up: f.up,
        }));
    }

    /// Only swap the minimap poses. Rank rows and actor indices stay in grid order.
    pub(crate) fn observe(&mut self, focus: usize, drivers: &[crate::RolloutFrame]) {
        let Some(target) = drivers.get(focus) else {
            return;
        };
        self.observed_lap = Some(target.lap);
        if focus == 0 {
            return;
        }
        let primary = &drivers[0];
        if let Some(marker) = self.markers.get_mut(focus - 1).filter(|m| m.is_some()) {
            self.observed_marker = marker.replace(MarkerPose {
                position: primary.position,
                right: primary.right,
                forward: primary.forward,
                up: primary.up,
            });
        }
    }

    /// Return driver ranks in grid order. Projected frames arrive camera-first.
    pub(crate) fn grid_ranks(
        frames: &[crate::RolloutFrame],
        focus: usize,
        receipt: Option<&[Option<u8>]>,
        dnf: [bool; 8],
    ) -> Vec<Option<u32>> {
        let mut progress = Self::new(focus, frames.len());
        progress.dnf = dnf;
        if let Some(ranks) = receipt {
            let mut official = [None; 8];
            official[..ranks.len()].copy_from_slice(ranks);
            progress.receipt = Some(official);
        }
        for f in &frames[1..] {
            progress.driver(f, false);
        }
        let f = &frames[0];
        let mut places = progress.places(ProgressRow {
            distance: f.continuous_distance,
            finish: f.finish_ms,
            out: f.phase == 4 && f.finish_ms.is_none(),
        });
        places[..=focus].rotate_left(1);
        places
    }
    pub(crate) fn replay_ranks(
        &self,
        obs: &FrameObservation,
        hud: HudPresentation,
    ) -> Vec<Option<u32>> {
        self.places(ProgressRow::primary(obs, hud))
    }
    fn places(&self, local: ProgressRow) -> Vec<Option<u32>> {
        self.standings(local)
            .into_iter()
            .map(|(row, rank)| (!row.out).then_some(rank))
            .collect()
    }

    fn standings(&self, local: ProgressRow) -> Vec<(ProgressRow, u32)> {
        // Stable ranking gives recordings their historic advantage on a tie.
        // Real drivers break ties in grid order, including when the selected
        // camera belongs to the last driver instead of the first.
        let mut rows: Vec<_> = std::iter::once(local)
            .chain(self.rows.iter().copied())
            .map(|r| (r, 0))
            .collect();
        let mut order: Vec<_> = (1..rows.len()).collect();
        let recordings = self.rows.len() - self.markers.len();
        order.insert(recordings + self.primary_slot, 0);
        let drivers = &order[recordings..];
        if let Some(receipt) = self.receipt {
            for (&index, rank) in drivers.iter().zip(receipt) {
                rows[index].0.out = rank.is_none();
            }
        } else {
            for (&index, retired) in drivers.iter().zip(self.dnf) {
                let row = &mut rows[index].0;
                row.out |= retired && row.finish.is_none();
            }
        }
        let entries: Vec<_> = order
            .iter()
            .copied()
            .map(|index| {
                let row = rows[index].0;
                let state = if row.out {
                    -1.
                } else {
                    f64::from(row.finish.is_some())
                };
                (
                    index as u32,
                    state,
                    row.finish.map_or(row.distance, |ms| -ms),
                )
            })
            .collect();
        for (slot, _, rank) in openkart_race_hud::rank::rank_rows(&entries) {
            rows[slot as usize].1 = rank;
        }
        // The time-trial board includes recordings, the official receipt
        // excludes them. Never mix the two sets of places on one board.
        if let Some(receipt) = self.receipt.filter(|_| recordings == 0) {
            for (&index, rank) in drivers.iter().zip(receipt) {
                if let Some(place) = rank {
                    rows[index].1 = place.into();
                }
            }
        }
        rows
    }
}

struct ClassicRider {
    view: u32,
    frame: Option<openkart_race_hud::rider_portrait::FrameStamp>,
    rect: Option<[f64; 4]>,
}

// The rear mirror starts at the lower third of the race viewport.
pub(crate) const MIRROR_TOP: f64 = 2. / 3.;

impl HudRenderer {
    pub(crate) fn classic_roster_bottom(&self, size: [u32; 2]) -> u32 {
        let Some(ui) = &self.ui else { return 0 };
        let (Some(list), Some(board)) = (ui.classic_rank_list, &ui.rank_board) else {
            return 0;
        };
        // Reserve the full roster regardless of current order. Insets are
        // prepared before the HUD, so project with this frame's dimensions.
        let layout = DisplayLayout::from_metrics(size, 1., ui.logical_size, true);
        let height = board.rows.iter().map(|row| row.height).sum::<f64>()
            + board.gap * board.rows.len().saturating_sub(1) as f64;
        ((layout.origin_y + list[1] + height) * layout.ratio).ceil() as u32
    }

    pub(crate) fn update_story(&mut self, mission: &crate::story::Mission, now: u32) {
        self.story_failure_age_ms = mission
            .report
            .finish_ms
            .filter(|_| mission.report.passed == Some(false))
            .map(|finish| now.saturating_sub(finish));
        if let Some(ui) = &mut self.ui {
            ui.story.update(mission, now);
            self.zone_action_ms = mission
                .report
                .zone
                .as_ref()
                .and_then(|z| z.action_elapsed());
        }
    }

    pub(crate) fn has_classic_rider(&self) -> bool {
        self.ui
            .as_ref()
            .is_some_and(|ui| ui.classic_rank_list.is_some())
    }

    pub(crate) fn bind_classic_rider(&mut self, view: u32) {
        self.classic_rider = Some(ClassicRider {
            view,
            frame: None,
            rect: None,
        });
    }

    pub(crate) fn prepare_classic_rider(
        &mut self,
        renderer: &mut BevyRenderer,
        driver: (u32, u32),
        generation: u32,
        time: f64,
        presentation: HudPresentation,
        aa: bool,
    ) -> Result<(), String> {
        use openkart_race_hud::rider_portrait;
        let (Some(rider), Some(ui)) = (&mut self.classic_rider, &self.ui) else {
            return Ok(());
        };
        rider.rect = None;
        if !rider_portrait::visible(presentation.screen_visible, true) {
            return Ok(());
        }
        let stamp = rider_portrait::FrameStamp {
            generation,
            time_ms: time.max(0.),
            antialiasing: aa,
        }
        .sampled(rider.frame);
        let (reset, prepare) = stamp.update_from(rider.frame);
        if reset {
            renderer
                .map_command(rider.view, 0, stamp.time_ms, 0.)
                .map_err(msg)?;
        }
        if prepare {
            renderer
                .prepare_classic_rider_portrait(rider.view, driver.0, driver.1, stamp.time_ms, aa)
                .map_err(msg)?;
            rider.frame = Some(stamp);
        }
        rider.rect = ui.classic_rank_list.map(|mut bounds| {
            bounds[1] += ui.classic_rider_y;
            let mut rect =
                rider_portrait::bounds_with_offset(bounds, &ui.layout, ui.classic_rank_offset);
            if ui
                .rank_board
                .as_ref()
                .is_some_and(|b| b.rows[0].height == 62.)
            {
                let scale = rect[3] / rider_portrait::SIZE;
                rect[0] += 2. * scale;
                rect[1] += 2. * scale;
                rect[2] = 58. * scale;
                rect[3] = 58. * scale;
            }
            rect
        });
        Ok(())
    }

    pub(crate) fn classic_rider_evidence(
        &self,
        renderer: &mut BevyRenderer,
    ) -> Result<Value, String> {
        let (Some(rider), Some(ui)) = (&self.classic_rider, &self.ui) else {
            return Ok(Value::Null);
        };
        let digit = ui
            .classic_rank_digit
            .map(|[x, y, w, h]| ui.layout.project_rect(Rect::new(x, y, w, h), 0.));
        Ok(
            json!({"rankList": ui.classic_rank_list, "myRank": digit, "portrait": rider.rect,
            "rowGap": ui.rank_board.as_ref().map(|board|board.gap),
            "frame": rider.frame, "motion": renderer.map_actor_state(rider.view, 0, 5).map_err(msg)?}),
        )
    }

    pub(crate) fn classic_rider_view(&self) -> Option<u32> {
        self.classic_rider.as_ref().map(|rider| rider.view)
    }
    pub(crate) fn tree_id(&self) -> Option<u32> {
        self.ui.as_ref().map(|ui| ui.tree_id)
    }

    pub(crate) fn has_pause_menu(&self) -> bool {
        self.ui
            .as_ref()
            .is_some_and(|ui| ui.presentation_nodes.pause.is_some())
    }

    pub(crate) fn set_pause_interaction(
        &mut self,
        hover: Option<PauseIntent>,
        pressed: Option<PauseIntent>,
        focus: Option<PauseIntent>,
    ) {
        let Some(ui) = &mut self.ui else { return };
        let node = |intent: Option<PauseIntent>| {
            intent
                .and_then(|intent| ui.pause_buttons.node(intent))
                .unwrap_or(0)
        };
        ui.pause_interaction = [node(hover), node(pressed), node(focus)];
    }

    pub(crate) fn next_pause_focus(
        &self,
        current: Option<PauseIntent>,
        direction: i8,
    ) -> Option<PauseIntent> {
        self.ui
            .as_ref()?
            .pause_buttons
            .next_focus(current, direction)
    }

    pub(crate) fn pause_hit(
        &self,
        renderer: &mut BevyRenderer,
        [x, y]: [f64; 2],
    ) -> Result<Option<PauseIntent>, String> {
        let Some(ui) = &self.ui else { return Ok(None) };
        let hit = renderer
            .ui_tree_hit(ui.tree_id, x / ui.layout.ratio, y / ui.layout.ratio, 1)
            .map_err(msg)?;
        Ok(ui.pause_buttons.intent(hit))
    }

    pub(crate) fn room_notice_hit(
        &self,
        renderer: &mut BevyRenderer,
        notice: RoomNotice,
        [x, y]: [f64; 2],
    ) -> Result<Option<RoomNoticeAction>, String> {
        let Some(ui) = &self.ui else { return Ok(None) };
        let Some(bindings) = &ui.room_notices else {
            return Ok(crate::desktop::hud::room_overlay::hit(
                ui.layout.physical.map(|n| n as u32),
                notice,
                [x, y],
            ));
        };
        let hit = renderer
            .ui_tree_hit(ui.tree_id, x / ui.layout.ratio, y / ui.layout.ratio, 1)
            .map_err(msg)?;
        Ok(bindings.action(notice, hit))
    }

    pub(crate) fn set_room_notice_interaction(
        &mut self,
        hover: Option<RoomNoticeAction>,
        pressed: Option<RoomNoticeAction>,
    ) {
        if let Some(ui) = &mut self.ui {
            if let Some(bindings) = &ui.room_notices {
                let node =
                    |action: Option<RoomNoticeAction>| action.map_or(0, |a| bindings.node(a));
                ui.room_notice_interaction = [node(hover), node(pressed), 0];
            } else {
                self.room_overlay.interaction(hover, pressed);
            }
        }
    }

    pub(crate) fn pause_geometry(
        &self,
        renderer: &mut BevyRenderer,
    ) -> Result<serde_json::Value, String> {
        let Some(ui) = &self.ui else {
            return Ok(Value::Null);
        };
        let geometry = renderer.ui_tree_geometry(ui.tree_id).map_err(msg)?;
        let bounds = |node: Option<u32>| {
            node.and_then(|node| {
                openkart_native_ui::tree::decode_geometry_bounds(&geometry, node)
                    .map(|rect| rect.map(|v| v * ui.layout.ratio))
            })
        };
        Ok(
            json!({"retry":bounds(ui.pause_buttons.retry),"leave":bounds(ui.pause_buttons.leave),"resume":bounds(ui.pause_buttons.resume)}),
        )
    }

    pub(crate) fn frame_white_image(&self) -> Option<u32> {
        self.ui.as_ref().map(|ui| ui.white_image)
    }

    pub(crate) fn load(
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
        session: u32,
        track_root: &str,
        modern_layout: bool,
        dashboard: VehicleDashboard<'_>,
        minimap_proj: Option<MinimapProjection>,
        minimap_tint: Option<u32>,
        diagnostics: bool,
        participant_names: &[String],
    ) -> Result<Self, String> {
        let native_room = dashboard.room_mode.is_some() && client.is_p3563();
        let observer = dashboard.observer;
        let item_mode = dashboard.item_mode;
        let story = dashboard.story.is_some();
        let stay = dashboard.story.is_some_and(|m| m.report.kind == "StayZone");
        let ui = load_ui_hud(
            renderer,
            client,
            session,
            modern_layout,
            dashboard,
            participant_names,
            diagnostics,
        )
        .map_err(|err| format!("failed to load HUD UI: {err}"))?;
        let mut hud = Self {
            ui: Some(ui),
            ..Self::default()
        };
        if let Some(ui) = &hud.ui {
            hud.room.bind_presentation(
                ui.results.is_some(),
                ui.podium_names.is_some(),
                native_room,
            );
        }
        let result = (|| -> Result<(), String> {
            let ui = hud.ui.as_ref().unwrap();
            hud.minimap = match minimap_proj {
                Some(proj) => {
                    let window_rect = ui.minimap_bounds.ok_or_else(|| {
                        "failed to load HUD minimap: minimap bounds missing in compiled UI tree"
                            .to_string()
                    })?;
                    Some(
                        load_minimap_hud(
                            renderer,
                            client,
                            session,
                            track_root,
                            proj,
                            window_rect,
                            minimap_tint,
                            participant_names.len(),
                        )
                        .map_err(|err| format!("failed to load HUD minimap: {err}"))?,
                    )
                }
                None => None,
            };
            hud.boost = if observer
                || item_mode
                || ui.hud.dashboard_owns_boost()
                || ui.hud.has_retained_boost()
            {
                None
            } else {
                load_boost_hud(renderer, client, session, modern_layout, diagnostics)
                    .map_err(|err| format!("failed to load HUD boost gauge: {err}"))?
            };
            hud.classic_start = if modern_layout {
                None
            } else {
                Some(scene::load_classic_start(renderer, client, session)?)
            };
            hud.classic_finish = if modern_layout {
                None
            } else {
                Some(scene::load_classic_finish(renderer, client, session)?)
            };
            if stay {
                hud.zone_countdown =
                    scene::load_feedback_action(renderer, client, session, "3count");
            }
            hud.wrong_way = scene::load_feedback_action(renderer, client, session, "wrongway");
            hud.lap_scenes = if modern_layout {
                BTreeMap::new()
            } else {
                openkart_race_hud::document::LAP_ACTIONS
                    .into_iter()
                    .filter(|&name| name != "5lap")
                    .chain(story.then_some("retire"))
                    .filter_map(|name| {
                        scene::load_feedback_action(renderer, client, session, name)
                            .map(|scene| (name, scene))
                    })
                    .collect()
            };
            if diagnostics {
                eprintln!(
                    "hud loaded: minimap={} minimap_bounds={:?} boost={} ui=true",
                    hud.minimap.is_some(),
                    hud.minimap.as_ref().map(|m| m.window_rect),
                    hud.boost.is_some(),
                );
                eprintln!("capture HUD minimap paint={:?}", minimap_tint);
            }
            Ok(())
        })();
        if let Err(error) = result {
            hud.dispose(renderer);
            return Err(error);
        }
        Ok(hud)
    }

    pub(crate) fn set_ghost_markers(&mut self, markers: Vec<(u32, Option<u32>)>) {
        self.ghost_markers = markers;
    }

    pub(crate) fn toggle_rider_names(&mut self) {
        if let Some(names) = self.ui.as_mut().and_then(|ui| ui.podium_names.as_mut()) {
            names.toggle_names();
        }
    }

    pub(crate) fn prepare(
        &mut self,
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
        obs: &FrameObservation,
        frame: &NormalRaceFrame,
        actions: ActionWindows,
        time_ms: f64,
        metrics: ViewportMetrics,
        total_laps: u32,
        participant_progress: &ParticipantProgress,
    ) -> Result<(), String> {
        #[cfg(feature = "perf-timing")]
        let _timing = crate::perf_timing::Span::start("hud_prepare");
        let mut presentation = frame.hud;
        // A retirement uses its own action in place of the finish-line banner.
        // Keep the frame's hidden instruments and letterbox through the hold.
        let retire = self.story_failure_age_ms.and_then(|_| {
            let finish = presentation.finish.as_mut()?;
            finish.stage = openkart_race_hud::finish::FinishStage::Racing;
            finish.finish_at_ms.map(|start| ("retire", start))
        });
        let winner = (self.room.crossing_cue() == Some(true)
            && self
                .ui
                .as_ref()
                .is_some_and(|ui| ui.lap_action_nodes.contains_key("winner")))
        .then(|| {
            let finish = presentation.finish.as_mut()?;
            if finish.stage != openkart_race_hud::finish::FinishStage::Finish {
                return None;
            }
            finish.stage = openkart_race_hud::finish::FinishStage::Racing;
            finish.finish_at_ms.map(|start| ("winner", start))
        })
        .flatten();
        let mut request_gauge_full = false;
        let gauge_full_revision = obs.gauge_full_after(self.last_gauge_full_revision);
        if let Some(start) = &mut self.classic_start {
            start.update_start(renderer, presentation)?;
        }
        if let Some(finish) = &mut self.classic_finish {
            finish.update_finish(renderer, presentation)?;
        }
        let now = presentation.timing.time_ms;
        let lap_action = obs
            .lap_action
            .filter(|_| actions == ActionWindows::Visible && !obs.finished);
        let lap_action = if self.room.native_pages && !self.room.rows.is_empty() {
            // The final server observation remains fixed. Only NativeUI's
            // presentation clock advances during the race-over action.
            self.room.page().is_none().then_some(("raceover", now))
        } else {
            retire.or(winner).or(lap_action)
        };
        for (name, scene) in &mut self.lap_scenes {
            scene.update_feedback(
                renderer,
                now,
                lap_action
                    .filter(|(active, _)| active == name)
                    .map(|(_, start)| start),
            )?;
        }
        if let Some(countdown) = &mut self.zone_countdown {
            countdown.update_feedback(
                renderer,
                now,
                self.zone_action_ms
                    .filter(|_| actions != ActionWindows::Hidden)
                    .map(|ms| now - f64::from(ms)),
            )?;
        }
        if let Some(wrong_way) = &mut self.wrong_way {
            wrong_way.update_feedback(
                renderer,
                now,
                obs.wrong_way_since
                    .filter(|_| actions != ActionWindows::Hidden && retire.is_none()),
            )?;
        }
        if let Some(ui) = &mut self.ui {
            ui.update_lap_action(renderer, lap_action)?;
            request_gauge_full = ui.update(
                renderer,
                client,
                obs,
                presentation,
                metrics,
                total_laps,
                gauge_full_revision.is_some(),
                participant_progress,
                &self.room,
            )?;
            if request_gauge_full && self.boost.is_none() {
                self.last_gauge_full_revision = gauge_full_revision;
            }
            if let Some(minimap) = &mut self.minimap {
                if let Some(bounds) = ui.minimap_bounds {
                    minimap.window_rect = bounds;
                }
            }
        }
        let minimap = self.minimap.as_ref().map(|map| MinimapFrame {
            group: map.group_id,
            ghosts: &self.ghost_markers,
            tint: map.local_tint,
            local: participant_progress.observed_marker.unwrap_or(MarkerPose {
                position: obs.position,
                right: obs.right,
                forward: obs.forward,
                up: obs.up,
            }),
        });
        let boost = self.boost.as_ref().map(|boost| boost.group_id);
        // Surface retries can redraw the accepted frame without its interpolation remainder.
        let boost_time_ms = frame.world_time_ms(0.).max(0.);
        for update in scene_updates(boost, request_gauge_full, minimap, time_ms) {
            match update {
                SceneUpdate::Markers {
                    group,
                    handles,
                    payload,
                } => renderer
                    .hud_scene_driver_markers(
                        group,
                        &handles,
                        &payload,
                        &participant_progress.markers,
                    )
                    .map_err(msg)?,
                SceneUpdate::Command {
                    group,
                    operation,
                    time_ms,
                } => {
                    let time_ms = if Some(group) == boost {
                        boost_time_ms
                    } else {
                        time_ms
                    };
                    renderer
                        .hud_scene_command(group, operation, time_ms, 0.0)
                        .map_err(msg)?;
                    if operation == 2 {
                        self.last_gauge_full_revision = gauge_full_revision;
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn emit_overlays(
        &self,
        target: u32,
        layers: &[openkart_race_hud::commands::HudLayer],
        commands: &mut Vec<u32>,
    ) -> Result<(), String> {
        use openkart_race_hud::{commands::*, scene::boost_rect};
        let Some(ui) = self.ui.as_ref() else {
            return Ok(());
        };
        let physical = ui.layout.physical.map(|value| value as u32);
        for layer in layers {
            match layer {
                HudLayer::ClassicFinish => {
                    if let Some(action) = &self.classic_finish {
                        action.emit(target, &ui.layout, commands);
                    }
                }
                HudLayer::ClassicStart => {
                    if let Some(action) = &self.classic_start {
                        action.emit(target, &ui.layout, commands);
                    }
                }
                HudLayer::Minimap => {
                    if let Some(map) = &self.minimap {
                        let rect = match ui.minimap_physical {
                            Some(rect) => rect,
                            None => minimap_rect(&ui.layout, map.window_rect)?,
                        };
                        emit_scene(target, map.group_id, physical, rect, commands);
                    }
                }
                HudLayer::Boost => {
                    if let Some(boost) = &self.boost {
                        emit_scene(
                            target,
                            boost.group_id,
                            physical,
                            boost_rect(&ui.layout),
                            commands,
                        );
                    }
                }
                HudLayer::Portrait => {
                    if let Some((view, rect)) = self
                        .classic_rider
                        .as_ref()
                        .and_then(|rider| rider.rect.map(|rect| (rider.view, rect)))
                    {
                        emit_rider_portrait(target, view, physical, rect, commands);
                    }
                }
            }
        }
        for action in self
            .lap_scenes
            .values()
            .chain(self.wrong_way.iter())
            .chain(self.zone_countdown.iter())
        {
            action.emit(target, &ui.layout, commands);
        }
        Ok(())
    }

    pub(crate) fn abort_frame(&mut self, renderer: &mut BevyRenderer) {
        if let Some(ui) = &mut self.ui {
            let _ = renderer.ui_tree_discard(ui.tree_id, std::mem::take(&mut ui.version));
        }
    }

    pub(crate) fn emit_room_overlay(
        &mut self,
        renderer: &mut BevyRenderer,
        target: u32,
        size: [u32; 2],
        commands: &mut Vec<u32>,
        bytes: &mut Vec<u8>,
    ) -> Result<(), RuntimeError> {
        let notice = self
            .room
            .notice
            .filter(|_| self.ui.as_ref().is_some_and(|ui| ui.room_notices.is_none()));
        self.room_overlay
            .emit(renderer, target, size, &self.room, notice, commands, bytes)
    }

    pub(crate) fn emit_tree(
        &self,
        target: u32,
        commands: &mut Vec<u32>,
        floats: &mut Vec<f32>,
        semantics: &mut Vec<u8>,
    ) {
        use openkart_race_hud::commands::{retained_layers, RetainedLayer};
        let Some(ui) = self.ui.as_ref().filter(|ui| ui.version > 0) else {
            return;
        };
        for layer in retained_layers(ui.barriers) {
            match layer {
                RetainedLayer::Ui { segment } => {
                    let mut row = [0; 40];
                    // Use the shared vertex/uniform arena and merge consecutive
                    // compatible passes. Panel and depth boundaries stay ordered.
                    row[..6].copy_from_slice(&[17, target, ui.tree_id, ui.version, segment, 3]);
                    commands.extend(row);
                }
                RetainedLayer::Panel { segment } => {
                    ui.panels
                        .emit(segment, target, &ui.layout, commands, floats, semantics);
                }
            }
        }
    }

    pub(crate) fn dispose(&mut self, renderer: &mut BevyRenderer) {
        self.room_overlay.dispose(renderer);
        if let Some(rider) = self.classic_rider.take() {
            let _ = renderer.remove_view(rider.view);
        }
        if let Some(start) = self.classic_start.take() {
            start.dispose(renderer);
        }
        if let Some(finish) = self.classic_finish.take() {
            finish.dispose(renderer);
        }
        for action in std::mem::take(&mut self.lap_scenes)
            .into_values()
            .chain(self.wrong_way.take())
            .chain(self.zone_countdown.take())
        {
            action.dispose(renderer);
        }
        if let Some(boost) = self.boost.take() {
            let _ = renderer.hud_scene_remove(boost.group_id);
            for widget in boost.widgets {
                let _ = renderer.ui_widget_command(17, &[f64::from(widget)]);
            }
            for view in boost.views {
                let _ = renderer.remove_view(view);
            }
        }
        if let Some(minimap) = self.minimap.take() {
            let _ = renderer.hud_scene_remove(minimap.group_id);
            for view in minimap.views {
                let _ = renderer.remove_view(view);
            }
        }
        if let Some(mut ui) = self.ui.take() {
            ui.panels.dispose(renderer);
            let _ = renderer.ui_tree_remove(ui.tree_id);
            ui.text_images.dispose(renderer);
            let _ = renderer.port_remove(2, ui.white_image);
            for (img, _) in ui.uploaded_images.into_values() {
                let _ = renderer.port_remove(2, img);
            }
        }
    }
}

fn msg(err: RuntimeError) -> String {
    err.to_string()
}

mod item_screens;
mod panels;
mod scene;
pub(crate) use item_screens::ItemScreens;
pub(crate) use scene::{timed_panel_view, InsetPanel};
mod ui;
mod vector;
use scene::{load_boost_hud, load_minimap_hud};
#[cfg(test)]
pub(crate) use ui::load_pack_fonts;
use ui::load_ui_hud;

#[cfg(test)]
mod tests {
    use super::*;
    use openkart_native_ui::widgets::command;

    #[test]
    fn settlement_redraw_does_not_restart_the_scene_boost() {
        let mut world = Default::default();
        let mut last_played = None;
        let widget = command(&mut world, 13, &[500.]).unwrap()[0];
        let mut draw = |obs: &FrameObservation, tick| {
            let settlement = obs.gauge_full_after(last_played);
            let mut state = Vec::new();
            for update in scene_updates(Some(1), settlement.is_some(), None, tick) {
                match update {
                    SceneUpdate::Command { operation: 2, .. } => {
                        command(&mut world, 14, &[widget]).unwrap();
                        last_played = settlement;
                    }
                    SceneUpdate::Command {
                        operation: 4,
                        time_ms,
                        ..
                    } => {
                        state = command(&mut world, 15, &[widget, time_ms]).unwrap();
                    }
                    _ => panic!("unexpected boost scene update"),
                }
            }
            state
        };

        let mut obs = FrameObservation {
            gauge_full: true,
            gauge_full_revision: Some(7),
            ..Default::default()
        };
        assert_eq!(draw(&obs, 100.), [1., 0., 100., 1., 0.]);
        assert_eq!(draw(&obs, 100.), [1., 0., 100., 0., 0.]);
        assert_eq!(draw(&obs, 101.), [1., 0., 100., 0., 0.]);
        assert_eq!(
            draw(&FrameObservation::default(), 600.),
            [0., 0., -1., 0., 1.]
        );
        obs.gauge_full_revision = Some(8);
        assert_eq!(draw(&obs, 700.), [1., 0., 700., 1., 0.]);
    }
}

#[test]
fn a_hidden_personal_result_during_pause_keeps_first_place() {
    use openkart_race_hud::finish::{FinishFrame, FinishStage};
    let obs = FrameObservation {
        finished: true,
        elapsed_ms: 9900.,
        ..Default::default()
    };
    let mut hud = HudPresentation::default().with_finish(Some(FinishFrame {
        stage: FinishStage::Results,
        ..Default::default()
    }));
    assert!(ProgressRow::primary(&obs, hud).out);
    hud.timing.paused = true;
    let mut field = ParticipantProgress::new(0, 1);
    field.driver(&crate::RolloutFrame::default(), false);
    let rows = field.standings(ProgressRow::primary(&obs, hud));
    assert!(!rows[0].0.out);
    assert_eq!(rows[0].0.finish, Some(obs.elapsed_ms));
    assert_eq!(rows[0].1, 1);
}

#[test]
fn retired_grid_slot_drops_out_without_moving_live_names_or_finishers() {
    let grid = [
        crate::RolloutFrame {
            phase: 2,
            continuous_distance: 250.,
            ..Default::default()
        },
        crate::RolloutFrame {
            phase: 2,
            continuous_distance: 160.,
            ..Default::default()
        },
        crate::RolloutFrame {
            phase: 2,
            continuous_distance: 160.,
            ..Default::default()
        },
        crate::RolloutFrame {
            phase: 4,
            finish_ms: Some(1500.),
            ..Default::default()
        },
    ];
    let dnf = [true, false, false, false, false, false, false, false];
    for focus in 0..grid.len() {
        let mut camera_first = grid;
        camera_first[..=focus].rotate_right(1);
        assert_eq!(
            ParticipantProgress::grid_ranks(&camera_first, focus, None, dnf),
            [None, Some(2), Some(3), Some(1)],
        );
    }
}

#[test]
fn projected_rank_team_colors_follow_the_drivers_when_camera_focus_is_rotated() {
    use openkart_race_hud::rank::team_color;

    let grid = [1, 3, 2, 2, 1, 2, 3, 1];
    for focus in 0..grid.len() {
        let mut progress = ParticipantProgress::new(focus, grid.len() - 1);
        assert_eq!(progress.rank_team_color(0), None);
        progress.teams = grid;
        let mut camera_first = grid;
        camera_first[..=focus].rotate_right(1);
        assert_eq!(
            std::array::from_fn::<_, 8, _>(|row| progress.rank_team_color(row)),
            camera_first.map(team_color),
        );
    }
    assert_ne!(team_color(1), team_color(2));
    assert_eq!(team_color(0), None);
}

#[test]
fn projected_standings_preserve_grid_ties_replay_priority_and_verified_results() {
    let local = ProgressRow {
        distance: 0.,
        finish: None,
        out: false,
    };
    let mut mixed = ParticipantProgress::new(0, 2);
    mixed.replay(0., None);
    mixed.driver(&crate::RolloutFrame::default(), true);
    assert!(mixed.markers[0].is_none());
    assert_eq!(
        mixed
            .standings(local)
            .iter()
            .map(|r| r.1)
            .collect::<Vec<_>>(),
        [2, 1, 3]
    );
    let mut ranks = [None; 8];
    ranks[..2].copy_from_slice(&[Some(2), Some(1)]);
    mixed.receipt = Some(ranks);
    let standings = mixed.standings(local);
    assert_eq!(
        standings.iter().map(|r| r.1).collect::<Vec<_>>(),
        [2, 1, 3],
        "comparison places remain unique after the real cars settle"
    );
    assert_eq!(mixed.receipt.unwrap()[..2], [Some(2), Some(1)]);
    let mut finish = ParticipantProgress::new(1, 2);
    finish.driver(&crate::RolloutFrame::default(), false);
    finish.driver(&crate::RolloutFrame::default(), false);
    assert_eq!(finish.standings(local)[0].1, 2);
    let mut receipt = [None; 8];
    receipt[..3].copy_from_slice(&[Some(2), None, Some(1)]);
    finish.receipt = Some(receipt);
    let rows = finish.standings(local);
    assert!(rows[0].0.out);
    assert_eq!(rows.iter().map(|r| r.1).collect::<Vec<_>>(), [3, 2, 1]);
}
