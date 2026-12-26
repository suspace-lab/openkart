pub struct GridOpponent<'a> {
    pub animation: (
        &'a crate::race_vehicle::KartAnimationPlan,
        &'a [resources::ResourceAsset],
    ),
    pub linked: Option<DriverLinkedCharacter<'a>>,
    pub kart: &'a resources::ResourceAsset,
    pub character: &'a resources::ResourceAsset,
    pub clips: &'a [resources::ResourceAsset],
    pub motions: &'a [[i32; 5]],
    pub textures: [u32; 4],
    pub options: &'a DriverActorOptions,
    pub pets: Option<DriverPets<'a>>,
    pub flying: Option<[DriverPetModel<'a>; 2]>,
    pub decorations: &'a [DriverDecoration],
}

pub struct EquippedPeer {
    pub actor: u32,
    /// Placement node in this actor's own skeleton.
    pub root: u32,
    /// Retained by the host to broadcast countdown commands to this rider.
    pub ground: Option<resources::ResourcePetAnimation>,
}

struct MountedDriver {
    assembly: DriverAssembly,
    effects: Option<(usize, usize, u32)>,
    decoration_sources: Vec<[u32; 5]>,
}

struct DriverAssembly {
    handles: Vec<u32>,
    skeleton: Vec<f64>,
    config: serde_json::Value,
    nodes: std::collections::BTreeMap<u16, u32>,
    root: u32,
}

fn assemble_driver(
    kart: &resources::ResourceAsset,
    character: &resources::ResourceAsset,
    clips: &[&resources::ResourceAsset],
    motions: &[[i32; 5]],
    textures: [u32; 4],
    options: &DriverActorOptions,
    animation: Option<(
        &crate::race_vehicle::KartAnimationPlan,
        &[resources::ResourceAsset],
    )>,
    pets: Option<&DriverPets<'_>>,
    flying: Option<&[DriverPetModel<'_>; 2]>,
    linked: Option<&DriverLinkedCharacter<'_>>,
) -> Result<DriverAssembly, RuntimeError> {
    if clips.is_empty() {
        return Err(RuntimeError::message(
            "Driver actor requires at least one animation clip",
        ));
    }
    let (mut skeleton, mut config, root) = actor_native_topology::driver_topology(
        &kart.graph,
        &character.graph,
        textures,
        options,
        clips.len(),
        motions,
        linked.map(|linked| actor_native_topology::LinkedCharacterTopology {
            graph: &linked.model.graph,
            body_texture: linked.body_texture,
            face_texture: linked.face_texture,
            face_textures: linked.face_textures,
            clip_count: linked.clips.len(),
            motions: linked.motions,
            always: linked.always,
        }),
    )
    .map_err(|err| RuntimeError::message(&err))?;
    let mut handles = Vec::with_capacity(2 + clips.len());
    handles.push(kart.handle());
    handles.push(character.handle());
    handles.extend(clips.iter().map(|clip| clip.handle()));
    if let Some(linked) = linked {
        handles.push(linked.model.handle());
        handles.extend(linked.clips.iter().map(|clip| clip.handle()));
    }
    let nodes: std::collections::BTreeMap<u16, u32> = config["models"][0]["nodes"]
        .as_array()
        .expect("Driver topology includes kart nodes")
        .iter()
        .map(|row| {
            (
                row[0].as_u64().unwrap() as u16,
                row[1].as_u64().unwrap() as u32,
            )
        })
        .collect();
    if let Some((plan, clips)) = animation {
        let slots: Vec<_> = clips
            .iter()
            .map(|clip| {
                let slot = handles.len() as i32;
                handles.push(clip.handle());
                slot
            })
            .collect();
        config["models"][0]["animation"] = plan.actor_config(&slots, |id| nodes.get(&id).copied());
    }
    if let Some(pets) = pets {
        let rider_graph = linked
            .filter(|link| link.always)
            .map_or(&character.graph, |link| &link.model.graph);
        actor_native_topology::append_driver_pets(
            &mut skeleton,
            &mut config,
            rider_graph,
            pets,
            &mut handles,
        )
        .map_err(|err| RuntimeError::message(&err))?;
    }
    if let Some([first, second]) = flying {
        let rider_model = actor_native_topology::pet_rider_model(&config);
        let driver = config["models"][rider_model]["outlineRoot"]
            .as_u64()
            .ok_or_else(|| RuntimeError::message("Missing flying pet driver"))?
            as u32;
        let mut append = |part| {
            actor_native_topology::append_pet_model(&mut skeleton, driver, part, &mut handles)
                .map_err(|err| RuntimeError::message(&err))
        };
        let mut start = append(first)?;
        let follower = append(second)?;
        start["flyingFollower"] = true.into();
        start["secondRoot"] = follower["outlineRoot"].clone();
        config["models"]
            .as_array_mut()
            .expect("Driver models")
            .extend([start, follower]);
    }
    Ok(DriverAssembly {
        handles,
        skeleton,
        config,
        nodes,
        root,
    })
}

#[cfg(feature = "test-fixtures")]
pub fn driver_assembly_snapshot(
    kart: &resources::ResourceAsset,
    character: &resources::ResourceAsset,
    clips: &[&resources::ResourceAsset],
    motions: &[[i32; 5]],
    options: &DriverActorOptions,
    pets: Option<&DriverPets<'_>>,
    flying: Option<&[DriverPetModel<'_>; 2]>,
) -> Result<serde_json::Value, RuntimeError> {
    let assembly = assemble_driver(
        kart,
        character,
        clips,
        motions,
        [1, 2, 3, 4],
        options,
        None,
        pets,
        flying,
        None,
    )?;
    Ok(assembly.config)
}

/// Runs local driver assembly on the CPU and returns the resulting actor configuration,
/// including kart animation, linked rider transitions and the rider mount visibility.
#[cfg(feature = "test-fixtures")]
pub fn driver_vehicle_snapshot(
    kart: &resources::ResourceAsset,
    character: &resources::ResourceAsset,
    clips: &[&resources::ResourceAsset],
    motions: &[[i32; 5]],
    options: &DriverActorOptions,
    animation: (
        &crate::race_vehicle::KartAnimationPlan,
        &[resources::ResourceAsset],
    ),
    linked: Option<&DriverLinkedCharacter<'_>>,
) -> Result<serde_json::Value, RuntimeError> {
    let assembly = assemble_driver(
        kart,
        character,
        clips,
        motions,
        [1, 2, 3, 4],
        options,
        Some(animation),
        None,
        None,
        linked,
    )?;
    let rider = assembly.config["models"][1]["nodes"][0][1]
        .as_u64()
        .ok_or_else(|| RuntimeError::message("Rider root omitted from assembly"))?
        as usize;
    let mount = assembly.skeleton[1 + rider * 19] as usize;
    let mut config = assembly.config;
    config["riderMountVisible"] = (assembly.skeleton[2 + mount * 19] != 0.).into();
    Ok(config)
}

impl BevyGpuReplacement {
    pub async fn offscreen(size: [u32; 2], shared: bool) -> Result<Self, RuntimeError> {
        Ok(Self {
            gpu: gpu_device::create_desktop(None, size, shared, true).await?,
        })
    }

    /// Creates a replacement device for the supplied owned window, typically an
    /// `Arc<winit::window::Window>`. Call after retiring the lost device.
    pub async fn create_desktop(
        window: impl Into<wgpu::SurfaceTarget<'static>>,
        size: [u32; 2],
    ) -> Result<Self, RuntimeError> {
        Self::create_desktop_with_preview(window, size, false).await
    }

    /// Prefer an export-capable adapter only for an explicit preview subscription.
    pub async fn create_desktop_with_preview(
        window: impl Into<wgpu::SurfaceTarget<'static>>,
        size: [u32; 2],
        preview: bool,
    ) -> Result<Self, RuntimeError> {
        Self::create_desktop_with_options(window, size, preview, true).await
    }

    /// Disabling vsync requests Immediate, then Mailbox, then FIFO.
    pub async fn create_desktop_with_options(
        window: impl Into<wgpu::SurfaceTarget<'static>>,
        size: [u32; 2],
        preview: bool,
        vsync: bool,
    ) -> Result<Self, RuntimeError> {
        Ok(Self {
            gpu: gpu_device::create_desktop(Some(window.into()), size, preview, vsync).await?,
        })
    }
}

impl BevyRenderer {
    /// Upload the same 128-pixel coating window used by the original material.
    /// The existing resident clock owns scrolling atlases and the view owns its lease.
    pub fn map_driver_coating(
        &mut self,
        view: u32,
        index: u8,
        size: [u32; 2],
        rgba: &[u8],
        attachments: [String; 8],
    ) -> Result<DriverCoating, RuntimeError> {
        let [width, height] = size;
        if !matches!(width, 128 | 256)
            || height != 128
            || rgba.len() != (width * height * 4) as usize
        {
            return Err(RuntimeError::message("unsupported coating texture size"));
        }
        let mut window = Vec::with_capacity(128 * 128 * 4);
        for row in rgba.chunks_exact(width as usize * 4) {
            window.extend_from_slice(&row[..128 * 4]);
        }
        let layout = [
            0,
            128,
            128,
            1,
            1000,
            1000,
            1003,
            1006,
            1,
            0,
            128,
            128,
            window.len() as u32,
        ];
        let environment = self.map_texture(view, &layout, &window)?;
        let (clock, atlas_lease) = if width == 256 {
            let mut world = self.main_world()?;
            let clock = process_fx::create(&mut world, "coating-clock", &[], "")?;
            let register: Result<_, RuntimeError> = (|| {
                let manager = process_fx::command(&mut world, clock, 11, &[], "")?[0];
                let mut values = vec![f64::from(index), width.into(), height.into(), manager];
                values.extend(rgba.iter().copied().map(f64::from));
                let lease = process_fx::command(&mut world, clock, 2, &values, "")?[0] as u32;
                world_scene::get_native_model_mut(&mut world, view)
                    .ok_or_else(|| RuntimeError::message("Missing coating view"))?
                    .instance
                    .owned_effects
                    .push(clock);
                Ok((clock, lease))
            })();
            if register.is_err() {
                process_fx::drop_owner(&mut world, clock);
            }
            register?
        } else {
            (0, 0)
        };
        Ok(DriverCoating {
            environment,
            clock,
            atlas_lease,
            source_index: index,
            attachments,
        })
    }

    /// Share an immutable race texture with the result view. Both views
    /// keep independent animation clocks and release their own handles.
    pub fn borrow_view_texture(
        &self,
        view: u32,
        source: u32,
        slot: u32,
    ) -> Result<u32, RuntimeError> {
        world_scene::borrow_immutable_texture(&mut *self.main_world()?, view, source, slot)
    }

    /// Build a character-only HUD view from the active driver's admitted
    /// character, paint textures and clips. The HUD owns its animation clock.
    pub fn create_classic_rider_portrait(
        &mut self,
        session: u32,
        driver_view: u32,
        character: &resources::ResourceAsset,
        clips: &[&resources::ResourceAsset],
        motions: &[[i32; 5]],
        textures: [u32; 3],
        options: &DriverActorOptions,
    ) -> Result<u32, RuntimeError> {
        let view = self.create_view()?;
        let result = (|| {
            self.map_create(view, session, false)?;
            self.map_gpu_skin(view, true)?;
            self.map_specialize_shaders(view, true)?;
            let borrow = |slot| {
                world_scene::borrow_immutable_texture(
                    &mut *self.main_world()?,
                    view,
                    driver_view,
                    slot,
                )
            };
            let [toon, suit, face] = textures;
            let portrait_textures = [borrow(toon)?, borrow(suit)?, borrow(face)?];
            let mut options = options.clone();
            for [_, slot] in &mut options.face_textures {
                *slot = borrow(*slot)?;
            }
            let (skeleton, config) = actor_native_topology::hud_rider_topology(
                &character.graph,
                portrait_textures,
                &options,
                clips.len(),
                motions,
            )
            .map_err(RuntimeError::from)?;
            let handles = std::iter::once(character.handle())
                .chain(clips.iter().map(|clip| clip.handle()))
                .collect::<Vec<_>>();
            self.map_raw_actor(view, &handles, &skeleton, &config.to_string())?;
            self.map_hud_portrait(view)?;
            Ok(view)
        })();
        if result.is_err() {
            let _ = self.remove_view(view);
        }
        result
    }

    pub fn prepare_classic_rider_portrait(
        &mut self,
        view: u32,
        driver_view: u32,
        actor: u32,
        time: f64,
        aa: bool,
    ) -> Result<(), RuntimeError> {
        use openkart_race_hud::rider_portrait;
        let input = {
            let world = self.main_world()?;
            let driver = world_scene::actor(&world, driver_view, actor as usize)?;
            rider_portrait::motion(Some(
                driver.input[..12].try_into().expect("driver motion words"),
            ))
        };
        self.map_hud_prepare(view, time, &rider_portrait::camera(), &input, aa)
    }
    pub async fn offscreen(size: [u32; 2], shared: bool) -> Result<Self, RuntimeError> {
        Self::initialize(BevyGpuReplacement::offscreen(size, shared)).await
    }

    /// Adopts the shared Bevy App and renders to a native surface. The caller
    /// owns the event loop and drives resize, frame and device recovery calls.
    /// Initialize and drive the runtime on the same thread.
    pub async fn create_desktop(
        window: impl Into<wgpu::SurfaceTarget<'static>>,
        size: [u32; 2],
    ) -> Result<Self, RuntimeError> {
        Self::create_desktop_with_preview(window, size, false).await
    }

    /// Prefer an export-capable adapter only for an explicit preview subscription.
    pub async fn create_desktop_with_preview(
        window: impl Into<wgpu::SurfaceTarget<'static>>,
        size: [u32; 2],
        preview: bool,
    ) -> Result<Self, RuntimeError> {
        Self::create_desktop_with_options(window, size, preview, true).await
    }

    /// Disabling vsync requests Immediate, then Mailbox, then FIFO.
    pub async fn create_desktop_with_options(
        window: impl Into<wgpu::SurfaceTarget<'static>>,
        size: [u32; 2],
        preview: bool,
        vsync: bool,
    ) -> Result<Self, RuntimeError> {
        Self::initialize(BevyGpuReplacement::create_desktop_with_options(
            window, size, preview, vsync,
        ))
        .await
    }
    async fn initialize(
        create: impl std::future::Future<Output = Result<BevyGpuReplacement, RuntimeError>>,
    ) -> Result<Self, RuntimeError> {
        if APP_STARTED.swap(true, Ordering::Relaxed) {
            return Err(RuntimeError::message(
                "Bevy App requires a fresh process after disposal",
            ));
        }
        let replacement = create.await;
        let replacement = match replacement {
            Ok(replacement) => replacement,
            Err(error) => {
                APP_STARTED.store(false, Ordering::Relaxed);
                return Err(error);
            }
        };
        Self::from_gpu(replacement.gpu).await
    }

    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    pub(crate) fn poll_preview(&self) -> Result<(), String> {
        let app = self
            .app
            .as_ref()
            .ok_or("renderer disposed")?
            .app_mut()
            .map_err(|e| e.to_string())?;
        let device = app.sub_app(RenderApp).world().resource::<RenderDevice>();
        device
            .wgpu_device()
            .poll(wgpu::PollType::Poll)
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    /// Current native swapchain surface extent in physical pixels.
    pub fn surface_size(&self) -> [u32; 2] {
        [self.config.width, self.config.height]
    }

    /// Compile and register a kart + rider actor in the shared world scene,
    /// converting Z-up authored coordinates to Y-up world space and binding
    /// real wheel suspension/steering and character animation clips.
    pub fn map_driver_actor(
        &mut self,
        view: u32,
        kart: &resources::ResourceAsset,
        character: &resources::ResourceAsset,
        clips: &[&resources::ResourceAsset],
        motions: &[[i32; 5]],
        textures: [u32; 4],
        options: &DriverActorOptions,
    ) -> Result<u32, RuntimeError> {
        self.map_race_driver_actor(
            view, kart, character, clips, motions, textures, options, None,
        )
        .map(|(actor, _)| actor)
    }

    /// Register the desktop driver and return the authored kart object to
    /// resident actor node mapping consumed by the shared vehicle plan.
    pub fn map_race_driver_actor(
        &mut self,
        view: u32,
        kart: &resources::ResourceAsset,
        character: &resources::ResourceAsset,
        clips: &[&resources::ResourceAsset],
        motions: &[[i32; 5]],
        textures: [u32; 4],
        options: &DriverActorOptions,
        animation: Option<(
            &crate::race_vehicle::KartAnimationPlan,
            &[resources::ResourceAsset],
        )>,
    ) -> Result<(u32, std::collections::BTreeMap<u16, u32>), RuntimeError> {
        self.map_race_driver_actor_mounts(
            view, kart, character, clips, motions, textures, options, animation,
        )
        .map(|(actor, nodes, _)| (actor, nodes))
    }

    /// Also returns the model placement node outside the authored ReKart
    /// hierarchy. The vehicle-level effects use that same root as Web.
    pub fn map_race_driver_actor_mounts(
        &mut self,
        view: u32,
        kart: &resources::ResourceAsset,
        character: &resources::ResourceAsset,
        clips: &[&resources::ResourceAsset],
        motions: &[[i32; 5]],
        textures: [u32; 4],
        options: &DriverActorOptions,
        animation: Option<(
            &crate::race_vehicle::KartAnimationPlan,
            &[resources::ResourceAsset],
        )>,
    ) -> Result<(u32, std::collections::BTreeMap<u16, u32>, u32), RuntimeError> {
        self.map_race_driver_actor_with_pets(
            view, kart, character, clips, motions, textures, options, animation, None, None,
        )
    }

    pub fn map_race_driver_actor_with_pets(
        &mut self,
        view: u32,
        kart: &resources::ResourceAsset,
        character: &resources::ResourceAsset,
        clips: &[&resources::ResourceAsset],
        motions: &[[i32; 5]],
        textures: [u32; 4],
        options: &DriverActorOptions,
        animation: Option<(
            &crate::race_vehicle::KartAnimationPlan,
            &[resources::ResourceAsset],
        )>,
        pets: Option<&DriverPets<'_>>,
        flying: Option<&[DriverPetModel<'_>; 2]>,
    ) -> Result<(u32, std::collections::BTreeMap<u16, u32>, u32), RuntimeError> {
        self.map_race_driver_actor_with_pets_and_linked(
            view, kart, character, clips, motions, textures, options, animation, pets, flying, None,
        )
    }

    pub fn map_race_driver_actor_with_pets_and_linked(
        &mut self,
        view: u32,
        kart: &resources::ResourceAsset,
        character: &resources::ResourceAsset,
        clips: &[&resources::ResourceAsset],
        motions: &[[i32; 5]],
        textures: [u32; 4],
        options: &DriverActorOptions,
        animation: Option<(
            &crate::race_vehicle::KartAnimationPlan,
            &[resources::ResourceAsset],
        )>,
        pets: Option<&DriverPets<'_>>,
        flying: Option<&[DriverPetModel<'_>; 2]>,
        linked: Option<&DriverLinkedCharacter<'_>>,
    ) -> Result<(u32, std::collections::BTreeMap<u16, u32>, u32), RuntimeError> {
        self.map_equipped_race_driver(
            view,
            kart,
            character,
            clips,
            motions,
            textures,
            options,
            animation,
            pets,
            flying,
            linked,
            &[],
        )
    }

    pub fn map_equipped_race_driver(
        &mut self,
        view: u32,
        kart: &resources::ResourceAsset,
        character: &resources::ResourceAsset,
        clips: &[&resources::ResourceAsset],
        motions: &[[i32; 5]],
        textures: [u32; 4],
        options: &DriverActorOptions,
        animation: Option<(
            &crate::race_vehicle::KartAnimationPlan,
            &[resources::ResourceAsset],
        )>,
        pets: Option<&DriverPets<'_>>,
        flying: Option<&[DriverPetModel<'_>; 2]>,
        linked: Option<&DriverLinkedCharacter<'_>>,
        decorations: &[DriverDecoration],
    ) -> Result<(u32, std::collections::BTreeMap<u16, u32>, u32), RuntimeError> {
        self.map_equipped_race_grid(
            view,
            kart,
            character,
            clips,
            motions,
            textures,
            options,
            animation,
            pets,
            flying,
            linked,
            decorations,
            None,
            &[],
        )
        .map(|(actor, nodes, root, _)| (actor, nodes, root))
    }

    /// A field can share an outfit, but each rider needs its own balloon
    /// motion and socket state. Prepare every attachment before the first
    /// actor seals the view, then bind all sockets in one operation.
    pub fn map_equipped_race_grid(
        &mut self,
        view: u32,
        kart: &resources::ResourceAsset,
        character: &resources::ResourceAsset,
        clips: &[&resources::ResourceAsset],
        motions: &[[i32; 5]],
        textures: [u32; 4],
        options: &DriverActorOptions,
        animation: Option<(
            &crate::race_vehicle::KartAnimationPlan,
            &[resources::ResourceAsset],
        )>,
        pets: Option<&DriverPets<'_>>,
        flying: Option<&[DriverPetModel<'_>; 2]>,
        linked: Option<&DriverLinkedCharacter<'_>>,
        decorations: &[DriverDecoration],
        rivals: Option<(usize, &DriverActorOptions, &[DriverDecoration])>,
        custom: &[GridOpponent<'_>],
    ) -> Result<
        (
            u32,
            std::collections::BTreeMap<u16, u32>,
            u32,
            Vec<EquippedPeer>,
        ),
        RuntimeError,
    > {
        if custom.len() > 7 || rivals.is_some_and(|(count, _, _)| count > 7 || !custom.is_empty()) {
            return Err(RuntimeError::message("Too many equipped race opponents"));
        }
        let driver = self.prepare_driver(
            view,
            kart,
            character,
            clips,
            motions,
            textures,
            options,
            animation,
            pets,
            flying,
            linked,
            decorations,
        )?;
        let mut opponents = Vec::new();
        // Keep the animation handles registered until install_driver has
        // bound every independent sequence owner to its actor.
        let mut peer_animations = Vec::new();
        if let Some((count, peer_options, equipment)) = rivals {
            for _ in 0..count {
                let instantiate = |part: &mut DriverPetModel<'_>| {
                    let owner = resources::ResourcePetAnimation::fresh_instance(part.animation)?;
                    part.animation = owner.handle();
                    Ok::<_, RuntimeError>(owner)
                };
                let mut peer_pets = pets.copied();
                let ground = if let Some(pair) = &mut peer_pets {
                    peer_animations.push(instantiate(&mut pair.head)?);
                    Some(instantiate(&mut pair.ground)?)
                } else {
                    None
                };
                let mut peer_flying = flying.copied();
                if let Some(parts) = &mut peer_flying {
                    for part in parts {
                        peer_animations.push(instantiate(part)?);
                    }
                }
                let peer = self.prepare_driver(
                    view,
                    kart,
                    character,
                    clips,
                    motions,
                    textures,
                    peer_options,
                    animation,
                    peer_pets.as_ref(),
                    peer_flying.as_ref(),
                    linked,
                    equipment,
                )?;
                opponents.push((peer, ground));
            }
        }
        for row in custom {
            let clips = row.clips.iter().collect::<Vec<_>>();
            let peer = self.prepare_driver(
                view,
                row.kart,
                row.character,
                &clips,
                row.motions,
                row.textures,
                row.options,
                Some(row.animation),
                row.pets.as_ref(),
                row.flying.as_ref(),
                row.linked.as_ref(),
                row.decorations,
            )?;
            opponents.push((peer, None));
        }
        let mut rows = vec![u32::MAX];
        let (actor, nodes, root) = self.install_driver(view, driver, &mut rows)?;
        let mut actors = Vec::with_capacity(opponents.len());
        for (peer, ground) in opponents {
            let (actor, _, root) = self.install_driver(view, peer, &mut rows)?;
            actors.push(EquippedPeer {
                actor,
                root,
                ground,
            });
        }
        self.bind_driver_sockets(view, &rows)?;
        Ok((actor, nodes, root, actors))
    }

    fn prepare_driver(
        &mut self,
        view: u32,
        kart: &resources::ResourceAsset,
        character: &resources::ResourceAsset,
        clips: &[&resources::ResourceAsset],
        motions: &[[i32; 5]],
        textures: [u32; 4],
        options: &DriverActorOptions,
        animation: Option<(
            &crate::race_vehicle::KartAnimationPlan,
            &[resources::ResourceAsset],
        )>,
        pets: Option<&DriverPets<'_>>,
        flying: Option<&[DriverPetModel<'_>; 2]>,
        linked: Option<&DriverLinkedCharacter<'_>>,
        decorations: &[DriverDecoration],
    ) -> Result<MountedDriver, RuntimeError> {
        let DriverAssembly {
            handles,
            mut skeleton,
            mut config,
            nodes,
            root,
        } = assemble_driver(
            kart, character, clips, motions, textures, options, animation, pets, flying, linked,
        )?;
        let mounts = actor_native_topology::driver_decoration_mounts(
            &mut skeleton,
            &mut config,
            &kart.graph,
            &character.graph,
            options.hide_character,
            decorations,
        )
        .map_err(|err| RuntimeError::message(&err))?;
        let mut wire = None;
        if let Some(mount) = mounts.iter().find(|mount| mount.balloon.is_some()) {
            let [anchor, swing, scene] = mount.balloon.unwrap();
            let (owner, geometry, source) = self.map_driver_balloon_wire(
                view,
                mount.decoration.wire_color,
                mount
                    .decoration
                    .balloon_motion
                    .ok_or_else(|| RuntimeError::message("balloon motion missing"))?,
            )?;
            config["balloons"] = serde_json::json!([[owner, anchor, swing, geometry, scene]]);
            wire = Some((source, anchor));
        }
        let mount = |slot| mounts.iter().find(|m| m.decoration.slot == slot);
        let effects = if let Some(fired) = mount(DriverDecorationSlot::FlyingPetLaunch) {
            let alive = mount(DriverDecorationSlot::FlyingPetAlive)
                .ok_or_else(|| RuntimeError::message("Missing flying pet revival"))?;
            let scene = alive
                .decoration
                .scenes
                .first()
                .ok_or_else(|| RuntimeError::message("Missing revival scene"))?;
            let manifest: serde_json::Value =
                serde_json::from_str(&scene.asset.scene_requirements()?)
                    .map_err(|err| RuntimeError::message(&err.to_string()))?;
            let duration = manifest["duration"]
                .as_f64()
                .ok_or_else(|| RuntimeError::message("Missing revival duration"))?;
            Some((fired.node as usize, alive.node as usize, duration as u32))
        } else {
            None
        };
        let decoration_sources = self.map_driver_decoration_sources(view, mounts, wire)?;
        Ok(MountedDriver {
            assembly: DriverAssembly {
                handles,
                skeleton,
                config,
                nodes,
                root,
            },
            effects,
            decoration_sources,
        })
    }

    fn install_driver(
        &mut self,
        view: u32,
        driver: MountedDriver,
        rows: &mut Vec<u32>,
    ) -> Result<(u32, std::collections::BTreeMap<u16, u32>, u32), RuntimeError> {
        let DriverAssembly {
            handles,
            skeleton,
            config,
            nodes,
            root,
        } = driver.assembly;
        let actor = self.map_raw_actor(view, &handles, &skeleton, &config.to_string())?;
        let mut scopes = Vec::new();
        for model in config["models"].as_array().expect("Driver models") {
            if let Some(root) = model["outlineRoot"].as_u64() {
                scopes.push((root as usize, model["kind"] != "pet"));
            }
        }
        scopes.extend(
            config["kartAttachments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|n| n.as_u64().map(|n| (n as usize, true))),
        );
        world_scene::actor_mut(&mut *self.main_world()?, view, actor as usize)?
            .presentation
            .bind_driver(&scopes);
        if let Some((fired, alive, duration)) = driver.effects {
            world_scene::actor_mut(&mut *self.main_world()?, view, actor as usize)?
                .bind_flying_pet_launch(fired, alive, duration);
        }
        for [source, node, owner, slot, flags] in driver.decoration_sources {
            rows.extend([source, actor, node, owner, slot, flags]);
        }
        Ok((actor, nodes, root))
    }

    fn bind_driver_sockets(&mut self, view: u32, rows: &[u32]) -> Result<(), RuntimeError> {
        if rows.len() > 1 {
            world_scene::attached_owner::socket_attachments(&mut *self.main_world()?, view, rows)?;
        }
        Ok(())
    }

    pub fn start_race_decorations(&mut self, view: u32, retry: bool) -> Result<(), RuntimeError> {
        world_scene::attached_owner::start_race_decorations(&mut *self.main_world()?, view, retry)
    }

    fn map_driver_balloon_wire(
        &mut self,
        view: u32,
        argb: u32,
        motion: [f64; 6],
    ) -> Result<(u32, u32, u32), RuntimeError> {
        let mut world = self.main_world()?;
        let (geometry, source) =
            race_vehicle::register_effect_draws(&mut world, view, |model, source| {
                let geometry = world_scene::reserve_balloon_geometry(model)?;
                let mut material = [0.; 32];
                material[..26].copy_from_slice(&[
                    -1., 0., 4., 1., 0., 7., 0., 1., 1., 1., 0., 0., 0., 1., 0., 0., 0., 1., 1.,
                    0., 0., 5., 6., 4., 1., 2.,
                ]);
                for (column, shift) in (10..13).zip([16, 8, 0]) {
                    material[column] = f64::from((argb >> shift) & 255) / 255.;
                }
                let material = world_scene::material(model, &material)?;
                world_scene::draw(
                    model,
                    &[
                        source.into(),
                        0.,
                        geometry.into(),
                        material.into(),
                        0.,
                        162.,
                        0.,
                        0.,
                        0.,
                    ],
                )?;
                Ok((geometry, source))
            })?;
        let owner = process_fx::create(&mut world, "balloon", &motion, "")?;
        world_scene::get_native_model_mut(&mut world, view)
            .unwrap()
            .instance
            .owned_effects
            .push(owner);
        Ok((owner, geometry, source))
    }

    pub fn update_flying_pet(
        &mut self,
        view: u32,
        clock: openkart_resources::parameters::RacePetClock,
        time: u32,
    ) -> Result<(), RuntimeError> {
        self.update_flying_pet_with_hits(view, clock, time, &[])
    }

    pub fn update_flying_pet_with_hits(
        &mut self,
        view: u32,
        clock: openkart_resources::parameters::RacePetClock,
        time: u32,
        hits: &[u64],
    ) -> Result<(), RuntimeError> {
        self.update_driver_flying_pet(view, 0, clock, time, hits)
    }

    pub fn update_driver_flying_pet(
        &mut self,
        view: u32,
        actor: u32,
        clock: openkart_resources::parameters::RacePetClock,
        time: u32,
        hits: &[u64],
    ) -> Result<(), RuntimeError> {
        world_scene::actor_mut(&mut *self.main_world()?, view, actor as usize)?
            .update_flying_pet(clock, time, hits);
        Ok(())
    }

    /// Record impacts and releases even when there is no presentation frame.
    pub fn observe_flying_pet_hits(
        &mut self,
        view: u32,
        generation: u32,
        effective_ms: f64,
        hits: &[u64],
    ) -> Result<(), RuntimeError> {
        self.observe_driver_flying_hits(view, 0, generation, effective_ms, hits)
    }

    pub fn observe_driver_flying_hits(
        &mut self,
        view: u32,
        actor: u32,
        generation: u32,
        effective_ms: f64,
        hits: &[u64],
    ) -> Result<(), RuntimeError> {
        let time = (effective_ms - crate::race_lifecycle::INITIAL_EFFECTIVE_TIME_MS) as u32;
        world_scene::actor_mut(&mut *self.main_world()?, view, actor as usize)?
            .observe_flying_hits(generation, time, hits);
        Ok(())
    }

    pub fn update_opening_particles(
        &mut self,
        view: u32,
        generation: u32,
        time: u32,
        shrinking: bool,
    ) -> Result<(), RuntimeError> {
        let world = self.main_world()?;
        let model = world_scene::model(&world, view)?;
        world_scene::attached_owner::update_opening(&model.instance, generation, time, shrinking)
    }

    fn map_driver_decoration_sources(
        &mut self,
        view: u32,
        mounts: Vec<actor_native_topology::DecorationMount<'_>>,
        wire: Option<(u32, u32)>,
    ) -> Result<Vec<[u32; 5]>, RuntimeError> {
        if mounts.is_empty() {
            return Ok(Vec::new());
        }
        let mut world = self.main_world()?;
        let session = world_scene::get_model(&world, view)
            .ok_or_else(|| RuntimeError::message("stale decoration view"))?
            .session;
        let mut rows = Vec::new();
        if let Some((source, anchor)) = wire {
            rows.push([source, anchor, 0, 0, 0]);
        }
        let mut owners = Vec::new();
        let parent = [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.,
        ];
        let result = (|| {
            for actor_native_topology::DecorationMount {
                node, decoration, ..
            } in mounts
            {
                let head_band = decoration.slot == DriverDecorationSlot::HeadBand;
                let mut bindings = Vec::new();
                let mut durations = Vec::new();
                for scene in &decoration.scenes {
                    let source = world_scene::get_model(&world, view)
                        .unwrap()
                        .instance
                        .sources
                        .len();
                    let handle = world_scene::raw_source(
                        &mut world,
                        view,
                        &scene.asset,
                        &parent,
                        &scene.textures,
                    )?;
                    let count = world_scene::get_model(&world, view)
                        .unwrap()
                        .instance
                        .sources[source]
                        .parents
                        .len();
                    bindings.push((source as u32, [session, handle, count as u32]));
                    if decoration.slot == DriverDecorationSlot::Aura {
                        let manifest: serde_json::Value =
                            serde_json::from_str(&scene.asset.scene_requirements()?)
                                .map_err(|error| RuntimeError::message(&error.to_string()))?;
                        durations.push(manifest["equippedAuraDuration"].as_f64().ok_or_else(
                            || RuntimeError::message("missing authored aura duration"),
                        )?);
                    }
                }
                if decoration.slot == DriverDecorationSlot::OpeningParticle {
                    let owner = process_fx::create(&mut world, "particle-modification", &[1.], "")?;
                    owners.push(owner);
                    for (source, _) in bindings {
                        rows.push([source, node, owner, 0, 2]);
                    }
                    continue;
                }
                let owner = if head_band || !durations.is_empty() {
                    let args = if head_band {
                        [2., 0., 0., 4., 0.]
                    } else {
                        [
                            1.,
                            durations[0],
                            durations.get(2).copied().unwrap_or(0.),
                            durations.len() as f64,
                            durations[1],
                        ]
                    };
                    let owner = process_fx::create(&mut world, "decoration", &args, "")?;
                    owners.push(owner);
                    let scenes: Vec<_> = bindings.iter().map(|(_, scene)| scene).collect();
                    process_fx::command(
                        &mut world,
                        owner,
                        5,
                        &[],
                        &serde_json::json!(scenes).to_string(),
                    )?;
                    process_fx::command(&mut world, owner, 2, &[0.], "")?;
                    owner
                } else {
                    0
                };
                for (slot, (source, _)) in bindings.into_iter().enumerate() {
                    rows.push([source, node, owner, slot as u32, u32::from(head_band)]);
                }
            }
            Ok(rows)
        })();
        if result.is_ok() {
            world_scene::get_native_model_mut(&mut world, view)
                .unwrap()
                .instance
                .owned_effects
                .extend(owners);
        } else {
            for id in owners {
                process_fx::drop_owner(&mut world, id);
            }
        }
        result
    }

    /// Compile and register a translucent ghost kart + rider actor in the
    /// shared world scene. It reuses the authored driver topology, wheels and
    /// animation clips, with every drawable node marked `ghost` so the real
    /// material ghost blend path renders the translucent appearance.
    pub fn map_ghost_driver_actor(
        &mut self,
        view: u32,
        kart: &resources::ResourceAsset,
        character: &resources::ResourceAsset,
        clips: &[&resources::ResourceAsset],
        motions: &[[i32; 5]],
        textures: [u32; 4],
        options: &DriverActorOptions,
    ) -> Result<u32, RuntimeError> {
        if clips.is_empty() {
            return Err(RuntimeError::message(
                "Ghost actor requires at least one animation clip",
            ));
        }
        let (skeleton, config, _) = actor_native_topology::driver_topology(
            &kart.graph,
            &character.graph,
            textures,
            options,
            clips.len(),
            motions,
            None,
        )
        .map_err(|err| RuntimeError::message(&err))?;
        let config = ghost_driver_config(config);
        let mut handles = Vec::with_capacity(2 + clips.len());
        handles.push(kart.handle());
        handles.push(character.handle());
        handles.extend(clips.iter().map(|clip| clip.handle()));
        self.map_raw_actor(view, &handles, &skeleton, &config.to_string())
    }

    /// Create the native replay pose owner used by ghost actors and minimap
    /// markers. `words` are the raw nine-field KSV stamp stream.
    pub fn ghost_owner_create(&mut self, words: &[f64]) -> Result<u32, RuntimeError> {
        let mut world = self.main_world()?;
        replay_runtime::create(&mut world, 2, words, "")
    }

    pub fn ghost_owner_sample(&mut self, owner: u32, time_ms: f64) -> Result<(), RuntimeError> {
        let mut world = self.main_world()?;
        replay_runtime::command(&mut world, owner, 0, &[time_ms], "native").map(|_| ())
    }

    pub fn ghost_owner_pose(&mut self, owner: u32) -> Option<([f64; 3], [[f64; 3]; 3])> {
        let world = self.main_world().ok()?;
        replay_runtime::pose(&world, owner)
    }

    pub fn ghost_owner_remove(&mut self, owner: u32) {
        if let Ok(mut world) = self.main_world() {
            let _ = replay_runtime::remove(&mut world, owner);
        }
    }

    /// Attach a native route-progress owner to a sampled ghost pose stream.
    pub fn ghost_route_owner_create(
        &mut self,
        session: u32,
        surfaces: &[String],
    ) -> Result<u32, RuntimeError> {
        let mut world = self.main_world()?;
        let config = serde_json::json!({ "surfaces": surfaces, "snowOnStart": false });
        replay_runtime::create(
            &mut world,
            12,
            &[f64::from(session), 0.],
            &config.to_string(),
        )
    }

    pub fn ghost_route_owner_seed(
        &mut self,
        route: u32,
        position: [f64; 3],
        playback: u32,
    ) -> Result<(), RuntimeError> {
        let mut world = self.main_world()?;
        replay_runtime::command(
            &mut world,
            route,
            6,
            &[position[0], position[1], position[2], f64::from(playback)],
            "",
        )
        .map(|_| ())
    }

    pub fn ghost_route_owner_sample(
        &mut self,
        route: u32,
        time_ms: f64,
    ) -> Result<[f64; 9], RuntimeError> {
        let mut world = self.main_world()?;
        let reply = replay_runtime::command(&mut world, route, 7, &[time_ms], "")?;
        let value: serde_json::Value = serde_json::from_str(&reply)
            .map_err(|_| RuntimeError::message("Native ghost route output is invalid"))?;
        value["route"]
            .as_array()
            .filter(|route| route.len() == 9)
            .and_then(|route| {
                let words = route
                    .iter()
                    .map(serde_json::Value::as_f64)
                    .collect::<Option<Vec<_>>>()?;
                words.try_into().ok()
            })
            .ok_or_else(|| RuntimeError::message("Native ghost route snapshot is incomplete"))
    }

    pub fn ghost_route_owner_remove(&mut self, owner: u32) {
        if let Ok(mut world) = self.main_world() {
            let _ = replay_runtime::remove(&mut world, owner);
        }
    }

    pub fn recording_create(&mut self, ceiling: f64) -> Result<u32, RuntimeError> {
        let mut world = self.main_world()?;
        let created = crate::recording::command(&mut world, 0, 0, &[ceiling])?;
        created
            .first()
            .copied()
            .map(|value| value as u32)
            .ok_or_else(|| RuntimeError::message("Recorder identity missing"))
    }

    pub fn recording_command(
        &mut self,
        recorder: u32,
        op: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        let mut world = self.main_world()?;
        crate::recording::command(&mut world, recorder, op, values)
    }

    pub fn recording_bind(
        &mut self,
        session: u32,
        race: u32,
        recorder: u32,
    ) -> Result<(), RuntimeError> {
        race_lifecycle::closed::bind_recording(&mut *self.main_world()?, session, race, recorder)
    }

    /// Read back a Port render target in the exact presented top-down
    /// orientation (matching `PRESENT` and `surface_region::Presenter`).
    pub fn read_presented_rgba(
        &mut self,
        target: u32,
    ) -> Result<([u32; 2], Vec<u8>), RuntimeError> {
        self.with_port(|port, device, queue| port.read_rgba(device.wgpu_device(), queue, target))
    }

    /// Save a Port render target as an RGBA PNG in the exact presented
    /// top-down orientation.
    pub fn save_presented_png(
        &mut self,
        target: u32,
        path: &std::path::Path,
    ) -> Result<(), RuntimeError> {
        let ([width, height], pixels) = self.read_presented_rgba(target)?;
        save_png(path, [width, height], &pixels).map_err(|e| RuntimeError::message(&e.to_string()))
    }
}

fn save_png(
    path: &std::path::Path,
    [width, height]: [u32; 2],
    pixels: &[u8],
) -> std::io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| {
            writer.write_image_data(pixels)?;
            writer.finish()
        })
        .map_err(std::io::Error::other)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path)?;
    Ok(())
}

#[test]
fn capture_commits_only_one_new_png() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("frame.png");
    save_png(&path, [1, 1], &[0; 4]).unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(save_png(&path, [1, 1], &[1; 4]).is_err());
    assert!(save_png(&dir.path().join("bad.png"), [1, 1], &[]).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

fn ghost_driver_config(mut config: serde_json::Value) -> serde_json::Value {
    if let Some(models) = config
        .get_mut("models")
        .and_then(|value| value.as_array_mut())
    {
        for model in models {
            let Some(nodes) = model.get("nodes").and_then(|value| value.as_array()) else {
                continue;
            };
            let appearances: Vec<serde_json::Value> = nodes
                .iter()
                .filter_map(|binding| binding.get(0).cloned())
                .map(|object| serde_json::json!([object, {"ghost": true}]))
                .collect();
            model["appearances"] = serde_json::Value::Array(appearances);
        }
    }
    config
}

impl BevyRenderer {
    pub fn wheel_snapshot(
        &mut self,
        session: u32,
    ) -> Result<openkart_simulation::app_runtime::physics::WheelSnapshot, RuntimeError> {
        let mut guard = self.main_world()?;
        let world = &mut *guard;
        crate::simulation::validate(world, session)?;
        Ok(crate::physics_observation::read(world, |physics| {
            Ok(physics.wheel_snapshot())
        })?)
    }
}

impl BevyRenderer {
    /// Read the same counters as a CPU rollout without draining audio events.
    pub fn driving_events(&self, session: u32) -> Result<(bool, u32), RuntimeError> {
        let mut world = self.main_world()?;
        crate::simulation::validate(&world, session)?;
        Ok(crate::physics_observation::driving_events(&mut world)?)
    }

    pub fn sample_ahead<const N: usize>(
        &self,
        session: u32,
        distances: [f64; N],
    ) -> Result<[Option<[f64; 3]>; N], RuntimeError> {
        sample_route(&mut *self.main_world()?, session, distances)
    }
}
