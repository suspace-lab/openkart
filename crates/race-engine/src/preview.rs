//! Opt-in race preview. The game owns the storage, clock and number of slots.
//! Consumers can only release a lease. They cannot enqueue GPU work on our queue.
use crate::BevyRenderer;

#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
mod native;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
use native::{platform, Frame};

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod pool {
    use super::{platform, BevyRenderer, Frame, Target};
    use crate::{DrawState, RenderApp, RenderDevice, RenderQueue};
    use std::sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        Arc,
    };
    use std::time::{Duration, Instant};

    // A seek can cancel the notification while the producer GPU is still
    // writing. Reuse waits for that callback, or for the owner's actual release
    // if the callback has already committed to publishing the frame.
    const PENDING: u8 = 0;
    const PUBLISHED: u8 = 1;
    const CANCELLED: u8 = 2;
    const DISCARDED: u8 = 3;

    fn publish(state: &AtomicU8) -> bool {
        if state
            .compare_exchange(PENDING, PUBLISHED, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return true;
        }
        state.store(DISCARDED, Ordering::Release);
        false
    }

    #[test]
    fn seek_cancels_only_unpublished_notifications() {
        let state = AtomicU8::new(CANCELLED);
        assert!(!publish(&state));
        assert_eq!(state.load(Ordering::Acquire), DISCARDED);
        state.store(PENDING, Ordering::Release);
        assert!(publish(&state));
        assert!(state
            .compare_exchange(PENDING, CANCELLED, Ordering::AcqRel, Ordering::Acquire)
            .is_err());
        assert_eq!(state.load(Ordering::Acquire), PUBLISHED);
    }

    struct Slot {
        target: Target,
        frame: Frame,
        publication: Arc<AtomicU8>,
        leased: bool,
    }

    pub struct Preview {
        endpoint: Arc<platform::Endpoint>,
        slots: [Option<Slot>; 3],
        failed: Arc<AtomicBool>,
        generation: u64,
        key: Option<(u64, [u32; 2], wgpu::TextureFormat)>,
        sequence: u64,
        episode: u64,
        stalled: Option<Instant>,
        confirmed: u64,
    }

    impl Preview {
        pub fn connect(name: &str) -> Result<Self, String> {
            let endpoint = platform::Endpoint::open(name)
                .ok_or("invalid or unavailable local preview endpoint")?;
            Ok(Self {
                endpoint: Arc::new(endpoint),
                slots: Default::default(),
                failed: Default::default(),
                generation: 0,
                key: None,
                sequence: 0,
                episode: 0,
                stalled: None,
                confirmed: 0,
            })
        }

        pub fn confirmed(&self) -> bool {
            self.generation > 0 && self.confirmed == self.generation
        }
        pub fn retire_device(&mut self) {
            // Invalidate callbacks tied to the lost queue. Do not reuse any leased allocation.
            self.failed.store(true, Ordering::Release);
            self.failed = Arc::default();
            self.key = None;
            self.stalled = None;
            self.slots = Default::default();
        }
        pub fn next_sequence(&self) -> u64 {
            self.sequence + 1
        }
        pub fn generation(&self) -> u64 {
            self.generation
        }

        pub fn unavailable(&self) -> bool {
            self.failed.load(Ordering::Acquire)
        }

        pub fn retry(&mut self) {
            self.discard_pending();
            self.episode += 1;
        }

        pub fn discard_pending(&self) {
            for slot in self.slots.iter().flatten().filter(|s| s.leased) {
                let _ = slot.publication.compare_exchange(
                    PENDING,
                    CANCELLED,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                );
            }
        }

        fn reclaim(&mut self) -> Result<(), ()> {
            for slot in self.slots.iter_mut().flatten() {
                if slot.publication.load(Ordering::Acquire) == DISCARDED {
                    slot.leased = false;
                }
            }
            // Bound the work even if a broken receiver keeps sending stale releases.
            for _ in 0..self.slots.len() {
                let Some(ack) = self.endpoint.poll()? else {
                    break;
                };
                if let Some(Some(slot)) = self.slots.get_mut(ack.slot as usize) {
                    if slot.leased
                        && slot.publication.load(Ordering::Acquire) == PUBLISHED
                        && slot.frame.accepts(ack)
                    {
                        self.confirmed = self.confirmed.max(ack.generation);
                        slot.leased = false;
                    }
                }
            }
            Ok(())
        }

        /// First valid release proves that the owner imported this generation.
        pub fn can_present(&mut self, renderer: &BevyRenderer) -> Result<bool, String> {
            renderer.poll_preview()?;
            if self.unavailable() || self.reclaim().is_err() {
                return Err("shared preview disconnected".into());
            }
            if (self.confirmed == self.generation
                || self.key.is_none()
                || self.slots.iter().flatten().all(|s| !s.leased))
                && self
                    .slots
                    .iter()
                    .any(|s| s.as_ref().is_none_or(|s| !s.leased))
            {
                self.stalled = None;
                return Ok(true);
            }
            if self.stalled.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(5) {
                return Err("shared preview release timed out".into());
            }
            Ok(false)
        }

        /// During a continuous Metal race, let the next queue submission
        /// drive completion callbacks at a single point in each frame.
        /// Poll explicitly at startup and whenever no slot is available.
        #[cfg(target_os = "macos")]
        pub fn can_submit_race(&mut self, renderer: &BevyRenderer) -> Result<bool, String> {
            if self.confirmed()
                && !self.unavailable()
                && self
                    .slots
                    .iter()
                    .any(|s| s.as_ref().is_none_or(|s| !s.leased))
            {
                // reserve() reclaims releases before acquiring the next slot.
                self.stalled = None;
                return Ok(true);
            }
            self.can_present(renderer)
        }

        fn reserve(
            &mut self,
            renderer: &mut BevyRenderer,
            sim_ms: f64,
        ) -> Result<Option<usize>, ()> {
            #[cfg(windows)]
            if renderer.health.disable_preview {
                return Err(());
            }
            self.reclaim()?;
            let Some(index) = self
                .slots
                .iter()
                .position(|s| s.as_ref().is_none_or(|s| !s.leased))
            else {
                if self.stalled.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(5)
                {
                    return Err(());
                }
                return Ok(None);
            };
            self.stalled = None;
            let mut app = renderer.app.as_ref().ok_or(())?.app_mut().map_err(|_| ())?;
            let world = app.sub_app_mut(RenderApp).world_mut();
            let state = world.resource::<DrawState>();
            let [width, height] = state.surface_size;
            let format = renderer.config.format;
            let key = (state.gpu_generation, [width, height], format);
            if self.key != Some(key) {
                self.key = Some(key);
                self.generation += 1;
            }
            let code = match format {
                wgpu::TextureFormat::Bgra8Unorm => 1,
                wgpu::TextureFormat::Rgba8Unorm => 2,
                _ => return Err(()),
            };
            // A leased output is never overwritten, even across a resize. Free
            // slots acquire the new dimensions and device generation lazily.
            if self.slots[index]
                .as_ref()
                .is_none_or(|s| s.frame.generation != self.generation)
            {
                self.slots[index] = None;
                let device = world.resource::<RenderDevice>().wgpu_device();
                let desc = wgpu::TextureDescriptor {
                    label: Some("External race preview"),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                };
                let target = Target::allocate(device, &desc, code).ok_or(())?;
                let frame = Frame {
                    magic: *b"OKP1",
                    slot: index as u32,
                    generation: self.generation,
                    width,
                    height,
                    format: code,
                    pid: std::process::id(),
                    ..Default::default()
                };
                self.slots[index] = Some(Slot {
                    target,
                    frame,
                    publication: Default::default(),
                    leased: false,
                });
            }
            let slot = self.slots[index].as_mut().ok_or(())?;
            self.sequence += 1;
            slot.frame.sequence = self.sequence;
            slot.frame.sim_ms = sim_ms;
            slot.frame.episode = self.episode;
            slot.publication.store(PENDING, Ordering::Release);
            slot.leased = true;
            world.resource_mut::<DrawState>().direct = renderer.surface.is_none();
            world.resource_mut::<DrawState>().preview = Some(slot.target.clone());
            Ok(Some(index))
        }

        fn submit(
            &mut self,
            renderer: &mut BevyRenderer,
            index: usize,
            accepted: bool,
        ) -> Result<(), ()> {
            let mut app = renderer.app.as_ref().ok_or(())?.app_mut().map_err(|_| ())?;
            let world = app.sub_app_mut(RenderApp).world_mut();
            world.resource_mut::<DrawState>().preview = None;
            let slot = self.slots[index].as_mut().ok_or(())?;
            #[cfg(target_os = "linux")]
            let encoded = slot.target.export.take_encoded();
            if !accepted {
                slot.leased = false;
                #[cfg(target_os = "linux")]
                if encoded {
                    // The graph might have submitted before presentation failed.
                    // Keep the allocation alive and invalidate receiver caches.
                    let keep = slot.target.export.clone();
                    world
                        .resource::<RenderQueue>()
                        .on_submitted_work_done(move || drop(keep));
                    self.key = None;
                }
                return Ok(());
            }
            #[cfg(target_os = "linux")]
            if !encoded {
                return Err(());
            }
            let (endpoint, export, frame, publication, failed) = (
                self.endpoint.clone(),
                slot.target.export.clone(),
                slot.frame,
                slot.publication.clone(),
                self.failed.clone(),
            );
            #[cfg(feature = "perf-timing")]
            crate::perf_timing::event(format_args!(
                "queued seq={} sim={}",
                frame.sequence, frame.sim_ms
            ));
            // wgpu may invoke this during a later submission. Never wait for the
            // external GPU or reader. No CPU map, polling loop or second submit.
            world
                .resource::<RenderQueue>()
                .on_submitted_work_done(move || {
                    #[cfg(feature = "perf-timing")]
                    crate::perf_timing::event(format_args!("callback seq={}", frame.sequence));
                    if !failed.load(Ordering::Acquire) && publish(&publication) {
                        if !endpoint.send(&export, frame) {
                            failed.store(true, Ordering::Release);
                        }
                    }
                });
            Ok(())
        }

        pub fn draw<T, E>(
            &mut self,
            renderer: &mut BevyRenderer,
            sim_ms: f64,
            draw: impl FnOnce(&mut BevyRenderer) -> Result<T, E>,
        ) -> Result<T, E> {
            if self.failed.load(Ordering::Acquire) {
                self.slots = Default::default();
                return draw(renderer);
            }
            let reserved = self.reserve(renderer, sim_ms);
            let result = draw(renderer);
            if reserved
                .and_then(|idx| match idx {
                    Some(i) => self.submit(renderer, i, result.is_ok()),
                    None => Ok(()),
                })
                .is_err()
            {
                self.failed.store(true, Ordering::Release);
                self.slots = Default::default();
            }
            result
        }
    }
    impl Drop for Preview {
        fn drop(&mut self) {
            self.failed.store(true, Ordering::Release);
        }
    }
}
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(crate) use native::Target;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub use pool::Preview;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub enum Preview {}
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
impl Preview {
    pub fn confirmed(&self) -> bool {
        match *self {}
    }
    pub fn discard_pending(&self) {
        match *self {}
    }
    pub fn retire_device(&mut self) {
        match *self {}
    }
    pub fn next_sequence(&self) -> u64 {
        match *self {}
    }
    pub fn can_present(&mut self, _: &BevyRenderer) -> Result<bool, String> {
        match *self {}
    }
    pub fn generation(&self) -> u64 {
        0
    }
    pub fn connect(_: &str) -> Result<Self, String> {
        Err("shared preview unavailable on this platform".into())
    }
    pub fn unavailable(&self) -> bool {
        match *self {}
    }
    pub fn retry(&mut self) {
        match *self {}
    }
    pub fn draw<T, E>(
        &mut self,
        _: &mut BevyRenderer,
        _: f64,
        _: impl FnOnce(&mut BevyRenderer) -> Result<T, E>,
    ) -> Result<T, E> {
        match *self {}
    }
}

#[cfg(test)]
mod tests {
    use super::native::{Frame, Release};
    #[test]
    fn abi_and_lease_match_are_exact() {
        assert_eq!(std::mem::size_of::<Frame>(), 64);
        assert_eq!(std::mem::size_of::<Release>(), 24);
        let f = Frame {
            slot: 1,
            generation: 3,
            sequence: 8,
            ..Default::default()
        };
        let a = Release {
            magic: *b"OKA1",
            slot: 1,
            generation: 3,
            sequence: 8,
        };
        assert!(f.accepts(a));
        assert!(!f.accepts(Release { slot: 0, ..a }));
        assert!(!f.accepts(Release { generation: 2, ..a }));
        assert!(!f.accepts(Release { sequence: 7, ..a }));
        assert!(!f.accepts(Release {
            magic: *b"OKP1",
            ..a
        }));
    }
}
