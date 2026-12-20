#[cfg(target_os = "macos")]
#[path = "macos.rs"]
pub(crate) mod platform;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
pub(crate) mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
pub(crate) mod platform;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(crate) struct Frame {
    pub(crate) magic: [u8; 4],
    pub(crate) slot: u32,
    pub(crate) generation: u64,
    pub(crate) sequence: u64,
    pub(crate) episode: u64,
    pub(crate) sim_ms: f64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: u32,
    pub(crate) pid: u32,
    pub(crate) handle: u64,
}
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(crate) struct Release {
    pub(crate) magic: [u8; 4],
    pub(crate) slot: u32,
    pub(crate) generation: u64,
    pub(crate) sequence: u64,
}

impl Frame {
    pub(crate) fn accepts(&self, ack: Release) -> bool {
        ack.magic == *b"OKA1"
            && ack.slot == self.slot
            && ack.generation == self.generation
            && ack.sequence == self.sequence
            && ack.sequence != 0
    }
}

// The asset-free probe and render graph must hand off the same layout.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[derive(Clone)]
pub(crate) struct Target {
    pub(crate) texture: wgpu::Texture,
    pub(crate) export: std::sync::Arc<platform::Export>,
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
impl Target {
    pub(crate) fn allocate(
        device: &wgpu::Device,
        desc: &wgpu::TextureDescriptor<'_>,
        code: u32,
    ) -> Option<Self> {
        let (texture, export) = platform::allocate(device, desc, code)?;
        Some(Self {
            texture,
            export: std::sync::Arc::new(export),
        })
    }

    pub(crate) fn finish(&self, encoder: &mut wgpu::CommandEncoder) {
        #[cfg(target_os = "linux")]
        self.export.copy_from(encoder, &self.texture);
        #[cfg(windows)]
        encoder.transition_resources(
            std::iter::empty(),
            std::iter::once(wgpu::TextureTransition {
                texture: &self.texture,
                selector: None,
                state: wgpu::TextureUses::PRESENT,
            }),
        );
        #[cfg(target_os = "macos")]
        let _ = encoder; // IOSurface needs no explicit layout transition.
    }
}
