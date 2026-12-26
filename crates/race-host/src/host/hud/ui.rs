pub(super) mod podium_names;
pub(super) mod results;
pub(super) mod room_notice;
pub(super) mod team_boost;
use super::*;
use openkart_race_hud::assets::{resolve, Requirement};
use openkart_race_hud::document::{
    build_solo_hud_document_with_ghost_count, RoomHudStage, VehicleHudArt, FINISH_COUNT_ACTION,
};
#[derive(Clone, Copy)]
pub(super) struct DashboardClock {
    generation: u32,
    simulation: u32,
    tick: u32,
    draft_on: bool,
}

impl DashboardClock {
    fn sampling(self, previous: Option<Self>, paused: bool) -> (bool, bool, bool) {
        let reset = previous
            .is_some_and(|last| self.generation != last.generation || self.tick < last.tick);
        let emit_edges =
            !paused && previous.is_none_or(|last| reset || self.simulation != last.simulation);
        // A network correction can replace the indicator at the same
        // committed step. Repaint it without replaying a booster animation.
        let draft_changed = !paused && previous.is_some_and(|last| self.draft_on != last.draft_on);
        (
            reset,
            previous.is_none() || reset || emit_edges || draft_changed,
            emit_edges,
        )
    }
}

fn load_bml_xml(
    client: &mut Client<'_>,
    candidates: &[String],
) -> Result<Option<(String, Value)>, String> {
    let Some((path, bytes)) = client
        .find_ui(candidates)
        .map_err(|err| format!("{}: {err}", candidates.join(" | ")))?
    else {
        return Ok(None);
    };
    let root = if path.to_ascii_lowercase().ends_with(".xml")
        || bytes.starts_with(&[0xFF, 0xFE])
        || bytes.starts_with(b"<")
    {
        text_xml_root(&bytes, false).map_err(|e| format!("{path}: {e}"))?
    } else {
        let mut reader = Reader::new(&bytes, 1_000_000);
        let root = binary_xml(&mut reader).map_err(|e| format!("{path}: {e}"))?;
        reader.finish().map_err(|e| format!("{path}: {e}"))?;
        root
    };
    Ok(Some((path, root)))
}

fn slot_item_id(path: &str) -> Option<u32> {
    let file = path.rsplit('/').next()?;
    let (stem, extension) = file.rsplit_once('.')?;
    if !matches!(
        extension.to_ascii_lowercase().as_str(),
        "png" | "dds" | "tga"
    ) {
        return None;
    }
    let digits = stem
        .strip_prefix("itemd")
        .or_else(|| stem.strip_prefix("item"))?;
    let id = digits.parse::<u32>().ok()?;
    (id <= i32::MAX as u32).then_some(id)
}

fn available_slot_items(client: &mut Client<'_>) -> Result<Vec<u32>, String> {
    let mut ids = BTreeSet::new();
    for root in ["item/slot", "item_/slot"] {
        for path in client.entries_with_prefix(root)? {
            if let Some(id) = slot_item_id(&path) {
                ids.insert(id);
            }
        }
    }
    Ok(ids.into_iter().collect())
}

fn upload_dashboard_aliases(
    renderer: &mut BevyRenderer,
    source: &mut Value,
    path: &str,
    assets: &mut serde_json::Map<String, Value>,
    images: &mut HashMap<String, (u32, [u32; 2])>,
    diagnostics: bool,
) -> Result<(), String> {
    let aliases = openkart_race_hud::document::dashboard_paint_metadata(source, path)?;
    if diagnostics {
        eprintln!("capture dashboard sampler template={path} aliases={aliases:?}");
    }
    for alias in aliases {
        if images.contains_key(&alias.id) {
            continue;
        }
        let &(image, [w, h]) = images
            .get(&alias.source_key)
            .ok_or_else(|| format!("{path}: missing dashboard texture {}", alias.token))?;
        let sampler = renderer
            .port_image_alias_with_address(image, alias.filter, alias.address_mode)
            .map_err(msg)?;
        assets.insert(
            alias.id.clone(),
            json!({"id": alias.id, "width": w, "height": h}),
        );
        images.insert(alias.id, (sampler, [w, h]));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn load_pack_fonts(
    client: &mut Client<'_>,
    modern_layout: bool,
) -> Result<FontBank, String> {
    load_hud_fonts(client, modern_layout, false)
}

fn load_hud_fonts(
    client: &mut Client<'_>,
    modern_layout: bool,
    roster: bool,
) -> Result<FontBank, String> {
    let mut font_candidates: Vec<String> = if modern_layout {
        vec![
            "font_/font@cn.bml".into(),
            "font_/font@zz.bml".into(),
            "font_/font.bml".into(),
            "gui_/font@cn.bml".into(),
            "gui_/font.bml".into(),
            "font/font@cn.bml".into(),
            "font/font.bml".into(),
        ]
    } else {
        vec![
            "font_/font@cn.bml".into(),
            "font/font@cn.bml".into(),
            "font_/font.bml".into(),
            "font/font.bml".into(),
            "gui_/font@cn.bml".into(),
            "gui/font@cn.bml".into(),
            "gui/font.bml".into(),
        ]
    };
    font_candidates.insert(0, "gui_/font/font@zz.bml".into());
    // These HUD families can use authored image atlases instead of a font bank.
    // An actual text request still requires its named bitmap font.
    let Some((font_path, xml)) = load_bml_xml(client, &font_candidates)? else {
        return Ok(FontBank::new());
    };
    let font_dir = font_path
        .rsplit_once('/')
        .map(|(dir, _)| dir.to_owned())
        .unwrap_or_default();
    let search_dirs = [
        font_dir,
        "font_".into(),
        "font".into(),
        "gui_".into(),
        "gui".into(),
    ];
    let mut fonts = FontBank::load_from_xml(&xml, |file| {
        let normalized = file.trim().replace('\\', "/");
        let trimmed = normalized.trim_start_matches('/');
        let mut candidates = Vec::new();
        if trimmed.contains('/') {
            candidates.push(trimmed.to_owned());
        }
        for dir in &search_dirs {
            if !dir.is_empty() {
                candidates.push(format!("{dir}/{trimmed}"));
            }
        }
        Ok(client.find_ui(&candidates)?.map(|(_, bytes)| bytes))
    })
    .map_err(|err| format!("{font_path}: {err}"))?;
    vector::bind(&mut fonts, &xml, client.directory(), &font_path);
    if roster {
        if let Err(error) = vector::bind_rank(&mut fonts, &xml, client, &font_path) {
            eprintln!("{font_path}: rank font unavailable: {error}");
        }
    }
    Ok(fonts)
}

fn pickup_icon(token: &str, path: &str) -> Option<u8> {
    let icon = token.strip_prefix("openkart_itemd")?.parse().ok()?;
    // The ordinary slot can fall back to itemd31. Its notice requires kart art.
    (icon != 31 || path.rsplit('/').next()?.starts_with("animald")).then_some(icon)
}

fn resolve_explicit_image_into(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    build: &mut UiBuild,
    token: &str,
    candidates: &[String],
) -> Result<Option<(u32, [u32; 2])>, String> {
    let key = token.to_ascii_lowercase();
    if let Some(&hit) = build.images.get(&key) {
        return Ok(Some(hit));
    }
    let Some((path, bytes)) = client.find_ui(candidates)? else {
        return Ok(None);
    };
    let (size, rgba) = decode_image(&path, &bytes).map_err(|err| format!("{path}: {err}"))?;
    let id = renderer
        .port_image(size[0], size[1], &[1001, 1001, 1006, 1006], &rgba, false)
        .map_err(msg)?;
    if let Some(icon) = pickup_icon(&key, &path) {
        build.pickup_images.insert(icon, id);
    }
    build.images.insert(key, (id, size));
    Ok(Some((id, size)))
}

fn resolve_hud_groups(
    renderer: &mut BevyRenderer,
    tree_id: u32,
    metas: &[ScreenGroupMeta],
    logical_size: [f64; 2],
    pack: &str,
    path: &str,
) -> Result<Vec<HudGroup>, String> {
    let geometry = renderer
        .ui_tree_geometry(tree_id)
        .map_err(msg)
        .map_err(|err| format!("{pack} HUD groups [{path}]: {err}"))?;
    let mut groups = Vec::new();
    for meta in metas {
        let bounds = resolve_node_bounds(
            &geometry,
            meta.bounds_node
                .as_ref()
                .map_or(meta.node, |(node, _)| *node),
            meta.bounds_node
                .as_ref()
                .map_or(meta.ancestors.as_slice(), |(_, ancestors)| {
                    ancestors.as_slice()
                }),
            logical_size,
            |id, parent| renderer.ui_tree_rectangle(tree_id, id, parent, "").ok(),
        )
        .filter(|rect| rect.iter().all(|v| v.is_finite()) && rect[2] > 0. && rect[3] > 0.);
        if let Some(bounds) = resolve(meta.requirement, pack, &meta.name, path, Ok(bounds))
            .map_err(|err| err.to_string())?
        {
            groups.push(HudGroup {
                node: meta.node,
                authored_rect: Rect::new(bounds[0], bounds[1], bounds[2], bounds[3]),
                anchor: meta.anchor,
            });
        }
    }
    Ok(groups)
}

mod opening;
mod scanner;
pub(super) use opening::OpeningWindows;
pub(super) use scanner::ScanRow;

// Nested fullscreen windows inherit the original 4:3 parent. Match the
// adaptive HUD canvas just as the pause menu does.
fn canvas_rect(layout: &DisplayLayout) -> String {
    format!("0 0 {} {}", layout.canvas_width, layout.canvas_height)
}

fn room_hud_stage(mode: crate::RaceMode) -> Option<RoomHudStage> {
    match mode {
        crate::RaceMode::SpeedSolo => Some(RoomHudStage::SpeedSolo),
        crate::RaceMode::SpeedTeam => Some(RoomHudStage::SpeedTeam),
        crate::RaceMode::ItemSolo => Some(RoomHudStage::ItemSolo),
        crate::RaceMode::ItemTeam => Some(RoomHudStage::ItemTeam),
        crate::RaceMode::TimeAttack | crate::RaceMode::InfiniteBoost => None,
    }
}

fn vehicle_document(
    windows: &[Value],
    client: &mut Client<'_>,
    pack: &str,
    modern_layout: bool,
    tachometer: Option<&str>,
    ghost_count: usize,
    nine_faces: Option<[&str; 2]>,
    art: VehicleHudArt,
    slot_item_ids: &[u32],
) -> Result<openkart_race_hud::document::HudUiDocument, String> {
    let mut doc = build_solo_hud_document_with_ghost_count(
        pack,
        |paths| {
            let mut loaded = load_bml_xml(client, paths)?;
            if !windows.is_empty() {
                if let Some((_, root)) = &mut loaded {
                    if let Some(screen) =
                        openkart_native_ui::host_tree::find_xml_mut(root, "ScreenUI")
                    {
                        // Scenario vision boards sit behind the whole HUD.
                        let (boards, controls) = windows.iter().partition::<Vec<_>, _>(|n| {
                            n["name"] == "ImageBoard"
                                && openkart_native_ui::host_tree::xml_attr(n, "name")
                                    .is_some_and(|v| v.starts_with("screenImg_"))
                        });
                        // Room pages stay visible when the racing instruments are hidden.
                        let (pages, controls) = controls.into_iter().partition::<Vec<_>, _>(|n| {
                            podium_names::is_window(n)
                                || results::is_window(n)
                                || room_notice::is_window(n)
                        });
                        screen["children"]
                            .as_array_mut()
                            .ok_or("Invalid ScreenUI")?
                            .extend(controls.into_iter().cloned());
                        let children = root["children"].as_array_mut().ok_or("Invalid HUD root")?;
                        children.splice(0..0, boards.into_iter().cloned());
                        children.extend(pages.into_iter().cloned());
                    }
                }
            }
            if let (Some((path, root)), Some([background, face])) = (&mut loaded, nine_faces) {
                if Some(path.as_str()) == tachometer {
                    use openkart_native_ui::host_tree::{find_xml_mut, set_xml_attr};
                    let background_node = find_xml_mut(root, "transformerFaceBg")
                        .ok_or("Missing Nine face backing")?;
                    set_xml_attr(background_node, "texture", background);
                    set_xml_attr(background_node, "hudThemedNineFace", "true");
                    let face_node =
                        find_xml_mut(root, "transformerFace").ok_or("Missing Nine face")?;
                    set_xml_attr(face_node, "texture", face);
                }
            }
            Ok(loaded)
        },
        modern_layout,
        false, // Resolve each button after template and image selection.
        ghost_count,
        tachometer,
        art,
        slot_item_ids,
    )
    .map_err(|err| format!("{pack} HUD template: {err}"))?;
    if modern_layout && client.region() == "cn" {
        for row in doc.source["nodes"]
            .as_array_mut()
            .ok_or("Missing HUD rows")?
        {
            bind_button_art(row, |token| {
                let candidates = pack_image_candidates(&doc.roots, token);
                Ok(client.find_ui(&candidates)?.map(|(_, bytes)| bytes))
            })?;
        }
    }
    Ok(doc)
}

// Match the selected button's four state images, not the directory index.
// Hash the ordered, fixed-width SHA-256 digests. Unknown or incomplete sets
// retain their authored text. Never suppress the accessible string binding.
fn bind_button_art(
    row: &mut Value,
    mut read: impl FnMut(&str) -> Result<Option<Vec<u8>>, String>,
) -> Result<(), String> {
    use openkart_race_hud::document::row_attr;
    use sha2::{Digest, Sha256};
    let expected = match (row_attr(row, "name"), row_attr(row, "text")) {
        (Some("pauseRetry"), Some("#sb(retry)")) => {
            "24ac474eac85815c3cf96a0e1938e1607b2b7dc04a1a3da4c4c4b8560976396a"
        }
        (Some("pauseLeave"), Some("#sb(goToMenu)")) => {
            "42435f797233befeec8b4162bc1aa706a4a70e0676d354e678d76ffc6464c2a5"
        }
        _ => return Ok(()),
    };
    let mut hash = Sha256::new();
    for token in openkart_native_ui::tree_source::state_icon_tokens(row) {
        let Some(token) = token else { return Ok(()) };
        let Some(bytes) = read(&token)? else {
            return Ok(());
        };
        hash.update(Sha256::digest(bytes));
    }
    if format!("{:x}", hash.finalize()) == expected {
        for attr in row["attrs"]
            .as_array_mut()
            .ok_or("Missing button attributes")?
        {
            if attr[0] == "text" {
                attr[1] = "".into();
            }
        }
        row["meta"]["displayText"] = "".into();
    }
    Ok(())
}

#[derive(Default)]
struct UiBuild {
    pickup_images: BTreeMap<u8, u32>,
    images: HashMap<String, (u32, [u32; 2])>,
    tree: Option<u32>,
    white: Option<u32>,
}

// Bindings mutate the shared document. Retry from a clean tree after
// excluding the failed component, never with a half-bound window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum RoomPart {
    Stage,
    Names,
    Results,
    Notices,
    TeamBoost,
}

// Only probe after a failed compilation. A successful prefix followed by
// a failing prefix identifies the window group that introduced the error.
// A broken base document must never evict unrelated room components.
fn room_document_failure(
    base: usize,
    groups: &[(RoomPart, usize)],
    has_stage: bool,
    mut compiles: impl FnMut(usize, bool) -> bool,
) -> Option<RoomPart> {
    if !compiles(base, has_stage) {
        return (has_stage && compiles(base, false)).then_some(RoomPart::Stage);
    }
    groups
        .iter()
        .find_map(|&(part, end)| (!compiles(end, has_stage)).then_some(part))
}

fn with_room_fallback<T>(
    native: bool,
    mut build: impl FnMut(&BTreeSet<RoomPart>, &mut Option<RoomPart>) -> Result<T, String>,
) -> Result<T, String> {
    let mut disabled = BTreeSet::new();
    loop {
        let mut failed = None;
        let error = match build(&disabled, &mut failed) {
            Ok(value) => return Ok(value),
            Err(error) if !native => return Err(error),
            Err(error) => error,
        };
        // Only failures attributed to room resources are recoverable.
        // Errors from the renderer and the base HUD still reach the host.
        let Some(part) = failed else {
            return Err(error);
        };
        if !disabled.insert(part) {
            return Err(error);
        }
        eprintln!("Room HUD fallback (disabled {disabled:?}): {error}");
    }
}

pub(super) fn load_ui_hud(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
    modern_layout: bool,
    vehicle: VehicleDashboard<'_>,
    participant_names: &[String],
    diagnostics: bool,
) -> Result<UiHud, String> {
    let native = client.is_p3563() && vehicle.room_mode.is_some();
    with_room_fallback(native, |disabled, failed| {
        let mut build = UiBuild::default();
        let result = build_ui_hud(
            renderer,
            client,
            session,
            modern_layout,
            &vehicle,
            participant_names,
            diagnostics,
            &mut build,
            disabled,
            failed,
        );
        if result.is_err() {
            if let Some(image) = build.white {
                let _ = renderer.port_remove(2, image);
            }
            if let Some(tree) = build.tree {
                let _ = renderer.ui_tree_remove(tree);
            }
            // Image and sampler IDs are issued monotonically by this Port.
            let mut ids: Vec<_> = build.images.into_values().map(|(id, _)| id).collect();
            ids.sort_unstable();
            for id in ids.into_iter().rev() {
                let _ = renderer.port_remove(2, id);
            }
        }
        result
    })
}

fn build_ui_hud(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
    modern_layout: bool,
    vehicle: &VehicleDashboard<'_>,
    participant_names: &[String],
    diagnostics: bool,
    build: &mut UiBuild,
    disabled: &BTreeSet<RoomPart>,
    failed: &mut Option<RoomPart>,
) -> Result<UiHud, String> {
    let pack = client.resource_version()?.to_owned();
    let enabled = |part| !disabled.contains(&part);
    let observer = vehicle.observer && client.is_p3563() && enabled(RoomPart::Stage);
    let tachometer = vehicle.path.filter(|_| !observer);
    let roster = vehicle.has_live_peers || vehicle.story.is_some_and(|m| !m.actors.is_empty());
    let final_mode = vehicle.room_mode.filter(|_| client.is_p3563());
    let art = if pack == "p2626" {
        VehicleHudArt::p2626(tachometer)
    } else if modern_layout {
        VehicleHudArt::modern(tachometer, vehicle.item_slot, vehicle.boost_gauge)
    } else {
        VehicleHudArt::default()
    };
    let stage = if observer {
        Some(RoomHudStage::Observer)
    } else {
        final_mode
            .filter(|_| enabled(RoomPart::Stage))
            .and_then(room_hud_stage)
    };
    let art = art
        .with_race_roster(roster)
        .with_story_actions(vehicle.story.is_some())
        .with_room_stage(stage)
        .with_item_mode(vehicle.item_mode);
    let mut slot_item_ids = available_slot_items(client)?;
    if vehicle.animal_icon.is_some() && !slot_item_ids.contains(&31) {
        slot_item_ids.push(31);
    }
    let (mut windows, mut opening) = OpeningWindows::load(client, vehicle.opening_tunes)?;
    if let Some(mission) = vehicle.story {
        windows.extend(crate::story::hud::windows(client, mission)?);
    }
    let base = windows.len();
    let mut groups = Vec::new();
    if let Some(mode) = final_mode {
        if enabled(RoomPart::Names) {
            windows.push(
                podium_names::window(client, participant_names.len() + 1)
                    .inspect_err(|_| *failed = Some(RoomPart::Names))?,
            );
            groups.push((RoomPart::Names, windows.len()));
        }
        if enabled(RoomPart::Results) {
            windows.push(
                results::window(client, mode, participant_names.len() + 1)
                    .inspect_err(|_| *failed = Some(RoomPart::Results))?,
            );
            groups.push((RoomPart::Results, windows.len()));
        }
        if enabled(RoomPart::Notices) {
            windows.extend(
                room_notice::windows(client).inspect_err(|_| *failed = Some(RoomPart::Notices))?,
            );
            groups.push((RoomPart::Notices, windows.len()));
        }
    }
    let mut standalone_team_boost = false;
    if enabled(RoomPart::TeamBoost) && !observer && final_mode == Some(crate::RaceMode::SpeedTeam) {
        if let Some(window) = team_boost::window(client, tachometer)
            .inspect_err(|_| *failed = Some(RoomPart::TeamBoost))?
        {
            standalone_team_boost = true;
            windows.push(window);
            groups.push((RoomPart::TeamBoost, windows.len()));
        }
    }
    let mut compile = |end: usize, use_stage: bool| {
        vehicle_document(
            &windows[..end],
            client,
            &pack,
            modern_layout,
            tachometer,
            participant_names.len(),
            vehicle.nine_faces,
            if use_stage {
                art
            } else {
                art.with_room_stage(None)
            },
            &slot_item_ids,
        )
    };
    let mut doc = compile(windows.len(), stage.is_some()).inspect_err(|_| {
        if final_mode.is_some() {
            *failed = room_document_failure(base, &groups, stage.is_some(), |end, use_stage| {
                compile(end, use_stage).is_ok()
            });
        }
    })?;
    if standalone_team_boost {
        doc.roots.push(team_boost::ROOT.into());
    }
    if let Some(icon) = vehicle.animal_icon {
        openkart_race_hud::assets::prefer_animal_booster(&mut doc.images, icon);
    }
    if vehicle
        .story
        .is_some_and(|m| m.report.kind.starts_with("ItemAttack"))
    {
        doc.roots.push("stage_/snItemAttackGame".into());
    }
    if diagnostics {
        eprintln!(
            "capture {pack} HUD tachometer={} slot={} boost={}",
            tachometer.unwrap_or("stage_/speedIndiGame/tachometer.bml"),
            doc.images
                .iter()
                .find(|image| image.token == "openkart_slot_frame")
                .and_then(|image| image.candidates.first())
                .map(String::as_str)
                .unwrap_or_default(),
            doc.solo_boost_template.unwrap_or(if vehicle.item_mode {
                "off"
            } else if vehicle.boost_gauge == "ht" {
                "ht"
            } else {
                "integrated"
            }),
        );
    }
    let region = client.region().to_owned();
    let pack_region = client.pack_region().to_owned();
    let pause_text_sources =
        doc.bind_pause_text(&region, &pack_region, |paths| load_bml_xml(client, paths))?;
    if diagnostics {
        eprintln!("capture pause text region={region} sources={pause_text_sources:?}");
    }
    let show_rows = doc.has_rank_rows;
    let fonts = load_hud_fonts(client, modern_layout, show_rows)
        .map_err(|err| format!("HUD fonts in {}: {err}", client.directory().display()))?;
    if let Err(error) = doc.bind_pause_text_fonts(&fonts) {
        eprintln!(
            "{}: {error}. Use arrow keys and Enter to choose a pause action.",
            client.directory().display()
        );
    }

    if !windows.is_empty() {
        opening.bind(&mut doc.source, &fonts)?;
        doc.roots.push("gui_/windowTemplate".into());
    }
    let room_tokens = doc.asset_tokens.len();
    let results = final_mode
        .filter(|_| enabled(RoomPart::Results))
        .map(|mode| results::Bindings::bind(client, &mut doc, mode, vehicle.kart_items_by_seat))
        .transpose()
        .inspect_err(|_| *failed = Some(RoomPart::Results))?;
    let podium_names = final_mode
        .filter(|_| enabled(RoomPart::Names))
        .map(|_| {
            podium_names::Bindings::bind(
                &mut doc,
                &fonts,
                vehicle.primary_slot,
                vehicle.driver_name,
                participant_names,
            )
        })
        .transpose()
        .inspect_err(|_| *failed = Some(RoomPart::Names))?;
    let room_notices = final_mode
        .filter(|_| enabled(RoomPart::Notices))
        .map(|_| room_notice::Bindings::bind(&mut doc, &fonts))
        .transpose()
        .inspect_err(|_| *failed = Some(RoomPart::Notices))?;
    // Binding adds team badges and dialog button states after the document
    // classified its sources. Missing decorative art must stay optional at draw time.
    doc.optional_sources.extend(
        doc.asset_tokens[room_tokens..]
            .iter()
            .map(|token| token.to_ascii_lowercase())
            .filter(|token| !doc.required_sources.contains_key(token)),
    );
    let mut observer_nodes = Vec::new();
    let mut rank_team_nodes = Vec::new();
    if show_rows {
        let mut labels = format!(
            "{}{}0123456789:-{}",
            vehicle.driver_name,
            participant_names.join(""),
            results.as_ref().map_or("", |v| v.retire.as_str())
        );
        if let Some(bindings) = &results {
            labels.push_str(&bindings.reward_glyphs);
            for name in bindings.kart_names.iter().flatten() {
                labels.push_str(name);
            }
        }
        for row in doc.source["nodes"]
            .as_array_mut()
            .ok_or("Missing HUD nodes")?
        {
            if let Some(slot) = openkart_race_hud::document::row_attr(row, "observerSeat") {
                observer_nodes.push((
                    slot.parse::<usize>().map_err(|_| "Bad observer seat")?,
                    row["id"].as_u64().ok_or("Missing observer marker")? as u32,
                ));
            }
            if let Some(slot) = openkart_race_hud::document::row_attr(row, "rankTintSlot") {
                let index = slot
                    .parse::<usize>()
                    .map_err(|_| "Invalid rank tint slot")?;
                rank_team_nodes
                    .push((index, row["id"].as_u64().ok_or("Missing tint node")? as u32));
                if let Some(Some(color)) = vehicle.rank_colors.get(index) {
                    let [a, r, g, b] = color.to_be_bytes();
                    row["attrs"]
                        .as_array_mut()
                        .ok_or("Missing rank attributes")?
                        .push(json!(["hudTint", format!("{a} {r} {g} {b}")]));
                }
                continue;
            }
            let Some(key) = openkart_race_hud::document::row_attr(row, "name") else {
                continue;
            };
            let text = if let Some(slot) = key.strip_prefix("openkartRiderName") {
                std::iter::once(vehicle.driver_name)
                    .chain(participant_names.iter().map(String::as_str))
                    .nth(slot.parse().map_err(|_| "Invalid rider slot")?)
                    .unwrap_or_default()
            } else if key.starts_with("final.") && row["kind"] == "Label" {
                &labels
            } else if key.starts_with("openkartRiderRank") {
                "12345678"
            } else {
                continue;
            };
            if row["kind"] == "CharPanel" {
                continue;
            }
            let authored = openkart_race_hud::document::row_attr(row, "textRender");
            let selected = authored
                .into_iter()
                .chain(["outline", "default"])
                .find_map(|font| fonts.text_metrics(font, text).map(|m| (font, m)));
            if let Some((font, metrics)) = selected {
                if diagnostics {
                    eprintln!("capture roster {key} font={font}");
                }
                let font = font.to_owned();
                row["meta"]["font"] = metrics;
                let attrs = row["attrs"]
                    .as_array_mut()
                    .ok_or("Missing rider label attributes")?;
                attrs.retain(|a| a[0] != "textRender" && a[0] != "literalText");
                attrs.extend([json!(["textRender", font]), json!(["literalText", "true"])]);
            }
        }
    }
    let story = crate::story::hud::Panels::bind(&mut doc.source, &fonts)?;
    let scan_rows = scanner::bind(&doc.source)?;
    let mut assets_map = serde_json::Map::new();
    for image in &doc.images {
        let result =
            resolve_explicit_image_into(renderer, client, build, &image.token, &image.candidates);
        if let Some((_, [w, h])) = resolve(
            image.requirement,
            &pack,
            image.token.as_str(),
            &image.candidates.join(" | "),
            result,
        )
        .map_err(|err| err.to_string())?
        {
            assets_map.insert(
                image.token.to_owned(),
                json!({"id": image.token.as_str(), "width": w, "height": h}),
            );
        }
    }
    let uploaded_images = &mut build.images;
    for token in &doc.asset_tokens {
        if doc
            .images
            .iter()
            .any(|image| image.token.as_str() == token.as_str())
            || assets_map.contains_key(token)
        {
            continue;
        }
        let result = resolve_pack_image_into(renderer, client, &doc.roots, uploaded_images, token);
        let resolved = match doc.required_sources.get(&token.to_ascii_lowercase()) {
            Some(source) => Some(
                source
                    .resolve(&pack, result)
                    .map_err(|err| err.to_string())?,
            ),
            None => resolve(
                Requirement::Optional,
                &pack,
                "authored UI source",
                token,
                result,
            )
            .map_err(|err| err.to_string())?,
        };
        if let Some((_, [w, h])) = resolved {
            assets_map.insert(token.clone(), json!({"id": token, "width": w, "height": h}));
        }
    }
    if let Some(path) =
        tachometer.filter(|path| modern_layout && path.starts_with("gui_/tachometer/"))
    {
        upload_dashboard_aliases(
            renderer,
            &mut doc.source,
            path,
            &mut assets_map,
            uploaded_images,
            diagnostics,
        )?;
    }
    doc.source["resources"]["assets"] = Value::Object(assets_map);
    let finish = doc.pack_nodes.finish_nodes();
    for action in [doc.overlay_nodes.countdown, finish.banner, finish.record]
        .into_iter()
        .flatten()
        .chain(doc.lap_action_nodes.values().copied())
    {
        let nodes = doc.source["nodes"]
            .as_array_mut()
            .ok_or("Missing HUD rows")?;
        let panel_ids = nodes
            .iter()
            .find(|row| row["id"] == action)
            .and_then(|row| row["children"].as_array())
            .ok_or("Missing action panels")?
            .clone();
        for row in nodes {
            if panel_ids.contains(&row["id"]) {
                let Some(pack) = openkart_race_hud::document::row_attr(row, "panelAnimPack") else {
                    if matches!(row["kind"].as_str(), Some("TonPanel" | "TonCharPanel")) {
                        return Err("Missing action panel animation".into());
                    }
                    continue;
                };
                let path = format!("gui_/winmation/{pack}.bml");
                let (_, animation) = load_bml_xml(client, std::slice::from_ref(&path))?
                    .ok_or_else(|| format!("Missing action animation {path}"))?;
                row["meta"]["panelAnimation"] = animation;
            }
        }
    }
    let tree_id = renderer
        .ui_tree_create_desktop(&doc.source.to_string())
        .map_err(msg)?;
    build.tree = Some(tree_id);
    if diagnostics {
        eprintln!(
            "capture HUD display nodes {:?} pauseButtons={:?} finish={finish:?}",
            doc.presentation_nodes, doc.pause_buttons
        );
    }

    let white_image = renderer
        .port_image(
            1,
            1,
            &[1001, 1001, 1006, 1006],
            &[255, 255, 255, 255],
            false,
        )
        .map_err(msg)?;

    build.white = Some(white_image);
    let minimap_bounds = resolve_hud_node_bounds(
        renderer,
        tree_id,
        doc.minimap_node,
        &doc.minimap_ancestors,
        doc.logical_size,
    )
    .map_err(|err| format!("{pack} HUD minimap [{}]: {err}", doc.stage_path))?;
    let classic_rank_list = match &doc.classic_rank_list {
        Some((node, ancestors)) if pack == "p872" => {
            resolve_hud_node_bounds(renderer, tree_id, Some(*node), ancestors, doc.logical_size)?
        }
        _ => None,
    };
    let classic_rank_digit = if classic_rank_list.is_some() {
        resolve_hud_node_bounds(
            renderer,
            tree_id,
            doc.pack_nodes.classic_rank,
            &doc.classic_rank_digit_ancestors,
            doc.logical_size,
        )?
    } else {
        None
    };
    let classic_rank_group = doc
        .classic_rank_list
        .as_ref()
        .and_then(|(node, ancestors)| {
            doc.screen_groups
                .iter()
                .find(|meta| meta.node == *node || ancestors.contains(&meta.node))
                .map(|meta| meta.node)
        });
    let groups = resolve_hud_groups(
        renderer,
        tree_id,
        &doc.screen_groups,
        doc.logical_size,
        &pack,
        &doc.stage_path,
    )?;
    let dashboard = if tachometer.is_some() {
        openkart_race_hud::dashboard::Dashboard::bind(
            &doc.source,
            tachometer,
            &renderer.ui_tree_geometry(tree_id).map_err(msg)?,
        )?
    } else {
        None
    };
    let mut rank_sizes = BTreeMap::new();
    let rank_board = if show_rows {
        let nodes = doc.source["nodes"]
            .as_array()
            .ok_or("Missing rank board nodes")?;
        let node = |name: &str| -> Result<u32, String> {
            nodes
                .iter()
                .find(|row| openkart_race_hud::document::row_attr(row, "name") == Some(name))
                .and_then(|row| row["id"].as_u64())
                .map(|id| id as u32)
                .ok_or_else(|| format!("Missing rank board node {name}"))
        };
        use openkart_race_hud::rank::{Binding, Board};
        let rows = std::iter::once(vehicle.driver_name)
            .chain(participant_names.iter().map(String::as_str))
            .enumerate()
            .map(|(slot, name)| {
                let portrait = !modern_layout && slot == 0;
                let row = node(&format!("openkartRiderRow{slot}"))?;
                let rect = renderer
                    .ui_tree_rectangle(
                        tree_id,
                        row,
                        &[0., 0., doc.logical_size[0], doc.logical_size[1]],
                        "",
                    )
                    .map_err(msg)?;
                let [_, _, width, height, ..] = rect[..] else {
                    return Err("Invalid rider row".into());
                };
                rank_sizes.insert(row, [width, height]);
                Ok::<_, String>(Binding {
                    id: slot.to_string(),
                    height,
                    row,
                    rank: modern_layout
                        .then(|| node(&format!("openkartRiderRank{slot}")))
                        .transpose()?,
                    name: (!portrait)
                        .then(|| node(&format!("openkartRiderName{slot}")))
                        .transpose()?,
                    name_text: (!portrait).then(|| name.to_owned()),
                    marker: None,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let gap = if let Some(list) = classic_rank_list {
            // Keep the normal spacing when possible. Reserve one portrait
            // height for warnings so even a long list stays above the mirror.
            let available = doc.logical_size[1] * MIRROR_TOP
                - list[1]
                - openkart_race_hud::rider_portrait::SIZE;
            let free = available - rows.iter().map(|row| row.height).sum::<f64>();
            (free / participant_names.len() as f64)
                .floor()
                .clamp(0., doc.classic_row_gap)
        } else if rows.len() >= 8 {
            // Keep the last name above the resting rear-view panel.
            0.
        } else {
            2.
        };
        let board = Board { rows, gap };
        board.validate()?;
        Some(board)
    } else {
        None
    };
    let style = HudStyle::from_modern_layout(modern_layout);
    let mut hud = RaceHud::new(style, doc.pack_nodes, doc.overlay_nodes, groups);
    hud.set_combined_lap(doc.combined_lap);
    if let Some(mut dashboard) = dashboard {
        dashboard.set_item_mode(vehicle.item_mode);
        hud.bind_dashboard(dashboard);
    }
    if let Some(template) = doc.solo_boost_template {
        let boost = openkart_race_hud::retained_boost::RetainedNineBoost::bind_template(
            &doc.source,
            template,
            &renderer.ui_tree_geometry(tree_id).map_err(msg)?,
        )?
        .ok_or_else(|| format!("{template}: authored solo boost nodes are missing"))?;
        if diagnostics {
            eprintln!("capture retained boost template={template}");
        }
        hud.bind_retained_boost(boost);
    }
    let team_boost = standalone_team_boost
        .then(|| {
            team_boost::Bindings::bind(
                &doc.source,
                &renderer.ui_tree_geometry(tree_id).map_err(msg)?,
            )
        })
        .transpose()
        .inspect_err(|_| *failed = Some(RoomPart::TeamBoost))?;
    hud.slot_definitions = doc.slots;
    hud.slot_style = doc.slot_style;
    let layout = DisplayLayout::from_metrics([1, 1], 1.0, doc.logical_size, true);

    let panels = panels::Panels::load(
        renderer,
        client,
        session,
        &doc.source,
        tachometer,
        tree_id,
        doc.logical_size,
    )?;
    let dashboard_source = tachometer.map(|path| {
        let nodes: Vec<_> = doc.source["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| {
                openkart_race_hud::document::row_attr(row, "hudSourceTemplate") == Some(path)
            })
            .collect();
        json!({"nodes": nodes}).to_string()
    });
    Ok(UiHud {
        story,
        panels,
        dashboard_source,
        dashboard_clock: None,
        opening,
        node_values: Default::default(),
        manual_dual_boost: vehicle.manual_dual_boost,
        tree_id,
        lap_action_nodes: doc.lap_action_nodes,
        active_lap_action: None,
        minimap_bounds,
        minimap_physical: None,
        classic_rank_list,
        classic_rank_digit,
        classic_rank_group,
        classic_rank_offset: 0.,
        classic_rider_y: 0.,
        rank_sizes,
        rank_board,
        results,
        podium_names,
        team_boost,
        room_notices,
        observer_nodes,
        rank_team_nodes,
        scan_rows,
        rank_layout: openkart_race_hud::rank::BoardLayout::live(),
        logical_size: doc.logical_size,
        pack,
        stage_path: doc.stage_path,
        optional_sources: doc.optional_sources,
        required_sources: doc.required_sources,
        roots: doc.roots,
        fonts,
        white_image,
        uploaded_images: std::mem::take(uploaded_images),
        pickup_images: std::mem::take(&mut build.pickup_images),
        text_images: TextImages::default(),
        version: 0,
        barriers: 0,
        pause_interaction: [0; 3],
        room_notice_interaction: [0; 3],
        hud,
        presentation_nodes: doc.presentation_nodes,
        pause_buttons: doc.pause_buttons,
        layout,
    })
}

mod text_images;
pub(super) use text_images::TextImages;

struct PackUiAssetHost<'a, 'b> {
    renderer: &'a mut BevyRenderer,
    client: &'a mut Client<'b>,
    roots: &'a [String],
    pack: &'a str,
    optional_sources: &'a BTreeSet<String>,
    required_sources: &'a BTreeMap<String, openkart_race_hud::assets::AuthoredSource>,
    uploaded_images: &'a mut HashMap<String, (u32, [u32; 2])>,
}

impl PackUiAssetHost<'_, '_> {
    fn resolve_image(&mut self, token: &str) -> Result<Option<(u32, [u32; 2])>, String> {
        let requirement = if self.optional_sources.contains(&token.to_ascii_lowercase()) {
            Requirement::Optional
        } else {
            Requirement::Required
        };
        let result = resolve_pack_image_into(
            self.renderer,
            self.client,
            self.roots,
            self.uploaded_images,
            token,
        );
        if let Some(source) = self.required_sources.get(&token.to_ascii_lowercase()) {
            return source
                .resolve(self.pack, result)
                .map(Some)
                .map_err(|err| err.to_string());
        }
        resolve(
            requirement,
            self.pack,
            "NativeUI image source",
            token,
            result,
        )
        .map_err(|err| err.to_string())
    }
}

enum RequestRound {
    Converged { version: u32, barriers: u32 },
    Fulfilled { pending: usize },
}

/// Runs the bounded UI frame / asset request convergence loop, returning an
/// explicit error if pending requests fail to converge within `max_rounds`.
fn run_request_convergence<F>(max_rounds: usize, mut run_round: F) -> Result<(u32, u32), String>
where
    F: FnMut(bool) -> Result<RequestRound, String>,
{
    let mut last_pending = 0usize;
    for round in 0..=max_rounds {
        match run_round(round < max_rounds)? {
            RequestRound::Converged { version, barriers } => return Ok((version, barriers)),
            RequestRound::Fulfilled { pending } => last_pending = pending,
        }
    }
    Err(format!(
        "UI asset requests did not converge after {max_rounds} iterations ({last_pending} pending)"
    ))
}

#[derive(Default)]
pub(super) struct HudNodeValues {
    attrs: HashMap<(u32, &'static str), String>,
    horizontal: HashMap<u32, f64>,
    score_roll: Option<results::ScoreRoll>,
    pending_attrs: HashMap<(u32, &'static str), String>,
}

impl HudNodeValues {
    fn submit(
        &mut self,
        mut horizontal: BTreeMap<u32, f64>,
        score_roll: Option<results::ScoreRoll>,
        fonts: &FontBank,
        commit: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        self.pending_attrs
            .retain(|key, value| self.attrs.get(key) != Some(value));
        horizontal.retain(|id, value| self.horizontal.get(id) != Some(value));
        let score_roll = score_roll.filter(|roll| Some(roll) != self.score_roll.as_ref());
        if self.pending_attrs.is_empty() && horizontal.is_empty() && score_roll.is_none() {
            return Ok(());
        }

        let mut rows = BTreeMap::<u32, Value>::new();
        for (&(id, key), value) in &self.pending_attrs {
            let row = rows.entry(id).or_insert_with(|| json!({"id": id}));
            match key {
                "displayText" | "layoutText" => row["metaPatch"][key] = json!(value),
                "guildText" => {
                    let font = ["outline16", "outline", "default"]
                        .into_iter()
                        .find_map(|font| fonts.text_metrics(font, value).map(|m| (font, m)));
                    if let Some((font, metrics)) = font {
                        row["attrsPatch"]["text"] = json!(value);
                        row["attrsPatch"]["textRender"] = json!(font);
                        row["metaPatch"]["displayText"] = json!(value);
                        row["metaPatch"]["font"] = metrics;
                    }
                }
                _ => row["attrsPatch"][key] = json!(value),
            }
        }
        for (&id, &offset) in &horizontal {
            let row = rows.entry(id).or_insert_with(|| json!({"id": id}));
            row["metaPatch"]["horizontal"] = json!(offset);
        }
        if let Some(roll) = &score_roll {
            for (id, glyphs) in roll.iter().flatten() {
                let row = rows.entry(*id).or_insert_with(|| json!({"id": id}));
                row["metaPatch"]["digitRoll"] = json!(glyphs);
            }
        }
        let rows: Vec<_> = rows.into_values().collect();
        commit(&json!({"nodes": rows}).to_string())?;
        self.attrs.extend(self.pending_attrs.drain());
        self.horizontal.extend(horizontal);
        self.score_roll = score_roll.or(self.score_roll);
        Ok(())
    }

    fn invalidate(&mut self) {
        self.attrs.clear();
        self.horizontal.clear();
        self.score_roll = None;
    }
}

// Independent of lap banners. Reconstruct the origin from the accepted
// frame so a late join or coalesced update samples the current digit.
fn patch_finish_count(
    id: u32,
    time: f64,
    elapsed: Option<u32>,
    pending: &mut HashMap<(u32, &'static str), String>,
) {
    pending.insert((id, "visible"), elapsed.is_some().to_string());
    if let Some(ms) = elapsed {
        let start = (time - f64::from(ms)).max(0.);
        pending.insert((id, "nativeControlStartMs"), start.to_string());
    }
}

impl UiHud {
    pub(super) fn update_lap_action(
        &mut self,
        renderer: &mut BevyRenderer,
        action: Option<(&str, f64)>,
    ) -> Result<(), String> {
        let next =
            action.and_then(|(name, start)| self.lap_action_nodes.get(name).map(|&id| (id, start)));
        if self.active_lap_action == next {
            return Ok(());
        }
        let mut rows = Vec::new();
        let previous = self
            .active_lap_action
            .filter(|old| next.is_none_or(|next| old.0 != next.0));
        if let Some((id, _)) = previous {
            rows.push(json!({"id": id, "attrsPatch": {"visible": "false"}}));
        }
        if let Some((id, start)) = next {
            rows.push(json!({"id": id, "attrsPatch": {"visible": "true", "nativeControlStartMs": start.to_string()}}));
        }
        renderer
            .ui_tree_patch(self.tree_id, &json!({"nodes": rows}).to_string())
            .map_err(msg)?;
        if let Some((id, _)) = previous {
            self.node_values.attrs.remove(&(id, "visible"));
        }
        if let Some((id, _)) = next {
            self.node_values.attrs.remove(&(id, "visible"));
            self.node_values.attrs.remove(&(id, "nativeControlStartMs"));
        }
        self.active_lap_action = next;
        Ok(())
    }

    pub(super) fn update(
        &mut self,
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
        obs: &FrameObservation,
        presentation: HudPresentation,
        metrics: ViewportMetrics,
        total_laps: u32,
        gauge_full: bool,
        participant_progress: &ParticipantProgress,
        room: &crate::desktop::room::Results,
    ) -> Result<bool, String> {
        let dashboard_clock = DashboardClock {
            generation: obs.revision.generation,
            simulation: obs.revision.simulation,
            tick: obs.dashboard.frame_tick_ms,
            draft_on: obs.dashboard.draft_on,
        };
        let (reset, sample_dashboard, emit_edges) =
            dashboard_clock.sampling(self.dashboard_clock, presentation.timing.paused);
        if reset {
            self.node_values.invalidate();
            // Retry reuses the tree and panel views at the new race tick.
            if let Some(source) = &self.dashboard_source {
                renderer.ui_tree_patch(self.tree_id, source).map_err(msg)?;
            }
            self.panels.reset(renderer, dashboard_clock.tick)?;
            self.hud.reset();
            self.rank_layout = openkart_race_hud::rank::BoardLayout::live();
        }
        self.layout = results::display_layout(metrics, self.logical_size, room);
        let progress = participant_progress.standings(ProgressRow::primary(obs, presentation));
        let time = presentation.timing.time_ms;
        let board = self
            .rank_board
            .as_ref()
            .map(|board| {
                use openkart_race_hud::rank::{Observation, Participant};
                let participants = progress
                    .iter()
                    .enumerate()
                    .map(|(slot, (row, rank))| Participant {
                        id: slot.to_string(),
                        distance: -f64::from(*rank),
                        finished: row.finish.is_some(),
                        out: row.out,
                    })
                    .collect();
                let sample = Observation {
                    time_ms: time,
                    participants,
                    opponents_win_ties: true,
                    finish_only: false,
                };
                board.plan(&mut self.rank_layout, &sample, time, time, false)
            })
            .transpose()?;
        let input = HudInput {
            gauge_full,
            rank: progress[0].1,
            lap: participant_progress.observed_lap.unwrap_or(obs.lap),
            slot_lock: participant_progress.slot_lock,
            ..obs.hud_input(presentation, total_laps)
        };
        let dashboard = sample_dashboard.then(|| {
            let mut sample = obs.dashboard.clone();
            sample.manual = self.manual_dual_boost;
            sample
        });
        let plan = self.hud.plan_solo_sampled(
            input,
            dashboard.as_ref(),
            &self.layout,
            presentation,
            self.presentation_nodes,
            emit_edges,
        )?;
        self.minimap_physical = plan.minimap_rect;

        // Resolve overlapping HUD and rank updates before comparing values.
        // Later writes keep their original precedence within the frame.
        let pending = &mut self.node_values.pending_attrs;
        pending.clear();
        self.opening.update(obs, &self.layout, pending)?;
        if let Some(boost) = &self.team_boost {
            boost.patch(&obs.dashboard, presentation.screen_visible, pending)?;
        }
        scanner::patch(
            &self.scan_rows,
            participant_progress,
            &progress,
            presentation.screen_visible && !obs.finished,
            pending,
        );

        for patch in plan.patches {
            pending.insert((patch.node, patch.attribute_name()), patch.value);
        }
        if let Some(&id) = self.lap_action_nodes.get(FINISH_COUNT_ACTION) {
            patch_finish_count(id, time, room.finish_count_ms, pending);
        }
        for &(seat, id) in &self.observer_nodes {
            pending.insert(
                (id, "visible"),
                (room.observed_seat == Some(seat)).to_string(),
            );
        }
        if let Some(board) = board {
            self.classic_rider_y = board.local_y;
            for &(row, node) in &self.rank_team_nodes {
                if let Some([r, g, b]) = participant_progress.rank_team_color(row) {
                    pending.insert((node, "hudTint"), format!("255 {r} {g} {b}"));
                }
            }
            for patch in board.patches {
                if patch.attribute_name() == "text" {
                    pending.insert((patch.node, "displayText"), patch.value.clone());
                }
                pending.insert((patch.node, patch.attribute_name()), patch.value);
            }
            for (node, [_, y]) in board.motions {
                let [width, height] = self.rank_sizes[&node];
                pending.insert(
                    (node, "windowRect"),
                    format!("0 {y} {width} {}", y + height),
                );
            }
        }
        if sample_dashboard {
            self.panels.advance(
                renderer,
                plan.dashboard_plays,
                f64::from(dashboard_clock.tick),
            )?;
        }
        let mut horizontal_by_node: BTreeMap<u32, f64> =
            plan.horizontal_offsets.into_iter().collect();
        self.story
            .patch(&self.layout, pending, &mut horizontal_by_node);
        let score_roll = self.results.as_mut().and_then(|bindings| {
            if room.page().is_some() {
                pending.insert((bindings.root, "windowRect"), canvas_rect(&self.layout));
            }
            bindings.patch(room, pending, &mut horizontal_by_node)
        });
        if let Some(names) = &self.podium_names {
            names.patch(
                room,
                &participant_progress.rider_name_positions,
                &participant_progress.teams,
                &self.layout,
                pending,
            );
        }
        if let Some(bindings) = &self.room_notices {
            bindings.patch(room.notice, &self.layout, pending);
        }
        self.classic_rank_offset = self
            .classic_rank_group
            .and_then(|node| horizontal_by_node.get(&node).copied())
            .unwrap_or(0.);
        self.node_values
            .submit(horizontal_by_node, score_roll, &self.fonts, |patch| {
                renderer.ui_tree_patch(self.tree_id, patch).map_err(msg)?;
                Ok(())
            })?;
        if sample_dashboard {
            self.dashboard_clock = Some(dashboard_clock);
        }

        let frame = self.layout.frame();
        let tree_id = self.tree_id;
        let white_image = self.white_image;
        let roots = &self.roots;
        let fonts = &self.fonts;
        let uploaded_images = &mut self.uploaded_images;
        let text_images = &mut self.text_images;
        let mut fulfilled = BTreeSet::new();
        let interaction = if room.notice.is_some() {
            self.room_notice_interaction
        } else if presentation.pause_menu_visible {
            self.pause_interaction
        } else {
            [0; 3]
        };

        let (version, barriers) = run_request_convergence(MAX_REQUEST_ROUNDS, |can_resolve| {
            let status = renderer
                .ui_tree_frame(
                    tree_id,
                    presentation.timing.time_ms + room.age_ms,
                    &frame,
                    &interaction,
                    &[],
                )
                .map_err(msg)?;
            let version = status.get(1).copied().unwrap_or(0.0) as u32;
            let pending = status.get(2).copied().unwrap_or(0.0) as usize;
            let barriers = status.get(3).copied().unwrap_or(0.0) as u32;
            if pending == 0 {
                return Ok(RequestRound::Converged { version, barriers });
            }
            if !can_resolve {
                return Ok(RequestRound::Fulfilled { pending });
            }
            let req_text = renderer.ui_tree_requests(tree_id).map_err(msg)?;
            let reqs: Value =
                serde_json::from_str(&req_text).map_err(|e| format!("ui requests json: {e}"))?;
            let rows = reqs
                .as_array()
                .ok_or_else(|| "ui_tree_requests payload was not a JSON array".to_string())?;
            let mut responses = Vec::with_capacity(rows.len());
            let leased = renderer.ui_tree_leased_images(tree_id).map_err(msg)?;
            let free = renderer.port_free_image_slots().map_err(msg)?;
            text_images.trim(&leased, free, rows.len(), |id| {
                renderer.port_remove(2, id).map_err(msg)
            })?;
            let mut host = PackUiAssetHost {
                renderer,
                client,
                roots,
                pack: &self.pack,
                optional_sources: &self.optional_sources,
                required_sources: &self.required_sources,
                uploaded_images,
            };
            let checkpoint = text_images.checkpoint();
            let wave = (|| -> Result<(), String> {
                for row in rows {
                    let key = row["key"].as_str().ok_or("Missing UI request key")?;
                    if !fulfilled.insert(key.to_owned()) {
                        return Err(format!("Repeated HUD dependency {key:?}"));
                    }
                    let source = match row["kind"].as_str() {
                        Some("solid") => encode_solid_response(
                            key,
                            white_image,
                            row["style"].as_str().unwrap_or_default(),
                        )?,
                        Some("source") => {
                            // Absence belongs only to this tree's active descriptors.
                            // Read/decode/upload errors propagate and are retried.
                            match host
                                .resolve_image(row["source"].as_str().unwrap_or(key))
                                .map_err(|err| {
                                    format!("{} HUD draw [{}]: {err}", self.pack, self.stage_path)
                                })? {
                                Some((id, size)) => encode_source_response(key, id, size, [1.; 4]),
                                None => encode_source_response(key, white_image, [1, 1], [0.; 4]),
                            }
                        }
                        Some("textSource") => {
                            let image = text_images.resolve(
                                key,
                                &row["extra"],
                                fonts,
                                |[w, h], rgba| {
                                    host.renderer
                                        .port_image(w, h, &[1001, 1001, 1006, 1006], rgba, false)
                                        .map_err(msg)
                                },
                            )?;
                            if let Some((id, size)) = image {
                                encode_source_response(key, id, size, [1.; 4])
                            } else {
                                encode_source_response(key, white_image, [1, 1], [0.; 4])
                            }
                        }
                        other => return Err(format!("Unsupported desktop UI source {other:?}")),
                    };
                    responses.push(source);
                }
                host.renderer
                    .ui_tree_assets(tree_id, &Value::Array(responses).to_string(), &[], &[])
                    .map_err(msg)
            })();
            if let Err(error) = wave {
                text_images.rollback(checkpoint, |id| {
                    host.renderer.port_remove(2, id).map_err(msg)
                })?;
                return Err(error);
            }
            Ok(RequestRound::Fulfilled { pending })
        })?;

        let prepared = (|| {
            if text_images.over_budget() {
                let leased = renderer.ui_tree_leased_images(tree_id).map_err(msg)?;
                text_images.trim(&leased, 0, 0, |id| renderer.port_remove(2, id).map_err(msg))?;
            }
            self.panels.prepare(renderer, tree_id, version, &self.hud)
        })();
        if let Err(error) = prepared {
            let _ = renderer.ui_tree_discard(tree_id, version);
            return Err(error);
        }
        self.version = version;
        self.barriers = barriers;
        Ok(plan.request_gauge_full)
    }
}

fn pack_image_key(token: &str) -> String {
    token.trim().replace('\\', "/").to_ascii_lowercase()
}

fn pack_image_candidates(roots: &[String], token: &str) -> Vec<String> {
    let normalized = token.trim().replace('\\', "/");
    let mut candidates = Vec::new();
    let trimmed = normalized.trim_start_matches('/');
    if trimmed.contains('/') {
        if std::path::Path::new(trimmed).extension().is_some() {
            candidates.push(trimmed.to_owned());
        } else {
            for ext in ["png", "dds", "tga"] {
                candidates.push(format!("{trimmed}.{ext}"));
            }
        }
    }
    for root in roots {
        if std::path::Path::new(trimmed).extension().is_some() {
            candidates.push(format!("{root}/{trimmed}"));
        } else {
            for ext in ["png", "dds", "tga"] {
                candidates.push(format!("{root}/{trimmed}.{ext}"));
            }
        }
    }
    candidates
}

fn resolve_pack_image_into(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    roots: &[String],
    uploaded_images: &mut HashMap<String, (u32, [u32; 2])>,
    token: &str,
) -> Result<Option<(u32, [u32; 2])>, String> {
    let cache_key = pack_image_key(token);
    if cache_key.is_empty() {
        return Ok(None);
    }
    if let Some(&hit) = uploaded_images.get(&cache_key) {
        return Ok(Some(hit));
    }
    let candidates = pack_image_candidates(roots, token);
    let Some((path, bytes)) = client.find_ui(&candidates)? else {
        return Ok(None);
    };
    let (size, rgba) = decode_image(&path, &bytes).map_err(|err| format!("{path}: {err}"))?;
    let id = renderer
        .port_image(size[0], size[1], &[1001, 1001, 1006, 1006], &rgba, false)
        .map_err(msg)?;
    uploaded_images.insert(cache_key, (id, size));
    Ok(Some((id, size)))
}

fn resolve_hud_node_bounds(
    renderer: &mut BevyRenderer,
    tree_id: u32,
    node: Option<u32>,
    ancestors: &[u32],
    logical_size: [f64; 2],
) -> Result<Option<[f64; 4]>, String> {
    let Some(target) = node else {
        return Ok(None);
    };
    let geometry = renderer.ui_tree_geometry(tree_id).map_err(msg)?;
    Ok(resolve_node_bounds(
        &geometry,
        target,
        ancestors,
        logical_size,
        |id, parent| renderer.ui_tree_rectangle(tree_id, id, parent, "").ok(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pickup_notice_uses_itemd_and_only_kart_specific_animal_art() {
        assert_eq!(
            pickup_icon("openkart_itemd0", "item/slot/itemd0.png"),
            Some(0)
        );
        assert_eq!(pickup_icon("openkart_item0", "item/slot/item0.png"), None);
        assert_eq!(
            pickup_icon("openkart_itemd31", "item/slot/itemd31.png"),
            None
        );
        assert_eq!(
            pickup_icon("openkart_itemd31", "item_/slot/animald241.dds"),
            Some(31)
        );
    }

    #[test]
    fn hud_node_values_keep_rank_text_and_offsets_together() {
        let mut values = HudNodeValues::default();
        values.pending_attrs.insert((4, "displayText"), "2".into());
        values.pending_attrs.insert((4, "text"), "2".into());
        values
            .submit(
                BTreeMap::from([(4, 12.)]),
                None,
                &FontBank::new(),
                |patch| {
                    let v: Value = serde_json::from_str(patch).unwrap();
                    assert_eq!(
                        v["nodes"][0]["metaPatch"],
                        json!({"horizontal":12.,"displayText":"2"})
                    );
                    assert_eq!(v["nodes"][0]["attrsPatch"]["text"], "2");
                    Ok(())
                },
            )
            .unwrap();
    }

    #[test]
    fn hud_node_values_only_submit_effective_changes_and_resend_after_reset() {
        let mut values = HudNodeValues::default();
        values.pending_attrs.insert((4, "text"), "first".into());
        values.pending_attrs.insert((4, "text"), "last".into());
        values.pending_attrs.insert((4, "visible"), "true".into());
        values
            .submit(BTreeMap::from([(4, 3.)]), None, &FontBank::new(), |patch| {
                let patch: Value = serde_json::from_str(patch).unwrap();
                assert_eq!(
                    patch["nodes"],
                    json!([{"id": 4, "attrsPatch": {"text": "last", "visible": "true"},
                            "metaPatch": {"horizontal": 3.}}])
                );
                Ok(())
            })
            .unwrap();

        values.pending_attrs.insert((4, "text"), "last".into());
        values
            .submit(BTreeMap::from([(4, 3.)]), None, &FontBank::new(), |_| {
                panic!("unchanged HUD")
            })
            .unwrap();
        for _ in 0..2 {
            values.pending_attrs.insert((4, "text"), "new".into());
            let result =
                values.submit(BTreeMap::from([(4, 3.)]), None, &FontBank::new(), |patch| {
                    let patch: Value = serde_json::from_str(patch).unwrap();
                    assert_eq!(
                        patch["nodes"],
                        json!([{"id": 4, "attrsPatch": {"text": "new"}}])
                    );
                    Err("commit failed".into())
                });
            assert!(result.is_err());
        }

        values.invalidate();
        values.pending_attrs.clear();
        values.pending_attrs.insert((4, "text"), "last".into());
        values
            .submit(BTreeMap::from([(4, 3.)]), None, &FontBank::new(), |patch| {
                let patch: Value = serde_json::from_str(patch).unwrap();
                assert_eq!(
                    patch["nodes"],
                    json!([{"id": 4, "attrsPatch": {"text": "last"}, "metaPatch": {"horizontal": 3.}}])
                );
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn shadow_rank_badge_refreshes_suffix_uv_across_live_rank_changes() {
        use openkart_native_ui::{tree, tree_paint};
        use openkart_race_hud::{
            orchestrator::{OverlayNodes, PackNodes},
            rank::ghost_race_rows,
            AttributeKind, DisplayLayout, HudInput, HudStyle, RaceHud,
        };

        let character = |panel_width: f64,
                         glyph_width: f64,
                         glyph_height: f64,
                         row_width: f64,
                         font_characters: &str| {
            json!({
                "left": 0,
                "top": 0,
                "right": panel_width,
                "fontWidth": glyph_width,
                "fontHeight": glyph_height,
                "fontX": 0,
                "fontY": 0,
                "spaceOffset": 0,
                "centerAlign": false,
                "rightAlign": false,
                "rowWidth": row_width,
                "fontCharacters": font_characters
            })
        };
        let source = json!({
            "root": 1,
            "defaults": {},
            "nodes": [
                {"id":1,"kind":"Window","attrs":[["windowSize","1024 768"]],"children":[2],"meta":{}},
                {"id":2,"kind":"Container","attrs":[["name","ScreenUI"],["windowRect","fullscreen"]],"children":[3],"meta":{}},
                {"id":3,"kind":"Container","attrs":[
                    ["name","openkartRankGroup"],["leftTopWH","0 0 229 80"],
                    ["align","vcenter"],["adjust","0 -200"]
                ],"children":[4,5],"meta":{}},
                {"id":4,"kind":"CharPanel","attrs":[
                    ["name","openkartRankNumber"],["leftTopWH","24 2 64 80"],
                    ["texture","big_num"],["fontSize","64 80"],["fontStr","0123456789"],
                    ["fontPos","0 0"],["text","1"],["allowVertical","true"]
                ],"children":[],"meta":{
                    "images":{"big_num":"rank_number_source"},
                    "imageSizes":{"big_num":[512,160]},
                    "character":character(64.,64.,80.,512.,"0123456789")
                }},
                {"id":5,"kind":"CharPanel","attrs":[
                    ["name","openkartRankSuffix"],["leftTopWH","83 2 40 28"],
                    ["texture","st"],["fontSize","40 28"],["fontStr","1230"],
                    ["fontPos","0 0"],["text","1"],["align","bottom"]
                ],"children":[],"meta":{
                    "images":{"st":"rank_suffix_source"},
                    "imageSizes":{"st":[160,28]},
                    "character":character(40.,40.,28.,800.,"1230")
                }}
            ]
        });
        let mut world = bevy_ecs::world::World::new();
        let tree_id = tree::create(&mut world, &source.to_string()).unwrap();
        let viewport = [1024., 768., 1024., 768., 1., 0., 0., 0., 1.];
        let mut frame =
            tree_paint::advance(&mut world, tree_id, 0., &viewport, &[0; 3], &[]).unwrap();
        if frame[2] != 0. {
            let requests: Vec<Value> =
                serde_json::from_str(&tree_paint::requests(&world, tree_id).unwrap()).unwrap();
            let response = requests
                .iter()
                .map(|request| {
                    let key = request["key"].as_str().unwrap();
                    let (image, [width, height]) = match key {
                        "rank_number_source" => (1001, [512, 160]),
                        "rank_suffix_source" => (1002, [160, 28]),
                        _ => panic!("unexpected rank badge source {key}"),
                    };
                    json!({
                        "key":key,"image":image,"width":width,"height":height,
                        "imageWidth":width,"imageHeight":height,"x":0,"y":0,"premultiplied":0
                    })
                })
                .collect::<Vec<_>>();
            tree_paint::resolve(&mut world, tree_id, &json!(response).to_string(), &[], &[])
                .unwrap();
            frame = tree_paint::advance(&mut world, tree_id, 0., &viewport, &[0; 3], &[]).unwrap();
        }
        assert_eq!(
            frame[2], 0.,
            "rank images should be resident before cycling"
        );

        let mut hud = RaceHud::new(
            HudStyle::Modern,
            PackNodes::default(),
            OverlayNodes {
                rank_number: Some(4),
                rank_suffix: Some(5),
                ..Default::default()
            },
            Vec::new(),
        );
        let layout = DisplayLayout::from_metrics([1024, 768], 1., [1024., 768.], false);
        let mut node_values = HudNodeValues::default();
        let mut latest_time = 0.;
        let mut last_suffix_code = None;
        for (tick, expected_rank) in [1_u32, 2, 3, 4, 1, 5, 6, 7, 8].into_iter().enumerate() {
            let mut rank_order = vec![expected_rank];
            rank_order.extend((1..=8).filter(|rank| *rank != expected_rank));
            let progress = rank_order
                .iter()
                .map(|rank| (10. - f64::from(*rank), None))
                .collect::<Vec<_>>();
            let rank = ghost_race_rows(&progress)
                .into_iter()
                .find(|(slot, _, _)| *slot == 0)
                .unwrap()
                .2;
            assert_eq!(rank, expected_rank, "simulation rank at sample {tick}");
            let suffix_code = openkart_race_hud::format::rank_suffix_code(expected_rank);
            let suffix_changed = last_suffix_code != Some(suffix_code);

            let plan = hud
                .plan(
                    &HudInput {
                        rank,
                        time_ms: f64::from((tick as u32 + 1) * 16),
                        ..Default::default()
                    },
                    &layout,
                )
                .unwrap();
            for patch in plan.patches {
                assert_eq!(patch.kind, AttributeKind::Text);
                node_values
                    .pending_attrs
                    .insert((patch.node, patch.attribute_name()), patch.value);
            }
            let mut submitted = None;
            node_values
                .submit(BTreeMap::new(), None, &FontBank::new(), |wire| {
                    let patch: Value = serde_json::from_str(wire).unwrap();
                    let rows = patch["nodes"].as_array().unwrap();
                    assert_eq!(
                        rows.len(),
                        1 + usize::from(suffix_changed),
                        "rank nodes must patch according to changed glyphs at sample {tick}: {patch}"
                    );
                    assert_eq!(
                        rows.iter().find(|row| row["id"] == 4).unwrap()["attrsPatch"]["text"],
                        expected_rank.to_string()
                    );
                    let suffix_row = rows.iter().find(|row| row["id"] == 5);
                    if suffix_changed {
                        assert_eq!(suffix_row.unwrap()["attrsPatch"]["text"], suffix_code);
                    } else {
                        assert!(suffix_row.is_none(), "unchanged suffix should stay cached");
                    }
                    tree::patch(&mut world, tree_id, wire)?;
                    submitted = Some(patch);
                    Ok(())
                })
                .unwrap();
            assert!(
                submitted.is_some(),
                "rank change at sample {tick} must patch"
            );
            last_suffix_code = Some(suffix_code);

            latest_time = f64::from((tick as u32 + 1) * 16);
            frame = tree_paint::advance(&mut world, tree_id, latest_time, &viewport, &[0; 3], &[])
                .unwrap();
            assert_eq!(frame[2], 0.);
            let snapshot = tree_paint::snapshot(&world, tree_id, frame[1] as u32, 0).unwrap();
            let batches = snapshot.batches();
            let number = batches
                .iter()
                .find(|batch| batch.image == 1001)
                .expect("rank number render command");
            assert_eq!(number.bytes.len(), openkart_native_ui::quads::STRIDE);
            let number_vertices = openkart_native_ui::quads::expand(&number.bytes).unwrap();
            let number_index = expected_rank as usize;
            let number_u0 = (number_index % 8) as f32 * 64. / 512.;
            let number_u1 = number_u0 + 64. / 512.;
            let number_v0 = (number_index / 8) as f32 * 80. / 160.;
            let number_v1 = number_v0 + 80. / 160.;
            assert_eq!(
                [
                    number_vertices[2],
                    number_vertices[3],
                    number_vertices[26],
                    number_vertices[27],
                ],
                [number_u0, number_v0, number_u1, number_v1],
                "rank digit UV must follow its cell in the original 512x160 atlas"
            );
            assert_eq!(
                [
                    number_vertices[0],
                    number_vertices[1],
                    number_vertices[12],
                    number_vertices[13],
                    number_vertices[24],
                    number_vertices[25],
                    number_vertices[36],
                    number_vertices[37],
                ],
                [24., 146., 88., 146., 88., 226., 24., 226.],
                "rank digit must keep its authored position and 64x80 extent"
            );

            let suffix = batches
                .iter()
                .find(|batch| batch.image == 1002)
                .expect("suffix render command");
            assert_eq!(suffix.bytes.len(), openkart_native_ui::quads::STRIDE);
            let vertices = openkart_native_ui::quads::expand(&suffix.bytes).unwrap();
            let glyph_index = match suffix_code {
                "1" => 0,
                "2" => 1,
                "3" => 2,
                "0" => 3,
                _ => unreachable!(),
            };
            let u0 = glyph_index as f32 * 40. / 160.;
            let u1 = (glyph_index + 1) as f32 * 40. / 160.;
            assert_eq!(
                [vertices[2], vertices[3], vertices[26], vertices[27]],
                [u0, 0., u1, 1.]
            );
            assert_eq!(
                [
                    vertices[0],
                    vertices[1],
                    vertices[12],
                    vertices[13],
                    vertices[24],
                    vertices[25],
                    vertices[36],
                    vertices[37],
                ],
                [83., 196., 123., 196., 123., 224., 83., 224.],
                "suffix must keep its authored bottom alignment and 40x28 extent"
            );
        }
        assert_eq!(latest_time, 144.);
    }

    use openkart_native_ui::{
        host_tree::{compile_and_resolve_bounds, FlatTreeBuilder},
        raster::BitmapFont,
    };

    #[test]
    fn corrected_draft_flag_resamples_without_replaying_dashboard_edges() {
        let active = DashboardClock {
            generation: 1,
            simulation: 371,
            tick: 15_520,
            draft_on: true,
        };
        let corrected = DashboardClock {
            draft_on: false,
            ..active
        };
        assert_eq!(
            corrected.sampling(Some(active), false),
            (false, true, false)
        );
        assert_eq!(
            corrected.sampling(Some(active), true),
            (false, false, false)
        );
        assert_eq!(
            corrected.sampling(Some(corrected), false),
            (false, false, false)
        );
    }

    #[test]
    fn xun_pause_and_repeated_revision_reuse_cached_charger_fill_and_play_once() {
        use openkart_race_hud::{presentation::HudTiming, tachometer::Input, AttributeKind};
        let path = "gui_/tachometer/xun/tacho.bml";
        let rows = json!({"nodes":[
            {"id":1,"attrs":[["name","kmh3"],["hudSourceTemplate",path]]},
            {"id":2,"attrs":[["name","instChargerGauge"],["hudSourceTemplate",path]]},
            {"id":3,"kind":"Play1SPanel","attrs":[["name","charger"],["hudSourceTemplate",path]]}
        ]});
        let dashboard = openkart_race_hud::dashboard::Dashboard::bind(&rows, Some(path), &[])
            .unwrap()
            .unwrap();
        let mut hud = RaceHud::new(
            HudStyle::Modern,
            Default::default(),
            Default::default(),
            vec![],
        );
        hud.bind_dashboard(dashboard);
        let layout = DisplayLayout::from_metrics([1024, 768], 1., [1024., 768.], true);
        let mut last = None;
        let mut sample = Input::default();
        sample.charger.capacity = 4;

        for (generation, simulation, tick, paused, count, sampled, plays, fill) in [
            (1, 1, 100, false, 0, true, 0, Some(0.)),
            (1, 2, 120, false, 1, true, 1, Some(0.025)),
            (1, 2, 120, false, 1, false, 0, None),
            (1, 2, 120, true, 1, false, 0, None),
            (1, 3, 140, true, 1, false, 0, None),
            (1, 3, 140, false, 1, true, 0, Some(0.05)),
            (2, 1, 10, true, 0, true, 0, Some(0.)),
        ] {
            let clock = DashboardClock {
                generation,
                simulation,
                tick,
                draft_on: false,
            };
            let (reset, take_sample, emit_edges) = clock.sampling(last, paused);
            assert_eq!(take_sample, sampled);
            assert_eq!(reset, generation == 2);
            if reset {
                hud.reset();
            }
            sample.frame_tick_ms = tick;
            sample.charger.count = count;
            let presentation = HudPresentation::new(
                HudTiming {
                    paused,
                    time_ms: f64::from(tick),
                    ..Default::default()
                },
                true,
                Default::default(),
            );
            let plan = hud
                .plan_solo_sampled(
                    HudInput::default(),
                    take_sample.then_some(&sample),
                    &layout,
                    presentation,
                    Default::default(),
                    emit_edges,
                )
                .unwrap();
            assert_eq!(plan.dashboard_plays.len(), plays);
            let patch = plan
                .patches
                .iter()
                .find(|p| p.node == 2 && p.kind == AttributeKind::FillY);
            match (patch, fill) {
                (Some(patch), Some(expected)) => {
                    assert!((patch.value.parse::<f64>().unwrap() - expected).abs() < 1e-6);
                }
                (None, None) => {}
                _ => panic!("Unexpected FillY patch at tick {tick}"),
            }
            if take_sample {
                last = Some(clock);
            }
        }
    }

    pub(super) fn synthetic_bitmap_font() -> BitmapFont {
        // 3x3 single-bit glyphs for '1' and 'A'.
        let bmx = vec![0x92u8, 0x00, 0x7A, 0x01];
        let mut bmh = Vec::new();
        bmh.extend_from_slice(&2u16.to_le_bytes());
        bmh.extend_from_slice(&3u32.to_le_bytes());
        bmh.extend_from_slice(&3u32.to_le_bytes());
        bmh.extend_from_slice(&1u32.to_le_bytes());
        bmh.extend_from_slice(&(b'1' as u16).to_le_bytes());
        bmh.extend_from_slice(&(b'1' as u16).to_le_bytes());
        bmh.push(3u8);
        bmh.extend_from_slice(&0u32.to_le_bytes());
        bmh.extend_from_slice(&(b'A' as u16).to_le_bytes());
        bmh.extend_from_slice(&(b'A' as u16).to_le_bytes());
        bmh.push(3u8);
        bmh.extend_from_slice(&2u32.to_le_bytes());
        bmh.extend_from_slice(&(bmx.len() as u32).to_le_bytes());
        BitmapFont::from_bmh_bmx(&bmh, &bmx).unwrap()
    }

    #[test]
    fn text_image_hit_skips_font_lookup_and_upload() {
        let mut fonts = FontBank::new();
        fonts.insert_bitmap("hud", synthetic_bitmap_font());
        let mut cache = TextImages::default();
        let extra = json!({"font":"hud","fill":"white","outline":"black","text":"A1"});
        let key = extra.to_string();
        let image = cache.resolve(&key, &extra, &fonts, |_, _| Ok(77)).unwrap();
        assert_eq!(image, Some((77, [6, 3])));
        assert_eq!(
            cache
                .resolve(&key, &extra, &FontBank::new(), |_, _| panic!())
                .unwrap(),
            image
        );
        assert!(cache
            .resolve("missing", &extra, &FontBank::new(), |_, _| panic!())
            .is_err());
    }

    #[test]
    fn guild_text_patch_measures_receipt_glyphs_in_the_authored_font() {
        let mut fonts = FontBank::new();
        fonts.insert_bitmap("outline16", synthetic_bitmap_font());
        let mut values = HudNodeValues::default();
        values.pending_attrs.insert((4, "guildText"), "A1".into());
        values
            .submit(BTreeMap::new(), None, &fonts, |wire| {
                let patch: Value = serde_json::from_str(wire).unwrap();
                let row = &patch["nodes"][0];
                assert_eq!(row["attrsPatch"]["textRender"], "outline16");
                assert_eq!(row["metaPatch"]["displayText"], "A1");
                assert_eq!(row["metaPatch"]["font"]["advances"], json!({"1":3,"A":3}));
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn last_response_wave_gets_a_validation_pass() {
        let result = run_request_convergence(1, |can_resolve| {
            Ok(if can_resolve {
                RequestRound::Fulfilled { pending: 1 }
            } else {
                RequestRound::Converged {
                    version: 42,
                    barriers: 0,
                }
            })
        });
        assert_eq!(result, Ok((42, 0)));
    }

    #[test]
    fn non_convergent_request_loop_returns_error() {
        let mut calls = 0usize;
        let err = run_request_convergence(MAX_REQUEST_ROUNDS, |_| {
            calls += 1;
            Ok(RequestRound::Fulfilled { pending: 3 })
        })
        .unwrap_err();
        assert_eq!(calls, MAX_REQUEST_ROUNDS + 1);
        assert!(err.contains("did not converge"), "{err}");
    }

    fn minimap_capture_rect(
        physical: [u32; 2],
        logical: [f64; 2],
        bounds: [f64; 4],
    ) -> (f64, f64, f64, f64) {
        let layout = DisplayLayout::from_metrics(physical, 1., logical, true);
        let rect = Rect::new(bounds[0], bounds[1], bounds[2], bounds[3]);
        let shift = if layout.adaptive {
            openkart_race_hud::adaptive_hud_offset(
                rect,
                layout.canvas_width,
                0.,
                Some("minimap"),
                logical[0],
            )
            .unwrap()
        } else {
            0.
        };
        let [x, y, w, h] = layout.project_rect(rect, shift);
        (x, y, w, h)
    }

    fn verify_minimap_route_and_sky_pixels(
        rgba: &[u8],
        width: u32,
        height: u32,
        logical_ui: [f64; 2],
        minimap_rect: [f64; 4],
        marker_rgb: [u8; 3],
    ) -> Result<(), String> {
        let w = width as usize;
        let h = height as usize;
        if rgba.len() != w * h * 4 {
            return Err(format!(
                "unexpected RGBA buffer length {} for {width}x{height}",
                rgba.len()
            ));
        }
        let pixel = |x: usize, y: usize| -> [f64; 3] {
            let at = (y * w + x) * 4;
            [
                f64::from(rgba[at]),
                f64::from(rgba[at + 1]),
                f64::from(rgba[at + 2]),
            ]
        };

        // 1. Verify right-horizon scenery (not blank sky) in upper-right quadrant.
        let mut green_trees = 0usize;
        let mut warm_buildings = 0usize;
        for y in (h * 12 / 100)..(h * 32 / 100) {
            for x in (w * 55 / 100)..(w * 95 / 100) {
                let [r, g, b] = pixel(x, y);
                if g > b + 15.0 && g > 80.0 {
                    green_trees += 1;
                }
                if r > b + 20.0 && r > 120.0 {
                    warm_buildings += 1;
                }
            }
        }
        if !(green_trees > 200 && warm_buildings > 200) {
            return Err(format!(
                "right horizon missing scenery (green_trees={green_trees}, warm_buildings={warm_buildings})"
            ));
        }

        // 2. Locate the colored player marker and white route in the authored viewport.
        let (left, top, mw, mh) = minimap_capture_rect([width, height], logical_ui, minimap_rect);
        let x0 = (left.round().max(0.0) as usize).min(w.saturating_sub(1));
        let y0 = (top.round().max(0.0) as usize).min(h.saturating_sub(1));
        let x1 = ((left + mw).round() as usize).min(w);
        let y1 = ((top + mh).round() as usize).min(h);
        if !(x1 > x0 + 16 && y1 > y0 + 16) {
            return Err("minimap rect too small".into());
        }

        let mut marker_count = 0usize;
        let mut marker_x_sum = 0usize;
        let mut marker_y_sum = 0usize;
        let marker_rgb = marker_rgb.map(f64::from);
        for y in y0..y1 {
            for x in x0..x1 {
                if pixel(x, y) == marker_rgb {
                    marker_count += 1;
                    marker_x_sum += x - x0;
                    marker_y_sum += y - y0;
                }
            }
        }
        if marker_count <= 100 {
            return Err(format!(
                "minimap player marker missing (marker_count={marker_count})"
            ));
        }
        let cx = marker_x_sum / marker_count;
        let cy = marker_y_sum / marker_count;
        let box_w = x1 - x0;
        let box_h = y1 - y0;

        let scan_y = y0 + cy.saturating_sub(box_h * 18 / 100);
        let luma = |x: usize| {
            let [r, g, b] = pixel(x, scan_y);
            0.299 * r + 0.587 * g + 0.114 * b
        };
        let on_route_max = ((x0 + cx.saturating_sub(box_w / 10))
            ..(x0 + (cx + box_w / 10).min(box_w)))
            .map(luma)
            .fold(0.0_f64, f64::max);
        let mut off_route_samples: Vec<f64> = ((x0 + 4)
            ..(x0 + cx.saturating_sub(box_w / 4).max(8)))
            .map(luma)
            .collect();
        off_route_samples.sort_by(|a, b| a.total_cmp(b));
        let off_route_p25 = off_route_samples
            .get(off_route_samples.len() / 4)
            .copied()
            .unwrap_or(0.0);
        let contrast = on_route_max - off_route_p25;
        if contrast <= 40.0 {
            return Err(format!(
                "white track outline missing in minimap viewport (on_route={on_route_max:.1}, off_route={off_route_p25:.1}, delta={contrast:.1})"
            ));
        }
        Ok(())
    }

    #[test]
    fn minimap_pixel_regression_helper_detects_white_route_and_rejects_black_minimap() {
        let logical_ui = [800.0, 600.0];
        let xml = json!({
            "name": "Window",
            "attributes": [
                {"name": "name", "value": "root"},
                {"name": "windowRect", "value": "0 0 800 600"}
            ],
            "children": [
                {
                    "name": "Window",
                    "attributes": [
                        {"name": "name", "value": "minimap"},
                        {"name": "windowRect", "value": "560 200 760 400"},
                        {"name": "visible", "value": "false"}
                    ],
                    "children": []
                }
            ]
        });
        let mut builder = FlatTreeBuilder::new();
        let root_id = builder.emit(&xml, None);
        let minimap_id = builder.first_named("minimap").unwrap();
        let ancestors = builder.ancestors(minimap_id);
        let source = json!({
            "root": root_id,
            "sourceRows": true,
            "coordinateSpace": {"width": 800, "height": 600},
            "resources": {"frames": Value::Null, "assets": {}},
            "defaults": {},
            "nodes": builder.nodes,
        });
        let minimap_rect =
            compile_and_resolve_bounds(&source, minimap_id, &ancestors, logical_ui).unwrap();

        let width = 320u32;
        let height = 180u32;
        let mut rgba = vec![40u8; (width * height * 4) as usize];
        for px in rgba.chunks_exact_mut(4) {
            px[3] = 255;
        }
        for y in (height * 12 / 100)..(height * 32 / 100) {
            for x in (width * 55 / 100)..(width * 75 / 100) {
                let at = ((y * width + x) * 4) as usize;
                rgba[at..at + 4].copy_from_slice(&[40, 170, 50, 255]);
            }
            for x in (width * 75 / 100)..(width * 95 / 100) {
                let at = ((y * width + x) * 4) as usize;
                rgba[at..at + 4].copy_from_slice(&[210, 160, 90, 255]);
            }
        }
        let (left, top, mw, mh) = minimap_capture_rect([width, height], logical_ui, minimap_rect);
        let x0 = left.round() as u32;
        let y0 = top.round() as u32;
        let cx = x0 + (mw * 0.5).round() as u32;
        let cy = y0 + (mh * 0.5).round() as u32;
        let marker_rgb = [240, 30, 20];
        for y in (cy - 6)..(cy + 6) {
            for x in (cx - 6)..(cx + 6) {
                let at = ((y * width + x) * 4) as usize;
                rgba[at..at + 4].copy_from_slice(&[240, 30, 20, 255]);
            }
        }
        // Blank/black minimap without route must be rejected.
        assert!(verify_minimap_route_and_sky_pixels(
            &rgba,
            width,
            height,
            logical_ui,
            minimap_rect,
            marker_rgb,
        )
        .is_err());

        // Paint white route outline inside the compiled minimap bounds -> must pass.
        for y in y0..(y0 + mh.round() as u32) {
            for x in (cx - 3)..(cx + 3) {
                if y >= cy - 6 && y < cy + 6 && x >= cx - 6 && x < cx + 6 {
                    continue;
                }
                let at = ((y * width + x) * 4) as usize;
                rgba[at..at + 4].copy_from_slice(&[115, 115, 115, 255]);
            }
        }
        verify_minimap_route_and_sky_pixels(
            &rgba,
            width,
            height,
            logical_ui,
            minimap_rect,
            marker_rgb,
        )
        .unwrap();
    }

    #[test]
    #[ignore = "requires OPENKART_VERIFY_CAPTURE_* and OPENKART_TEST_*_DATA env vars"]
    fn captured_release_screenshots_verify_sky_and_minimap_route() {
        for (capture_env, pack_env, modern_layout, kart) in [
            (
                "OPENKART_VERIFY_CAPTURE_P3563",
                "OPENKART_TEST_P3563_DATA",
                true,
                "dragonSaberX",
            ),
            (
                "OPENKART_VERIFY_CAPTURE_P872",
                "OPENKART_TEST_P872_DATA",
                false,
                "practiceR4",
            ),
        ] {
            let capture_path = std::env::var(capture_env).unwrap_or_else(|_| {
                panic!(
                    "missing required env var {capture_env}; set both {capture_env} and {pack_env} before running with --ignored"
                )
            });
            let pack_path = std::env::var(pack_env).unwrap_or_else(|_| {
                panic!(
                    "missing required env var {pack_env}; set both {capture_env} and {pack_env} before running with --ignored"
                )
            });

            let mut client = Client::open(std::path::Path::new(&pack_path))
                .unwrap_or_else(|e| panic!("open pack {pack_path}: {e}"));
            let pack = client.resource_version().unwrap().to_owned();
            let doc = openkart_race_hud::document::build_hud_ui_document(
                &pack,
                |paths| load_bml_xml(&mut client, paths),
                modern_layout,
            )
            .unwrap_or_else(|e| panic!("build HUD UI document for {pack_path}: {e}"));
            let minimap_node = doc
                .minimap_node
                .unwrap_or_else(|| panic!("minimap node missing in {pack_path}"));
            let minimap_rect = compile_and_resolve_bounds(
                &doc.source,
                minimap_node,
                &doc.minimap_ancestors,
                doc.logical_size,
            )
            .unwrap_or_else(|e| panic!("resolve minimap bounds for {pack_path}: {e}"));
            let [_, r, g, b] = crate::discovery::PaintTable::load(&mut client)
                .paint(crate::AssetKind::Kart, kart)
                .expect("capture kart paint missing")
                .primary
                .to_be_bytes();

            let bytes =
                std::fs::read(&capture_path).unwrap_or_else(|e| panic!("read {capture_path}: {e}"));
            let (w, h, rgba) = openkart_resources::image_codecs::decode_png(&bytes)
                .unwrap_or_else(|e| panic!("decode {capture_path}: {e}"));
            verify_minimap_route_and_sky_pixels(
                &rgba,
                w,
                h,
                doc.logical_size,
                minimap_rect,
                [r, g, b],
            )
            .unwrap_or_else(|e| panic!("{capture_env} ({capture_path}): {e}"));
        }
    }
}

#[test]
fn unknown_button_art_keeps_the_authored_label() {
    use openkart_race_hud::document::row_attr;
    for available in [true, false] {
        let mut row = json!({"attrs":[["name","pauseRetry"],["text","#sb(retry)"],
            ["iconSet","btn_singleAgain@zz"],["ariaLabel","#sb(retry)"]]});
        bind_button_art(&mut row, |_| Ok(available.then(|| vec![0; 16]))).unwrap();
        assert_eq!(row_attr(&row, "text"), Some("#sb(retry)"));
        assert_eq!(row_attr(&row, "ariaLabel"), Some("#sb(retry)"));
    }
}

#[test]
#[ignore = "requires the original P3563 Data directory"]
fn p3563_direct_hud_loads_each_authored_room_stage() -> Result<(), String> {
    use openkart_race_hud::document::row_attr;

    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("Missing P3563 Data")?;
    let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    assert!(client.is_p3563());
    let pack = client.resource_version()?;
    let tacho = Some("gui_/tachometer/dual/tacho.bml");
    let observer = vehicle_document(
        &[],
        &mut client,
        pack,
        true,
        None,
        3,
        None,
        VehicleHudArt::modern(None, "", "")
            .with_room_stage(Some(RoomHudStage::Observer))
            .with_race_roster(true),
        &[],
    )?;
    assert_eq!(
        observer.stage_path,
        "stage_/observerGame/stage_window@zz.bml"
    );
    let check_count = |doc: &openkart_race_hud::document::HudUiDocument| -> Result<(), String> {
        use openkart_native_ui::{
            tree::Node,
            tree_animation::{control_sample, panel_text},
        };

        let id = doc.lap_action_nodes[FINISH_COUNT_ACTION];
        let rows = doc.source["nodes"].as_array().unwrap();
        let window = rows.iter().find(|row| row["id"] == id).unwrap();
        let child = rows
            .iter()
            .find(|row| row["id"] == window["children"][0])
            .unwrap();
        assert_eq!(row_attr(child, "texture"), Some("digit_count@zz"));
        assert_eq!(row_attr(child, "panelAnimPack"), Some("count"));
        assert_eq!(row_attr(child, "windowSize"), Some("120 84"));
        assert_eq!(row_attr(child, "adjust"), Some("0 -80"));
        let digits = Node::parse(child)?;
        let control = Node::parse(window)?;
        // Atlas cells 9 through 0 contain the images 10 through 1.
        for (ms, key) in [(9_584, "0"), (992, "9"), (1_008, "8"), (0, "9")] {
            let now = 40_000. + f64::from(ms);
            let mut attrs = HashMap::new();
            patch_finish_count(id, now, Some(ms), &mut attrs);
            assert_eq!(attrs[&(id, "visible")], "true");
            let active = control.patch(&json!({"attrsPatch": {
                "nativeControlStartMs": attrs[&(id, "nativeControlStartMs")]
            }}))?;
            let (elapsed, _) = control_sample(&active, now)?.unwrap();
            assert_eq!(elapsed, f64::from(ms));
            assert_eq!(panel_text(&digits, Some(elapsed))?, key);
            patch_finish_count(id, now, None, &mut attrs);
            assert_eq!(attrs[&(id, "visible")], "false");
        }
        Ok(())
    };
    check_count(&observer)?;
    assert!(observer.minimap_node.is_some() && observer.has_rank_rows);
    assert!(observer.pack_nodes.speed_hand.is_none());
    assert!(observer.pack_nodes.speed_text.is_none());
    assert_eq!(
        observer.source["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| row_attr(n, "observerSeat").is_some())
            .count(),
        12
    );
    for (mode, folder, cloud, second_cut) in [
        (crate::RaceMode::SpeedSolo, "speedIndiGame", false, false),
        (crate::RaceMode::SpeedTeam, "speedTeamGame", false, true),
        (crate::RaceMode::ItemSolo, "itemIndiGame", true, false),
        (crate::RaceMode::ItemTeam, "itemTeamGame", true, true),
    ] {
        let mut windows = vec![results::window(&mut client, mode, 2)?];
        windows.extend(room_notice::windows(&mut client)?);
        let doc = vehicle_document(
            &windows,
            &mut client,
            pack,
            true,
            tacho,
            1,
            None,
            VehicleHudArt::modern(tacho, "", "")
                .with_room_stage(room_hud_stage(mode))
                .with_race_roster(true)
                .with_item_mode(mode.is_item()),
            &[],
        )?;
        assert_eq!(doc.stage_path, format!("stage_/{folder}/mq_window@zz.bml"));
        let has = |name| {
            doc.source["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row_attr(row, "name") == Some(name))
        };
        assert_eq!(has("cloud2Effect"), cloud, "{mode:?}");
        assert_eq!(has("cutEffect2"), second_cut, "{mode:?}");
        assert_eq!(
            has("deadAp"),
            mode == crate::RaceMode::SpeedTeam,
            "{mode:?}"
        );
        assert!(!has("trainingResultPanel") && !has("pause"), "{mode:?}");
        assert!(has("final.window") && has("room.notice.leave"), "{mode:?}");
        assert!(doc.minimap_node.is_some() && doc.has_rank_rows, "{mode:?}");
        assert!(doc.lap_action_nodes.contains_key("winner"), "{mode:?}");
        check_count(&doc)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires a modern CN Data directory with localized pause art"]
fn selected_cn_pause_and_slot_art() -> Result<(), String> {
    use openkart_race_hud::document::row_attr;
    let path = std::env::var("OPENKART_TEST_PACK").unwrap();
    let mut client = Client::open_with_region(std::path::Path::new(&path), crate::Region::Cn)?;
    let pack = client.resource_version()?;
    let tacho = Some("gui_/tachometer/v1/tacho.bml");
    let mut doc = vehicle_document(
        &[],
        &mut client,
        pack,
        true,
        tacho,
        0,
        None,
        VehicleHudArt::modern(tacho, "", ""),
        &[],
    )?;
    doc.bind_pause_text("cn", "cn", |paths| load_bml_xml(&mut client, paths))?;
    for name in ["pauseRetry", "pauseLeave"] {
        let row = doc.source["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row_attr(row, "name") == Some(name))
            .unwrap();
        assert_eq!(row_attr(row, "text"), Some(""));
        let label = row_attr(row, "ariaLabel").unwrap();
        assert!(!label.is_empty() && !label.starts_with("#sb("));
        eprintln!("{name}: {label}");
    }
    let slot = doc
        .images
        .iter()
        .find(|image| image.token == "openkart_slot_frame")
        .unwrap();
    let (file, bytes) = client.find_ui(&slot.candidates)?.unwrap();
    eprintln!("slot={file}");
    assert!(file.ends_with("/slot_v1.png"));
    decode_image(&file, &bytes).map_err(|err| err.to_string())?;
    for (face, name) in ["freeze_slot", "pumpkin_slot", "talisman_slot"]
        .iter()
        .enumerate()
    {
        let token = format!("openkart_{name}");
        let art = doc
            .images
            .iter()
            .find(|image| image.token == token)
            .unwrap();
        let (file, bytes) = client.find_ui(&art.candidates)?.unwrap();
        assert_eq!(decode_image(&file, &bytes).unwrap().0, [256, 128]);
        assert_eq!(doc.overlay_nodes.slot_icons.len(), 3);
        for (i, nodes) in doc.overlay_nodes.slot_icons.iter().enumerate() {
            assert!(nodes.locks[face].is_some());
            let node = format!("openkartSlot{i}_{name}");
            let row = doc.source["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row_attr(row, "name") == Some(node.as_str()))
                .unwrap();
            assert_eq!(row_attr(row, "texture"), Some(token.as_str()));
            assert_eq!(
                row_attr(row, "uvRect"),
                Some(if i == 0 { "72 0 164 92" } else { "0 0 72 72" })
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn vehicle_dashboard_templates_bind_and_advance() {
    let dir = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open(std::path::Path::new(&dir)).unwrap();
    let pack = client.resource_version().unwrap().to_owned();
    for folder in ["ht", "nine", "dual", "v1", "xun"] {
        let path = format!("gui_/tachometer/{folder}/tacho.bml");
        let doc = vehicle_document(
            &[],
            &mut client,
            &pack,
            true,
            Some(&path),
            0,
            None,
            VehicleHudArt::default(),
            &[],
        )
        .unwrap_or_else(|e| panic!("{folder}: {e}"));
        let panel_names = doc.source["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["kind"] == "Play1SPanel")
            .filter_map(|r| openkart_race_hud::document::row_attr(r, "name"))
            .collect::<BTreeSet<_>>();
        if folder == "dual" {
            // The transformation cards are hidden at load time but need the
            // same intrinsic camera extent as the initially visible card.
            for name in ["xgen_bg1", "xgen_bg2", "xgen_bg3"] {
                let row = doc.source["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|r| openkart_race_hud::document::row_attr(r, "name") == Some(name))
                    .unwrap();
                let id = row["id"].as_u64().unwrap() as u32;
                let bounds = openkart_native_ui::host_tree::compile_and_resolve_bounds(
                    &doc.source,
                    id,
                    &[id],
                    doc.logical_size,
                )
                .unwrap();
                assert_eq!(bounds[2..], [256., 256.], "{name}");
            }
        }
        let mut dashboard =
            openkart_race_hud::dashboard::Dashboard::bind(&doc.source, Some(&path), &[])
                .unwrap()
                .unwrap();
        let mut obs = FrameObservation::default();
        obs.dashboard.display_speed = 120.;
        obs.dashboard.auto_charge_low_speed = 110.;
        obs.dashboard.dual_booster_state = Some(0);
        let mut patches = Vec::new();
        for tick in [1, 401, 501, 1001] {
            obs.dashboard.frame_tick_ms = tick;
            let (rows, events) = dashboard.plan(&obs.dashboard, tick == 1).unwrap();
            patches.extend(rows);
            for event in &events {
                assert!(
                    panel_names.contains(event.name.as_str()),
                    "{folder}: {}",
                    event.name
                );
            }
            if folder == "nine" {
                assert_eq!(
                    events.iter().any(|event| event.name == "sideEffect"),
                    tick == 401
                );
            }
        }
        assert!(
            patches
                .iter()
                .any(|row| row.attribute_name() == "text" && row.value == "120"),
            "{folder} speed"
        );
        assert_eq!(
            dashboard.owns_boost(),
            matches!(folder, "dual" | "v1" | "xun"),
            "{folder}"
        );
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn race_roster_binds_one_rank_and_name_per_seat_without_story_actions() -> Result<(), String> {
    use openkart_race_hud::document::row_attr;
    let dir = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open(std::path::Path::new(&dir))?;
    let pack = client.resource_version()?.to_owned();
    // Replays still get the position badge without the live list. The
    // roster uses the same name and digit nodes for both race disciplines.
    for (items, roster, opponents) in [
        (false, false, 0),
        (false, false, 1),
        (false, true, 3),
        (true, true, 7),
    ] {
        let doc = vehicle_document(
            &[],
            &mut client,
            &pack,
            true,
            Some("gui_/tachometer/dual/tacho.bml"),
            opponents,
            None,
            VehicleHudArt::default()
                .with_item_mode(items)
                .with_race_roster(roster),
            &[],
        )?;
        assert_eq!(doc.has_rank_rows, roster);
        assert_eq!(doc.overlay_nodes.rank_number.is_some(), opponents > 0);
        let names: Vec<_> = doc.source["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|node| row_attr(node, "name"))
            .collect();
        for prefix in ["openkartRiderRow", "openkartRiderRank", "openkartRiderName"] {
            let count = if roster { opponents + 1 } else { 0 };
            assert_eq!(
                names.iter().filter(|n| n.starts_with(prefix)).count(),
                count
            );
            for i in 0..count {
                assert!(names.contains(&format!("{prefix}{i}").as_str()));
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires local rank templates and fonts"]
fn pack_rank_labels_use_the_authored_face_and_outline() -> Result<(), String> {
    for (version, modern, face) in [(1243, false, "outline"), (3563, true, "outline16")] {
        let path =
            std::env::var(format!("OPENKART_TEST_P{version}_DATA")).map_err(|e| e.to_string())?;
        let mut client = Client::open(std::path::Path::new(&path))?;
        let bank = load_hud_fonts(&mut client, modern, true)?;
        let (_, pixels) = bank
            .rasterize_text(face, "Racer", [255; 4], [0, 0, 0, 255])?
            .ok_or("empty roster")?;
        assert!(pixels.chunks_exact(4).any(|p| p[0] > 160 && p[3] > 0));
        assert!(pixels.chunks_exact(4).any(|p| p[0] < 64 && p[3] > 0));
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_binds_rank_only_for_a_roster_with_authored_glyph_cells() {
    let path = std::env::var("OPENKART_TEST_P2626_DATA").unwrap();
    let mut client = Client::open(std::path::Path::new(&path)).unwrap();
    for ghost_count in [0, 1, 8] {
        let roster = ghost_count != 0;
        let doc = vehicle_document(
            &[],
            &mut client,
            "p2626",
            true,
            Some("gui_/tachometer/nine/tacho.bml"),
            ghost_count,
            None,
            VehicleHudArt::default(),
            &[],
        )
        .unwrap();
        let rows = doc.source["nodes"].as_array().unwrap();
        let glyph = |id: Option<u32>| {
            id.and_then(|id| rows.iter().find(|r| r["id"] == id))
                .and_then(|row| openkart_race_hud::document::row_attr(row, "fontSize"))
        };
        assert_eq!(
            glyph(doc.overlay_nodes.rank_number),
            roster.then_some("43 52")
        );
        assert_eq!(
            glyph(doc.overlay_nodes.rank_suffix),
            roster.then_some("27 20")
        );
        if roster {
            let node_attr = openkart_race_hud::document::row_attr;
            let rider_count = rows
                .iter()
                .find(|row| node_attr(row, "name") == Some("riderCount"))
                .unwrap();
            assert_eq!(
                node_attr(rider_count, "text"),
                Some((ghost_count + 1).to_string().as_str())
            );
            assert!(rows.iter().any(|row| node_attr(row, "name")
                == Some(format!("openkartRiderName{ghost_count}").as_str())));
        }
        assert!(doc.pack_nodes.lap.is_some());
        assert!(doc.pack_nodes.total_lap.is_some());
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_retains_minimap_decorations_and_localizes_tab_from_the_pack() {
    let path = std::env::var("OPENKART_TEST_P2626_DATA").unwrap();
    let mut client = Client::open(std::path::Path::new(&path)).unwrap();
    let mut doc = vehicle_document(
        &[],
        &mut client,
        "p2626",
        true,
        Some("gui_/tachometer/nine/tacho.bml"),
        0,
        None,
        VehicleHudArt::default(),
        &[],
    )
    .unwrap();
    doc.bind_pause_text("cn", "cn", |paths| load_bml_xml(&mut client, paths))
        .unwrap();
    let rows = doc.source["nodes"].as_array().unwrap();
    let row_attr = openkart_race_hud::document::row_attr;
    let selected = |name| {
        rows.iter()
            .find(|row| row_attr(row, "name") == Some(name))
            .unwrap()
    };
    let minimap = selected("minimap");
    assert_ne!(row_attr(minimap, "visible"), Some("false"));
    assert_eq!(row_attr(minimap, "windowSize"), Some("180 180"));
    assert_eq!(row_attr(minimap, "adjust"), Some("17 0"));
    assert_eq!(row_attr(minimap, "align"), Some("right;vcenter"));
    assert_eq!(selected("minimapTab")["meta"]["displayText"], "Tab");
    assert!(rows
        .iter()
        .any(|row| row_attr(row, "frame") == Some("ShineLine")));
}

#[test]
fn ui_fallback_rebuilds_only_missing_room_components() {
    use RoomPart::*;
    for missing in [Stage, Names, Notices, Results] {
        let mut attempts = 0;
        let remaining = with_room_fallback(true, |disabled, failed| {
            attempts += 1;
            if !disabled.contains(&missing) {
                *failed = Some(missing);
                return Err("missing template".into());
            }
            Ok(disabled.clone())
        });
        assert_eq!(remaining, Ok(BTreeSet::from([missing])));
        assert_eq!(attempts, 2);
    }
    let missing_gauge = json!({"nodes": []});
    let result = with_room_fallback(true, |disabled, failed| {
        if !disabled.contains(&TeamBoost) {
            team_boost::Bindings::bind(&missing_gauge, &[])
                .inspect_err(|_| *failed = Some(TeamBoost))?;
        }
        Ok(disabled.clone())
    });
    assert_eq!(result, Ok(BTreeSet::from([TeamBoost])));
    assert_eq!(
        with_room_fallback(true, |disabled, _| Ok(disabled.len())),
        Ok(0)
    );
    assert!(with_room_fallback::<()>(true, |_, _| Err("base HUD".into())).is_err());
}

#[test]
#[ignore = "requires the original P3563 Data directory"]
fn ui_fallback_missing_result_node_preserves_native_notices() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("Missing P3563 Data")?;
    let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    let pack = client.resource_version()?;
    let mode = crate::RaceMode::SpeedSolo;
    let fonts = load_hud_fonts(&mut client, true, true)?;
    let mut attempts = 0;
    with_room_fallback(client.is_p3563(), |disabled, failed| {
        attempts += 1;
        let results_enabled = !disabled.contains(&RoomPart::Results);
        let mut windows = Vec::new();
        if results_enabled {
            windows.push(results::window(&mut client, mode, 2)?);
        }
        windows.extend(room_notice::windows(&mut client)?);
        let mut doc = vehicle_document(
            &windows,
            &mut client,
            pack,
            true,
            Some("gui_/tachometer/dual/tacho.bml"),
            1,
            None,
            VehicleHudArt::default()
                .with_race_roster(true)
                .with_room_stage(room_hud_stage(mode)),
            &[],
        )?;
        if results_enabled {
            doc.source["nodes"].as_array_mut().unwrap().retain(|node| {
                openkart_race_hud::document::row_attr(node, "name") != Some("final.list")
            });
            results::Bindings::bind(&mut client, &mut doc, mode, &[]).inspect_err(|err| {
                assert!(err.contains("final.list"), "{err}");
                *failed = Some(RoomPart::Results);
            })?;
        }
        room_notice::Bindings::bind(&mut doc, &fonts)?;
        assert!(doc.has_rank_rows);
        Ok(())
    })?;
    assert_eq!(attempts, 2);
    Ok(())
}

#[test]
#[ignore = "requires the original P3563 Data directory"]
fn ui_fallback_without_mq_game_final_keeps_live_team_cards_and_crossing() -> Result<(), String> {
    use crate::desktop::room::Results;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("Missing P3563 Data")?;
    let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    let pack = client.resource_version()?;
    let mode = crate::RaceMode::SpeedTeam;
    let tacho = Some("gui_/tachometer/dual/tacho.bml");
    let mut windows = vec![podium_names::window(&mut client, 2)?];
    windows.extend(room_notice::windows(&mut client)?);
    let mut doc = vehicle_document(
        &windows,
        &mut client,
        pack,
        true,
        tacho,
        1,
        None,
        VehicleHudArt::modern(tacho, "", "")
            .with_room_stage(room_hud_stage(mode))
            .with_race_roster(true),
        &[],
    )?;
    let fonts = load_hud_fonts(&mut client, true, true)?;
    let names = podium_names::Bindings::bind(&mut doc, &fonts, 0, "A", &["B".into()])?;
    room_notice::Bindings::bind(&mut doc, &fonts)?;
    assert!(doc.lap_action_nodes.contains_key("winner"));
    let mut room = Results::default();
    room.bind_presentation(false, true, client.is_p3563());
    room.first_crossing = Some(true);
    assert_eq!((room.live_names, room.crossing_cue()), (true, Some(true)));
    let mut live = [None; 8];
    if room.live_names {
        live[1] = Some([0.5, 0.5]);
    }
    let mut patches = HashMap::new();
    names.patch(
        &room,
        &live,
        &[2; 8],
        &DisplayLayout::from_metrics([1024, 768], 1., [1024., 768.], true),
        &mut patches,
    );
    assert!(patches
        .iter()
        .any(|((_, key), value)| *key == "displayText" && value == "B"));
    assert!(patches
        .iter()
        .any(|((_, key), value)| *key == "hudTint" && value == "255 84 160 255"));
    Ok(())
}

#[test]
fn ui_fallback_document_errors_only_disable_the_failing_group() {
    use RoomPart::*;
    let groups = [(Names, 2), (Results, 3), (Notices, 6), (TeamBoost, 7)];
    for (part, boundary) in groups {
        let disabled = with_room_fallback(true, |disabled, failed| {
            if !disabled.contains(&part) {
                *failed = room_document_failure(1, &groups, true, |end, _| end < boundary);
                return Err("missing nested template".into());
            }
            Ok(disabled.clone())
        });
        assert_eq!(disabled, Ok(BTreeSet::from([part])));
    }
    assert_eq!(
        room_document_failure(1, &groups, true, |_, stage| !stage),
        Some(Stage)
    );
    assert_eq!(room_document_failure(1, &groups, true, |_, _| false), None);
    assert_eq!(room_document_failure(1, &groups, false, |_, _| false), None);
}
