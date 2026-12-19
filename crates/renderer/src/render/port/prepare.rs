use super::*;

fn in_range(offset: u32, count: usize, len: usize) -> bool {
    offset as usize <= len && count <= len - offset as usize
}

impl Port {
    pub fn prepare(
        &mut self,
        render_device: &RenderDevice,
        queue: &RenderQueue,
        commands: &[u32],
        floats: &[f32],
        bytes: &[u8],
        present: u32,
        semantics: &[u8],
        flags: u32,
        resident_worlds: &std::collections::BTreeSet<u32>,
        hud: &std::collections::BTreeSet<u32>,
        ui: &BTreeMap<usize, crate::ui_tree_paint::PaintSegment>,
        hud_groups: &BTreeMap<usize, Vec<u32>>,
        capture_content: bool,
    ) -> Result<(), String> {
        let device = render_device.wgpu_device();
        let mut world_scope = std::mem::take(&mut self.outline_scope);
        if commands.len() % STRIDE != 0
            || commands.len() > 8192 * STRIDE
            || floats.len() * 4 > MAX_BYTES
            || bytes.len() > MAX_BYTES
            || floats.iter().any(|v| !v.is_finite())
            || bytes.len() < 256
            || semantics.len() > MAX_BYTES
            || flags & !7 != 0
        {
            return Err(fail("M4 frame budget"));
        }
        let submitted_bytes =
            (floats.len() * 4 + bytes.len() + semantics.len() + commands.len() * 4) as f64;
        self.target(present)?;
        // Original commands can only address caller-owned input. Retained
        // quads borrow the ordered snapshot held by the Main World submission.
        self.validate_sources(commands, floats.len(), bytes.len(), semantics.len())?;
        let mut floats = Cow::Borrowed(floats);
        let (mut rows, semantic_bytes, retained_quads) =
            self.expand_commands(commands, &mut floats, semantics, ui, hud_groups)?;
        let mut bytes = Cow::Borrowed(bytes);
        let lowered = self.lower(device, &mut rows, &mut floats, &mut bytes, semantics)?;
        if floats.len() * 4 > MAX_BYTES || bytes.len() > MAX_BYTES {
            return Err(fail("Lowered frame budget"));
        }
        let mut fxaa_keys = BTreeSet::new();
        let mut smaa_keys = BTreeSet::new();
        let mut ui_vertices = BTreeMap::new();
        let mut plan = std::mem::take(&mut self.plan_scratch);
        plan.reset(present);
        self.validate_commands(
            &rows,
            &floats,
            &bytes,
            semantics,
            resident_worlds,
            hud,
            &retained_quads,
            &mut world_scope,
            &mut fxaa_keys,
            &mut smaa_keys,
            &mut ui_vertices,
            &mut plan,
        )?;
        // GPU attachment creation follows the same complete prefix validation;
        // malformed later snapshots cannot trigger speculative depth work.
        self.validate_prefix_reads(&rows, &bytes, floats.len())?;
        let ui_draws = self.prepare_attachments_and_effects(
            render_device,
            queue,
            &rows,
            &mut plan,
            &fxaa_keys,
            &smaa_keys,
            ui_vertices,
            capture_content,
        )?;
        let mut staged = self.stage_buffers(
            render_device,
            queue,
            &mut rows,
            &floats,
            &bytes,
            flags,
            lowered,
            semantic_bytes,
        )?;
        let (vertices, indices, prepared) = self.prepare_draws(
            device,
            &rows,
            &plan,
            flags,
            &staged.bytes,
            &mut staged.uniform_groups,
            staged.vertex_commits,
            staged.index_commits,
        );
        self.counters[3] += rows.len() as f64;
        self.counters[6] += 1.;
        self.counters[7] += if world_scope.has_world() { 1. } else { 0. };
        self.counters[4] += submitted_bytes;
        self.attachment_plan = plan.summary();
        self.elided_full_clear_passes = plan.elided_full_clear_passes();
        let (panel_viewports, cropped_submissions) =
            self.prepare_panel_viewports(device, &rows, &floats)?;
        self.cropped_panel_submissions += cropped_submissions;
        self.frame = Some(Frame {
            next_outline_scope: if flags & 2 != 0 {
                world_scope.continuation()
            } else {
                Default::default()
            },
            panel_viewports,
            offscreen: flags & 6 != 0,
            commands: rows,
            floats: staged.float_buffer,
            bytes: staged.bytes,
            index_bytes: staged.index_bytes,
            uploads: staged.uploads,
            vertices,
            indices,
            prepared,
            ui: ui_draws,
            // The semantic/retained lowering already owns this staging in hot
            // frames. Move that exact accepted snapshot instead of cloning it
            // a second time; borrowed caller input still gets its required copy.
            values: floats.into_owned(),
            plan,
        });
        Ok(())
    }

    fn expand_commands<'a>(
        &self,
        commands: &[u32],
        floats: &mut Cow<'_, [f32]>,
        semantics: &[u8],
        ui: &'a BTreeMap<usize, crate::ui_tree_paint::PaintSegment>,
        hud_groups: &BTreeMap<usize, Vec<u32>>,
    ) -> Result<(Vec<[u32; STRIDE]>, usize, BTreeMap<usize, &'a [u8]>), String> {
        let mut semantic_bytes = semantics.len();
        let mut retained_quads = BTreeMap::new();
        let mut rows: Vec<[u32; STRIDE]> = Vec::new();
        for (index, source) in commands.chunks_exact(STRIDE).enumerate() {
            let row: [u32; STRIDE] = source.try_into().unwrap();
            if row[0] == rewind_path::DRAW {
                rewind_path::lower(row, semantics, floats, &mut rows)?;
                continue;
            }
            if row[0] == 18 {
                hud_intent::validate(&row, floats).map_err(fail)?;
                let target = self.target(row[1])?;
                let views = hud_groups.get(&index).ok_or("Missing HUD snapshot")?;
                hud_intent::expand(&row, floats, target.size, views, &mut rows).map_err(fail)?;
                continue;
            }
            if row[0] != 17 {
                rows.push(row);
                continue;
            }
            self.target(row[1])?;
            let blocks = ui
                .get(&index)
                .ok_or_else(|| fail("Missing retained UI snapshot"))?;
            for block in blocks.batches() {
                if block.bytes.len() % crate::ui_quads::STRIDE != 0 {
                    return Err(fail("Invalid retained UI quad block"));
                }
                let offset = semantic_bytes;
                semantic_bytes = semantic_bytes
                    .checked_add(block.bytes.len())
                    .filter(|&size| size <= MAX_BYTES)
                    .ok_or_else(|| fail("Retained UI frame budget"))?;
                retained_quads.insert(rows.len(), block.bytes.as_slice());
                let mut draw = [0; STRIDE];
                draw[..8].copy_from_slice(&[
                    12,
                    row[1],
                    block.image,
                    (block.bytes.len() / crate::ui_quads::STRIDE) as u32,
                    offset as u32,
                    block.premultiplied,
                    row[5],
                    1,
                ]);
                draw[8] = block.depth as u32;
                rows.push(draw);
            }
        }
        if rows.len() > 8192 {
            return Err(fail("Retained UI frame budget"));
        }
        // Source corners remain compact across host. Expand before the normal
        // validated upload path; per-draw snapshots and restore use one owner.
        for r in &mut rows {
            if r[0] != 19 {
                continue;
            }
            let mesh_id = r[1];
            let mesh = self.meshes.get(&mesh_id).ok_or("Stale retained HUD mesh")?;
            let count = r[3] as usize;
            let at = r[2] as usize;
            let depth = r[7] as usize;
            if count > 4096
                || !((r[6] == 5 && matches!((r[4], r[5]), (0, 3) | (2, 0)))
                    || (r[6] == 3 && r[4] == 0 && r[5] == u32::MAX))
                || mesh.stride != r[6] as usize
                || r[8..].iter().any(|v| *v != 0)
                || at > floats.len()
                || count * 12 > floats.len() - at
                || depth >= floats.len()
                || count * 4 * r[6] as usize > mesh.values.len()
                || (floats.len() + count * 4 * r[6] as usize) * 4 > MAX_BYTES
            {
                return Err(fail("Invalid retained HUD corners"));
            }
            let values = crate::hud_geometry::expand(
                &floats[at..at + count * 12],
                floats[depth],
                r[4] as usize,
                r[5] as usize,
            )
            .map_err(fail)?;
            let offset = floats.len();
            floats.to_mut().extend_from_slice(&values);
            *r = [0; STRIDE];
            r[..4].copy_from_slice(&[8, mesh_id, offset as u32, values.len() as u32]);
        }
        Ok((rows, semantic_bytes, retained_quads))
    }

    fn validate_commands(
        &self,
        rows: &[[u32; STRIDE]],
        floats: &[f32],
        bytes: &[u8],
        semantics: &[u8],
        resident_worlds: &BTreeSet<u32>,
        hud: &BTreeSet<u32>,
        retained_quads: &BTreeMap<usize, &[u8]>,
        world_scope: &mut crate::world_draw_scope::PassScope,
        fxaa_keys: &mut BTreeSet<[u32; 3]>,
        smaa_keys: &mut BTreeSet<[u32; 3]>,
        ui_vertices: &mut BTreeMap<usize, Vec<f32>>,
        plan: &mut RenderPlan,
    ) -> Result<(), String> {
        let mut ui_bytes = 0usize;
        for (row, r) in rows.iter().enumerate() {
            plan.push(r);
            self.validate_command(
                row,
                r,
                floats,
                bytes,
                semantics,
                resident_worlds,
                hud,
                retained_quads,
                world_scope,
                fxaa_keys,
                smaa_keys,
                ui_vertices,
                &mut ui_bytes,
                plan,
            )?;
        }
        Ok(())
    }

    fn validate_command(
        &self,
        row: usize,
        r: &[u32; STRIDE],
        floats: &[f32],
        bytes: &[u8],
        semantics: &[u8],
        resident_worlds: &BTreeSet<u32>,
        hud: &BTreeSet<u32>,
        retained_quads: &BTreeMap<usize, &[u8]>,
        world_scope: &mut crate::world_draw_scope::PassScope,
        fxaa_keys: &mut BTreeSet<[u32; 3]>,
        smaa_keys: &mut BTreeSet<[u32; 3]>,
        ui_vertices: &mut BTreeMap<usize, Vec<f32>>,
        ui_bytes: &mut usize,
        plan: &mut RenderPlan,
    ) -> Result<(), String> {
        match r[0] {
            0 => {
                let t = self.target(r[1])?;
                if r[2] > 3
                    || !in_range(r[3], 4, floats.len())
                    || r[4] != 0
                    || r[5] != 0
                    || r[6] != t.size[0]
                    || r[7] != t.size[1]
                {
                    return Err(fail("M4 clear command"));
                }
                if r[2] & 2 != 0 {
                    world_scope.clear_depth(r[1]);
                }
            }
            1 => self.validate_draw_command(row, r, floats, bytes, plan)?,
            2 => {
                let a = self.target(r[1])?;
                let b = self.images.get(&r[2]).ok_or("Stale M4 copy image")?;
                if r[1] == r[2]
                    || r[3].saturating_add(r[5]) > a.size[0]
                    || r[4].saturating_add(r[6]) > a.size[1]
                    || r[7].saturating_add(r[5]) > b.size[0]
                    || r[8].saturating_add(r[6]) > b.size[1]
                {
                    return Err(fail("M4 copy rectangle"));
                }
                plan.copy_alias(row, a.texture == b.texture);
            }
            3 | 8 => {
                let m = self.meshes.get(&r[1]).ok_or("Stale M4 vertex update")?;
                if (r[0] == 3 && r[3] as usize != m.values.len())
                    || r[3] as usize > m.values.len()
                    || r[3] as usize % m.stride != 0
                    || !in_range(r[2], r[3] as usize, floats.len())
                {
                    return Err(fail("M4 vertex update range"));
                }
            }
            4 | 9 => {
                let m = self.meshes.get(&r[1]).ok_or("Stale M4 index update")?;
                if r[2] % 4 != 0
                    || (r[0] == 4 && r[3] as usize != m.indices.len())
                    || r[3] as usize > m.indices.len()
                    || !in_range(r[2], r[3] as usize * 4, bytes.len())
                {
                    return Err(fail("M4 index update range"));
                }
                for b in bytes[r[2] as usize..r[2] as usize + r[3] as usize * 4].chunks_exact(4) {
                    if u32::from_le_bytes(b.try_into().unwrap()) as usize
                        >= m.values.len() / m.stride
                    {
                        return Err(fail("M4 updated index"));
                    }
                }
            }
            5 => {
                let image = self.images.get(&r[1]).ok_or("Stale M4 atlas image")?;
                if image.texture.format() != wgpu::TextureFormat::Rgba8Unorm
                    || r[2].saturating_add(r[4]) > image.size[0]
                    || r[3].saturating_add(r[5]) > image.size[1]
                    || r[6] % 256 != 0
                    || r[7] % 256 != 0
                    || r[7] < r[4] * 4
                    || !in_range(r[6], r[7] as usize * r[5] as usize, bytes.len())
                {
                    return Err(fail("M4 dirty image range"));
                }
            }
            6 => {
                self.target(r[1])?;
                world_scope
                    .draw(resident_worlds, r[2], r[1], r[3])
                    .map_err(fail)?;
            }
            WORLD_WITH_DEPTH_RESOLVE => {
                let target = self.target(r[1])?;
                if r[3..].iter().any(|&word| word != 0)
                    || image_depth_format(target) != wgpu::TextureFormat::Depth32Float
                {
                    return Err(fail("Native D16 world color composition scope"));
                }
                world_scope
                    .draw(resident_worlds, r[2], r[1], 3)
                    .map_err(fail)?;
            }
            13 => {
                let image = self.target(r[1])?;
                if !resident_worlds.contains(&r[2])
                    || r[3..].iter().any(|v| *v != 0)
                    || image.texture.format() != wgpu::TextureFormat::Rgba8Unorm
                {
                    return Err(fail("Native blur world/target scope"));
                }
                world_scope.blur(r[2]).map_err(fail)?;
            }
            7 => {
                let source = self.target(r[1])?;
                let target = self.target(r[2])?;
                if r[1] == r[2]
                    || source.size != target.size
                    || r[3] > 1
                    || r[4..].iter().any(|word| *word != 0)
                {
                    return Err(fail("Resident depth copy scope"));
                }
                world_scope.resolve_depth(
                    r[1],
                    r[2],
                    r[3] == 0 && source.texture != target.texture,
                );
                plan.copy_alias(row, source.texture == target.texture);
            }
            kind if PostProcess::for_row_kind(kind).is_some() => {
                let mode = PostProcess::for_row_kind(kind).unwrap();
                let target = self.target(r[1])?;
                if r[4] == 0
                    || r[5] == 0
                    || r[2] >= target.size[0]
                    || r[3] >= target.size[1]
                    || r[4] > target.size[0] - r[2]
                    || r[5] > target.size[1] - r[3]
                {
                    return Err(fail(match mode {
                        PostProcess::Fxaa => "FXAA panel rectangle",
                        PostProcess::Smaa => "SMAA panel rectangle",
                    }));
                }
                match mode {
                    PostProcess::Fxaa => {
                        fxaa_keys.insert([r[1], r[4], r[5]]);
                    }
                    PostProcess::Smaa => {
                        smaa_keys.insert([r[1], r[4], r[5]]);
                    }
                }
            }
            11 => {
                let t = self.target(r[1])?;
                if r[8] > 2
                    || r[9..].iter().any(|v| *v != 0)
                    || r[8] == 0 && r[7] != 0
                    || r[8] == 1
                        && (!in_range(r[7], 2, floats.len())
                            || floats[r[7] as usize] < 0.
                            || floats[r[7] as usize + 1] > 1.
                            || floats[r[7] as usize] > floats[r[7] as usize + 1])
                    || !hud.contains(&r[2])
                    || r[5] == 0
                    || r[6] == 0
                    || r[3] >= t.size[0]
                    || r[4] >= t.size[1]
                    || r[5] > t.size[0] - r[3]
                    || r[6] > t.size[1] - r[4]
                {
                    return Err(fail("HUD portrait draw scope"));
                }
                if r[8] == 2 {
                    if !in_range(r[7], 6, floats.len()) {
                        return Err(fail("Cropped panel parameters"));
                    }
                    crate::panel_viewport::transform(
                        [r[3], r[4], r[5], r[6]],
                        &floats[r[7] as usize..r[7] as usize + 6],
                    )
                    .map_err(fail)?;
                }
            }
            12 => {
                self.validate_ui_quad_command(
                    row,
                    r,
                    bytes,
                    semantics,
                    retained_quads,
                    ui_vertices,
                    ui_bytes,
                    plan,
                )?;
            }
            _ => return Err(fail("Unknown M4 frame command")),
        }
        Ok(())
    }

    fn validate_draw_command(
        &self,
        row: usize,
        r: &[u32; STRIDE],
        floats: &[f32],
        bytes: &[u8],
        plan: &mut RenderPlan,
    ) -> Result<(), String> {
        let t = self.target(r[1])?;
        let p = self.programs.get(&r[2]).ok_or("Stale M4 program")?;
        let m = self.meshes.get(&r[3]).ok_or("Stale M4 mesh")?;
        if p.stride != m.stride as u64 * 4
            || !in_range(r[4], r[5] as usize, m.indices.len())
            || r[19] % 256 != 0
            || !in_range(r[19], p.bytes as usize, bytes.len())
            || !in_range(r[20], 6, floats.len())
            || r[21].saturating_add(r[23]) > t.size[0]
            || r[22].saturating_add(r[24]) > t.size[1]
            || r[6] > 1
            || r[7] > 11
            || r[8] > 11
            || r[9] > 11
            || r[10] > 11
            || r[11] > 1
            || !(1..=8).contains(&r[12])
            || r[13] > 1
            || r[14] > 2
            || r[15] > 1
            || r[16] > 1
            || r[17] > 4
            || r[18] > 4
        {
            return Err(fail("M4 draw command"));
        }
        let v = &floats[r[20] as usize..r[20] as usize + 6];
        if v[0] < 0.
            || v[1] < 0.
            || v[2] <= 0.
            || v[3] <= 0.
            || v[0] + v[2] > t.size[0] as f32
            || v[1] + v[3] > t.size[1] as f32
            || v[4] < 0.
            || v[5] > 1.
            || v[4] > v[5]
        {
            return Err(fail("M4 viewport/depth range"));
        }
        for id in &r[25..25 + p.samplers] {
            if !self.images.contains_key(id)
                || !plan.sample(row, *id, self.images[id].texture == t.texture)
            {
                return Err(fail("M4 texture feedback or stale image"));
            }
        }
        if p.depth_output {
            plan.shader_depth_output(row);
        }
        Ok(())
    }

    fn validate_ui_quad_command(
        &self,
        row: usize,
        r: &[u32; STRIDE],
        bytes: &[u8],
        semantics: &[u8],
        retained_quads: &BTreeMap<usize, &[u8]>,
        ui_vertices: &mut BTreeMap<usize, Vec<f32>>,
        ui_bytes: &mut usize,
        plan: &mut RenderPlan,
    ) -> Result<(), String> {
        let t = self.target(r[1])?;
        let image = self.images.get(&r[2]).ok_or("Stale UI quad image")?;
        let n = r[3] as usize;
        if n == 0
            || n > crate::ui_quads::CAPACITY
            || r[4] % 8 != 0
            || r[5] > 1
            || r[6] > 3
            || r[7] > 1
            || (r[8] != 0 && (!retained_quads.contains_key(&row) || r[8] > 2))
            || r[9] > 1
            || (r[9] != 0 && r[8] != 0)
            || !plan.sample(row, r[2], image.texture == t.texture)
        {
            return Err(fail("UI quad batch scope"));
        }
        let size = n * crate::ui_quads::STRIDE;
        let data = if let Some(block) = retained_quads.get(&row) {
            Some(*block)
        } else {
            let arena = if r[7] == 1 { semantics } else { bytes };
            let offset = r[4] as usize;
            offset
                .checked_add(size)
                .and_then(|end| arena.get(offset..end))
        };
        let data = data
            .filter(|block| block.len() == size)
            .ok_or_else(|| fail("UI quad batch scope"))?;
        let vertices = crate::ui_quads::expand(data)?;
        *ui_bytes += vertices.len() * 4;
        if *ui_bytes > MAX_BYTES {
            return Err(fail("UI vertex expansion budget"));
        }
        ui_vertices.insert(row, vertices);
        Ok(())
    }

    fn prepare_attachments_and_effects(
        &mut self,
        render_device: &RenderDevice,
        queue: &RenderQueue,
        rows: &[[u32; STRIDE]],
        plan: &mut RenderPlan,
        fxaa_keys: &BTreeSet<[u32; 3]>,
        smaa_keys: &BTreeSet<[u32; 3]>,
        ui_vertices: BTreeMap<usize, Vec<f32>>,
        capture_content: bool,
    ) -> Result<BTreeMap<usize, crate::ui_quads::Draw>, String> {
        let device = render_device.wgpu_device();
        let mut owners = BTreeMap::new();
        let mut identities = BTreeMap::new();
        for id in plan.images() {
            let next = owners.len() as u32;
            let owner = *owners
                .entry(self.images[&id].texture.clone())
                .or_insert(next);
            identities.insert(id, owner);
        }
        plan.seal(rows, |id| identities[&id]);
        for id in plan.depth_targets() {
            let image = self.images.get_mut(&id).unwrap();
            if image.depth.is_none() {
                image.depth = Some(
                    crate::texture(
                        device,
                        "M4 demand-owned target depth",
                        image.size[0],
                        image.size[1],
                        image_depth_format(image),
                        wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING,
                    )
                    .create_view(&Default::default()),
                );
            }
        }
        for r in rows {
            if r[0] == WORLD_WITH_DEPTH_RESOLVE {
                let image = self.images.get_mut(&r[1]).unwrap();
                if image.world_depth.is_none() {
                    let view = crate::texture(
                        device,
                        "P872 world D16 attachment",
                        image.size[0],
                        image.size[1],
                        wgpu::TextureFormat::Depth16Unorm,
                        wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING,
                    )
                    .create_view(&Default::default());
                    let resolve_group = execute::depth_copy_group(
                        device,
                        &self.depth_layout,
                        &self.depth_sampler,
                        &view,
                    );
                    image.world_depth = Some(WorldDepth {
                        view,
                        resolve_group,
                    });
                }
            }
            if r[0] == 7 && !self.depth_groups.contains_key(&r[1]) {
                self.depth_groups.insert(
                    r[1],
                    execute::depth_copy_group(
                        device,
                        &self.depth_layout,
                        &self.depth_sampler,
                        self.images[&r[1]].depth.as_ref().unwrap(),
                    ),
                );
            }
        }
        // All prefix snapshots have passed their ordered read contract before
        // allocating attachment resources or mutating retained payloads.
        let capture_bytes = fxaa_keys.iter().try_fold(0usize, |sum, key| {
            sum.checked_add(key[1] as usize * key[2] as usize * 4)
                .ok_or("FXAA capture budget")
        })?;
        if capture_bytes > MAX_BYTES {
            return Err(fail("FXAA capture budget"));
        }
        if !fxaa_keys.is_empty() && self.fxaa.is_none() {
            self.fxaa = Some(crate::fxaa::Fxaa::new(device));
        }
        if let Some(fxaa) = &mut self.fxaa {
            fxaa.prepare(device, fxaa_keys);
        }
        let smaa_bytes = smaa_keys.iter().try_fold(0usize, |sum, key| {
            sum.checked_add(key[1] as usize * key[2] as usize * 12)
                .ok_or("SMAA capture budget")
        })?;
        if smaa_bytes > MAX_BYTES {
            return Err(fail("SMAA capture budget"));
        }
        if !smaa_keys.is_empty() && self.smaa.is_none() {
            self.smaa = Some(crate::smaa::Smaa::new(device));
        }
        if let Some(smaa) = &mut self.smaa {
            smaa.prepare(device, smaa_keys);
        }
        if !ui_vertices.is_empty() && self.ui.is_none() {
            self.ui = Some(crate::ui_quads::Quads::new(device));
        }
        let mut ui_draws = BTreeMap::new();
        if let Some(ui) = &mut self.ui {
            ui.begin_frame();
            for (row, vertices) in ui_vertices {
                let r = &rows[row];
                let source = plan.samples(row)[0].image;
                let target = plan.step(row).target.unwrap();
                let image = &self.images[&source];
                ui_draws.insert(
                    row,
                    ui.prepare(
                        device,
                        &vertices,
                        target,
                        source,
                        &image.view,
                        &image.sampler,
                        self.images[&target].size,
                        r[5] != 0,
                        r[6] & 1 != 0,
                        capture_content,
                        r[9] == 1,
                        match r[8] {
                            1 => Some((image_depth_format(&self.images[&target]), crate::ui_quads::QuadDepth::Dashboard)),
                            2 => Some((image_depth_format(&self.images[&target]), crate::ui_quads::QuadDepth::DashboardMask)),
                            _ => None,
                        },
                    ),
                );
            }
            let mut passes = 0;
            let mut at = 0;
            while at < rows.len() {
                if rows[at][0] == 12 {
                    passes += 1;
                    at = ui_end(rows, at);
                } else {
                    at += 1;
                }
            }
            ui.upload(render_device, queue, passes)?;
        }
        Ok(ui_draws)
    }

    fn validate_prefix_reads(
        &self,
        rows: &[[u32; STRIDE]],
        bytes: &[u8],
        floats: usize,
    ) -> Result<(), String> {
        if !rows.iter().any(|r| r[0] == 8 || r[0] == 9) {
            return Ok(());
        }
        let mut vertex_limits = BTreeMap::new();
        let mut index_limits = BTreeMap::new();
        let mut snapshots = BTreeMap::<u32, Vec<u32>>::new();
        let mut vertex_sizes = BTreeMap::<u32, (usize, usize)>::new();
        let mut index_sizes = BTreeMap::<u32, (usize, usize)>::new();
        let mut live_indices = 0usize;
        let mut index_bytes = 0usize;
        for r in rows {
            match r[0] {
                3 | 8 => {
                    let n = r[3] as usize;
                    vertex_limits.insert(r[1], n / self.meshes[&r[1]].stride);
                    let sizes = vertex_sizes.entry(r[1]).or_default();
                    sizes.0 = sizes.0.max(n);
                    sizes.1 = n;
                }
                4 | 9 => {
                    let n = r[3] as usize;
                    let indices = snapshots.entry(r[1]).or_default();
                    live_indices = live_indices - indices.len() * 4 + n * 4;
                    index_bytes = index_bytes
                        .checked_add(n * 4)
                        .ok_or("Index snapshot budget")?;
                    if live_indices > MAX_BYTES || index_bytes > MAX_BYTES {
                        return Err(fail("Index snapshot budget"));
                    }
                    indices.resize(n, 0);
                    let sizes = index_sizes.entry(r[1]).or_default();
                    sizes.0 = sizes.0.max(n);
                    sizes.1 = n;
                    for (i, b) in bytes[r[2] as usize..r[2] as usize + r[3] as usize * 4]
                        .chunks_exact(4)
                        .enumerate()
                    {
                        indices[i] = u32::from_le_bytes(b.try_into().unwrap());
                    }
                    index_limits.insert(r[1], r[3] as usize);
                }
                1 if r[5] != 0 => {
                    let mesh = &self.meshes[&r[3]];
                    let first = r[4] as usize;
                    let end = first + r[5] as usize;
                    let limit = vertex_limits
                        .get(&r[3])
                        .copied()
                        .unwrap_or(mesh.values.len() / mesh.stride);
                    let indices = snapshots.get(&r[3]).unwrap_or(&mesh.indices);
                    if end
                        > index_limits
                            .get(&r[3])
                            .copied()
                            .unwrap_or(mesh.indices.len())
                        || indices[first..end].iter().any(|i| *i as usize >= limit)
                    {
                        return Err(fail("Draw reads beyond scoped mesh snapshot"));
                    }
                }
                _ => {}
            }
        }
        let extra_vertices = vertex_sizes.values().try_fold(0usize, |sum, (max, last)| {
            sum.checked_add(if max > last { max * 4 } else { 0 })
                .ok_or("Vertex snapshot budget")
        })?;
        let extra_indices = index_sizes.values().try_fold(0usize, |sum, (max, last)| {
            sum.checked_add(if max > last { max * 4 } else { 0 })
                .ok_or("Index snapshot budget")
        })?;
        if extra_vertices > MAX_BYTES
            || extra_indices > MAX_BYTES
            || floats * 4 > MAX_BYTES - extra_vertices
            || index_bytes > MAX_BYTES - extra_indices
        {
            return Err(fail("Scoped snapshot budget"));
        }
        Ok(())
    }
}
