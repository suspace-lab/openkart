use super::*;

impl Port {
    pub fn offscreen_target(&self) -> Option<wgpu::TextureView> {
        self.frame
            .as_ref()
            .filter(|frame| frame.offscreen)
            .map(|frame| self.images[&frame.plan.present()].view.clone())
    }
    pub fn active(&self) -> bool {
        self.frame.is_some()
    }
    pub(crate) fn draw_phases(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.frame
            .iter()
            .flat_map(|frame| frame.commands.iter())
            .filter_map(|row| scene_phase(row).map(|phase| (row[2], phase)))
    }
    pub fn finish(&mut self, accepted: bool) {
        if let Some(mut frame) = self.frame.take() {
            if accepted {
                self.outline_scope = frame.next_outline_scope;
            }
            frame.plan.reset(0);
            self.plan_scratch = frame.plan;
        }
    }
    pub fn stats(&self) -> Vec<f64> {
        let mut s = self.counters.to_vec();
        s.extend([
            self.programs.len() as f64,
            self.meshes.len() as f64,
            self.images.len() as f64,
            self.pipelines.len() as f64,
        ]);
        s.extend(self.fxaa.as_ref().map_or([0.; 2], crate::fxaa::Fxaa::stats));
        s.extend(
            self.ui
                .as_ref()
                .map_or([0.; 11], crate::ui_quads::Quads::stats),
        );
        s.extend(self.submit_metrics);
        s.extend(self.arena.capacities());
        s
    }
    /// Actual GPU owners and the last accepted frame plan, kept separate from
    /// the stable numeric Port stats ABI. Finish clears only frame-local IDs.
    pub(crate) fn attachment_stats(&self) -> serde_json::Value {
        let targets = self.images.values().filter(|i| i.target).count();
        let depth = self
            .images
            .values()
            .filter(|i| i.target && i.depth.is_some())
            .count();
        let world_depth = self
            .images
            .values()
            .filter(|i| i.world_depth.is_some())
            .count();
        let world_depth_bytes: u64 = self
            .images
            .values()
            .filter(|i| i.world_depth.is_some())
            .map(|i| i.size[0] as u64 * i.size[1] as u64 * 2)
            .sum();
        let depth_bytes: u64 = self
            .images
            .values()
            .filter(|i| i.depth.is_some())
            .map(|i| {
                i.size[0] as u64
                    * i.size[1] as u64
                    * if image_depth_format(i) == wgpu::TextureFormat::Depth16Unorm {
                        2
                    } else {
                        4
                    }
            })
            .sum();
        let depth16 = self
            .images
            .values()
            .filter(|i| {
                i.depth.is_some() && image_depth_format(i) == wgpu::TextureFormat::Depth16Unorm
            })
            .count();
        serde_json::json!({"schema":1,"targets":targets,"allocatedDepth":depth,
            "croppedPanelSubmissions":self.cropped_panel_submissions,
            "depth16Targets":depth16+world_depth,
            "sharedColorWorldDepthTargets":world_depth,
            "colorOnlyTargets":targets-depth,"depthBytes":depth_bytes+world_depth_bytes,
            "lastAcceptedPlan":{"commands":self.attachment_plan[0],"physicalTextures":self.attachment_plan[1],
                "retainedTextures":self.attachment_plan[2],"depthConsumers":self.attachment_plan[3],
                "colorOnlyRasterPasses":self.attachment_plan[4],"depthRasterPasses":self.attachment_plan[5],
                "elidedFullClearPasses":self.elided_full_clear_passes},
            "scope":"Actual target/depth owners; frame-local physical identities and last use include present. Command and raster-plan counts retain validated rows; elidedFullClearPasses counts covered clear passes skipped by render. All existing images retain cross-frame contents; no store discard/transient aliasing. Depth16Unorm/Depth32Float logical bytes, not measured device memory."})
    }
    pub fn note_presentation(&mut self) {
        self.counters[5] += 1.;
    }
    fn presentation_group<'a>(
        &'a self,
        device: &wgpu::Device,
        image: &'a Image,
    ) -> &'a wgpu::BindGroup {
        #[cfg(feature = "diagnostics")]
        let mut created = false;
        let group = image.present_group.get_or_init(|| {
            #[cfg(feature = "diagnostics")]
            {
                created = true;
            }
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("M4 present image"),
                layout: &self.present_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&image.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&image.sampler),
                    },
                ],
            })
        });
        #[cfg(feature = "diagnostics")]
        crate::diagnostics::present_group(created);
        group
    }
    pub(crate) fn validate_surface_presentation(
        &self,
        id: u32,
        size: [u32; 2],
        words: Option<&[u32]>,
    ) -> Result<(), String> {
        let image = self.target(id)?;
        if let Some(words) = words {
            crate::surface_region::Region::new(image.size, size, words)?;
        }
        Ok(())
    }
    pub fn present_region(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        surface: &wgpu::TextureView,
        size: [u32; 2],
        id: u32,
        words: &[u32],
    ) -> Result<(), String> {
        let image = self.target(id)?;
        let region = crate::surface_region::Region::new(image.size, size, words)?;
        let group = self.presentation_group(device, image);
        self.region_present
            .encode(queue, encoder, surface, group, &region);
        Ok(())
    }
    pub fn present_image(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        surface: &wgpu::TextureView,
        id: u32,
    ) -> Result<(), String> {
        #[cfg(feature = "diagnostics")]
        let _present_trace = crate::diagnostics::span(18);
        let image = self.target(id)?;
        let group = self.presentation_group(device, image);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("M4 surface present"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: surface,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&self.present_pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
        Ok(())
    }
}
