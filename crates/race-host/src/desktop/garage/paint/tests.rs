use super::*;

#[test]
fn controls_cover_all_pointer_states() {
    assert_eq!(
        [
            button_state(false, false, false),
            button_state(false, true, false),
            button_state(false, true, true),
            button_state(true, true, true)
        ],
        [0, 1, 2, 3]
    );
}

#[test]
#[ignore = "requires a local Data pack and graphics adapter"]
fn garage_pack() -> Result<(), String> {
    let dir = PathBuf::from(std::env::var_os("OPENKART_GARAGE_DATA").unwrap());
    let (mut pack, catalog) = RacePack::discover(&dir, crate::Region::Auto, &mut |_| {})?;
    let kart = std::env::var("OPENKART_GARAGE_KART").ok();
    let mut menu = Menu::new(&mut pack, &catalog, kart.as_deref(), Some("village_I01"))?;
    let stage = &menu.pages[0].stage;
    eprintln!(
        "{} {:?} {:?} {:?} arrows={:?}",
        stage.dialect,
        stage.size,
        stage.anchor,
        stage.preview,
        stage
            .arrows
            .each_ref()
            .map(|a| a.iter().filter(|s| s.is_some()).count())
    );
    assert!(stage.preview.is_some());
    assert!(stage.arrows.iter().flatten().all(Option::is_some));
    let mut paint = Paint::default();
    for page in &menu.pages {
        for [w, h] in [[640, 480], [1120, 720], [5120, 2880], [2880, 5120]] {
            let physical = PhysicalSize::new(w, h);
            let size = buffer_size(physical);
            paint.buttons.clear();
            for (key, rect) in Layout::new(&page.stage).buttons() {
                let (x, y, bw, bh) = viewport_rect_for_logical_bounds(size, page.stage.size, rect);
                paint.buttons.push(([x, y, bw, bh], key));
            }
            for &([x, y, bw, bh], key) in &paint.buttons {
                let center = [
                    (x + bw / 2.) * w as f64 / size[0] as f64,
                    (y + bh / 2.) * h as f64 / size[1] as f64,
                ];
                assert_eq!(paint.hit(physical, center), Some(key));
            }
            assert_eq!(paint.hit(physical, [0., 0.]), None);
        }
    }
    let rider = "bazzi";
    let equipment: crate::RaceEquipmentSelection = std::env::var("OPENKART_GARAGE_EQUIPMENT")
        .map(|s| serde_json::from_str(&s).unwrap())
        .unwrap_or_default();
    menu.set_preview(rider.into(), equipment.clone(), None);
    let (kart, track) = menu.selection();
    let size = [1120, 720];
    let mut gpu =
        pollster::block_on(BevyRenderer::offscreen(size, true)).map_err(|e| e.to_string())?;
    paint.preview.update(&mut gpu, &menu)?;
    if let Some(crate::EquipmentItem::Id(id)) = &equipment.color_id {
        assert_eq!(paint.preview.rendered[0], Some(*id));
    }
    let image = paint.preview.image.as_ref().ok_or("preview missing")?;
    assert!(image.2.chunks_exact(4).any(|p| p[3] != 0));
    let selected_color = match equipment.color_id {
        Some(crate::EquipmentItem::Id(id)) => Some(
            catalog
                .palette_color(u32::from(id))
                .ok_or("missing palette")?,
        ),
        _ => None,
    };
    let race = Race::load_from_pack(
        pack.with_records(crate::Records::Disabled),
        track,
        kart,
        rider,
        crate::RaceOptions::new(1),
        Some(equipment),
        None,
        &mut |_| {},
    )?;
    eprintln!("race={:?}", race.ids);
    assert_eq!(race.ids, [track, kart, rider]);
    let visuals = race.legacy()?.visuals.as_ref().ok_or("missing visuals")?;
    assert_eq!(
        visuals.kart_paint,
        selected_color.or_else(|| catalog.actor_paint(AssetKind::Kart, kart))
    );
    assert_eq!(
        visuals.character_paint,
        selected_color.or_else(|| catalog.actor_paint(AssetKind::Character, rider))
    );
    if std::env::var_os("OPENKART_GARAGE_TIMING").is_none() {
        return Ok(());
    }
    let mut app = Desktop::new(
        Some(race),
        DesktopOptions::new(size[0], size[1]),
        None,
        None,
    )?;
    app.send_display(RaceDisplayEvent::BeginEntry {
        previous_owns_simulation: false,
    });
    let client = app.race.as_mut().unwrap().scene_client()?;
    app.mount_candidate(gpu, client)?;
    app.world.as_mut().unwrap().legacy()?.offscreen = true;
    app.send_display(RaceDisplayEvent::ResourcesReady { attempt: 1 });
    let mut worst = Duration::ZERO;
    for i in 0..361 {
        let now = Instant::now();
        app.pacing = FramePacing::new(now - Duration::from_millis(16));
        app.draw_candidate(|| now)?;
        let elapsed = now.elapsed();
        if i == 0 {
            eprintln!("race first={elapsed:?}");
        } else {
            worst = worst.max(elapsed);
        }
    }
    eprintln!("worst={worst:?} ticks={}", app.ticks);
    assert!(app.ticks > 0);
    Ok(())
}

#[test]
#[ignore = "requires a local Data pack and graphics adapter"]
fn independent_rider_color_invalidates_preview() -> Result<(), String> {
    let dir = PathBuf::from(std::env::var_os("OPENKART_GARAGE_DATA").unwrap());
    let (mut pack, catalog) = RacePack::discover(&dir, crate::Region::Auto, &mut |_| {})?;
    let mut menu = Menu::new(&mut pack, &catalog, None, Some("village_I01"))?;
    let equipment = crate::RaceEquipmentSelection {
        color_id: Some(crate::EquipmentItem::Id(1)),
        ..Default::default()
    };
    let shared = catalog.palette_color(1).ok_or("missing shared paint")?;
    let rider_id = 2;
    let rider = catalog
        .palette_color(rider_id)
        .ok_or("missing rider paint")?;
    assert_ne!(rider, shared);
    let (kart, track) = menu.selection();
    let mut race = Race::load_from_pack(
        pack.with_records(crate::Records::Disabled),
        track,
        kart,
        "bazzi",
        crate::RaceOptions::new(1),
        Some(equipment.clone()),
        None,
        &mut |_| {},
    )?;
    race.set_rider_paint(rider)?;
    race.set_rider_color_id(rider_id)?;
    let visuals = race.legacy()?.visuals.as_ref().ok_or("missing visuals")?;
    assert_eq!(visuals.kart_paint, Some(shared));
    assert_eq!(visuals.character_paint, Some(rider));

    let mut gpu =
        pollster::block_on(BevyRenderer::offscreen([640, 480], true)).map_err(|e| e.to_string())?;
    let mut preview = preview::Preview::default();
    menu.set_preview("bazzi".into(), equipment.clone(), None);
    preview.update(&mut gpu, &menu)?;
    let before = preview.image.as_ref().unwrap().2.clone();
    menu.set_preview("bazzi".into(), equipment.clone(), Some(rider_id));
    preview.update(&mut gpu, &menu)?;
    assert!(
        before != preview.image.as_ref().unwrap().2,
        "rider-only edit left preview unchanged"
    );
    assert_eq!(
        catalog.palette_color(u32::from(preview.rendered[0].unwrap())),
        visuals.kart_paint
    );
    assert_eq!(preview.rider_paint, visuals.character_paint);
    menu.set_preview("bazzi".into(), equipment, None);
    preview.update(&mut gpu, &menu)?;
    assert!(before == preview.image.as_ref().unwrap().2);
    Ok(())
}
