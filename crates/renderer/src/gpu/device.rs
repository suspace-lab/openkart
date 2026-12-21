//! Locked wgpu 26 / Bevy 0.17 production device bootstrap.
//!
//! Backend adapters supply a configured surface and device. The renderer
//! installs those objects into its existing RenderApp and owns GPU publication
//! and the device generation.
use crate::{RuntimeError, RuntimeErrorExt};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

pub(crate) struct ProductionGpu {
    pub instance: wgpu::Instance,
    pub surface: Option<wgpu::Surface<'static>>,
    pub adapter: wgpu::Adapter,
    pub info: wgpu::AdapterInfo,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub config: wgpu::SurfaceConfiguration,
    pub lost: Arc<AtomicBool>,
    pub health: DeviceHealth,
}

/// The observations belong to this exact device/context. Replacement constructs
/// a new guard; an old callback can only mark its old device's shared flag.
/// No parallel epoch is introduced alongside DrawState::gpu_generation.
#[derive(Clone)]
pub(crate) struct DeviceHealth {
    #[cfg(windows)]
    pub(crate) disable_preview: bool,
    lost: Arc<AtomicBool>,
    // Retain the first fatal error, with bounded storage. Never drain an error
    // and accidentally turn a failed preparation/submission into a valid ACK.
    first_error: Arc<Mutex<Option<String>>>,
    #[cfg(all(
        target_arch = "wasm32",
        feature = "browser-host",
        not(feature = "browser-gpu")
    ))]
    gl: web_sys::WebGl2RenderingContext,
}

impl DeviceHealth {
    pub fn is_lost(&self) -> bool {
        #[cfg(all(
            target_arch = "wasm32",
            feature = "browser-host",
            not(feature = "browser-gpu")
        ))]
        if self.gl.is_context_lost() {
            self.lost.store(true, Ordering::Release);
        }
        self.lost.load(Ordering::Acquire)
    }
    pub fn check(&self, stage: &str) -> Result<(), RuntimeError> {
        self.check_status(stage, true)
            .map_err(|error| RuntimeError::message(&error))
    }

    pub fn check_frame(&self, stage: &str, sync_gl_errors: bool) -> Result<(), RuntimeError> {
        self.check_status(stage, sync_gl_errors)
            .map_err(|error| RuntimeError::message(&error))
    }
    // Keep the decision independent of browser error construction, so native
    // contract tests exercise the same sticky error/loss gate used before ACK.
    fn check_status(&self, stage: &str, sync_gl_errors: bool) -> Result<(), String> {
        if self.is_lost() {
            return Err(format!("{stage}: GPU device was lost"));
        }
        if let Some(error) = self
            .first_error
            .lock()
            .map_err(|_| "GPU error observation is poisoned".to_owned())?
            .as_ref()
        {
            return Err(format!("{stage}: {error}"));
        }
        #[cfg(all(
            target_arch = "wasm32",
            feature = "browser-host",
            not(feature = "browser-gpu")
        ))]
        if sync_gl_errors {
            // As in the G4 recovery test, stale GL object destruction does not
            // necessarily become a wgpu uncaptured error. Read the same context
            // on bootstrap/replacement/diagnostic scopes without forcing a
            // synchronous GL command-buffer round-trip on every normal frame.
            let code = self.gl.get_error();
            let context_lost = self.gl.is_context_lost();
            if context_lost || code != web_sys::WebGl2RenderingContext::NO_ERROR {
                if context_lost {
                    self.lost.store(true, Ordering::Release);
                }
                let error = format!("WebGL error {code}, contextLost={context_lost}");
                retain_first_error(&self.first_error, error.clone());
                return Err(format!("{stage}: {error}"));
            }
        }
        #[cfg(not(all(
            target_arch = "wasm32",
            feature = "browser-host",
            not(feature = "browser-gpu")
        )))]
        let _ = sync_gl_errors;
        Ok(())
    }
}

fn retain_first_error(slot: &Mutex<Option<String>>, error: String) {
    let mut first = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if first.is_none() {
        // A shader/compiler diagnostic can be arbitrarily large. Its first
        // bounded message survives later polling, failed replacement and retry.
        *first = Some(error.chars().take(2048).collect());
    }
}

fn valid_extent(size: [u32; 2]) -> Result<(), &'static str> {
    if size.iter().any(|n| *n == 0 || *n > 4096)
        || cfg!(target_arch = "wasm32") && size[0] as u64 * size[1] as u64 > 800 * 600 * 8
    {
        Err("Invalid surface size")
    } else {
        Ok(())
    }
}

fn surface_config(
    size: [u32; 2],
    caps: &wgpu::SurfaceCapabilities,
    browser_alpha: Option<bool>,
) -> Result<wgpu::SurfaceConfiguration, &'static str> {
    valid_extent(size)?;
    let format = caps
        .formats
        .iter()
        .copied()
        .find(|format| {
            matches!(
                format,
                wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm
            )
        })
        .ok_or("No unorm surface format")?;
    if !caps.usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
        || !caps.present_modes.contains(&wgpu::PresentMode::Fifo)
    {
        return Err("Surface cannot present the production render attachment");
    }
    use wgpu::CompositeAlphaMode::{Opaque, PreMultiplied};
    let alpha_mode = match browser_alpha {
        None if caps.alpha_modes.contains(&Opaque) => Opaque,
        // The experimental browser GPU backend accepts PreMultiplied even
        // when its static capabilities only list Opaque. WebGL uses actual caps.
        Some(experimental) if experimental || caps.alpha_modes.contains(&PreMultiplied) => {
            PreMultiplied
        }
        _ => *caps.alpha_modes.first().ok_or("No surface alpha mode")?,
    };
    Ok(wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        width: size[0],
        height: size[1],
        present_mode: wgpu::PresentMode::Fifo,
        desired_maximum_frame_latency: 1,
        alpha_mode,
        view_formats: vec![],
    })
}

fn observe_device(device: &wgpu::Device) -> (Arc<AtomicBool>, Arc<Mutex<Option<String>>>) {
    let lost = Arc::new(AtomicBool::new(false));
    let callback_lost = lost.clone();
    device.set_device_lost_callback(move |_, _| {
        callback_lost.store(true, Ordering::Release);
    });
    let first_error = Arc::new(Mutex::new(None));
    let callback_error = first_error.clone();
    device.on_uncaptured_error(Box::new(move |error| {
        retain_first_error(&callback_error, error.to_string());
    }));
    (lost, first_error)
}

#[cfg(all(target_arch = "wasm32", feature = "browser-host"))]
mod browser;
#[cfg(all(target_arch = "wasm32", feature = "browser-host"))]
pub(crate) use browser::create_browser;

#[cfg(not(target_arch = "wasm32"))]
mod desktop;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use desktop::create_desktop;

#[cfg(test)]
mod tests {
    use super::*;

    fn capabilities() -> wgpu::SurfaceCapabilities {
        wgpu::SurfaceCapabilities {
            formats: vec![
                wgpu::TextureFormat::Rgba8UnormSrgb,
                wgpu::TextureFormat::Rgba8Unorm,
            ],
            present_modes: vec![wgpu::PresentMode::Fifo],
            alpha_modes: vec![wgpu::CompositeAlphaMode::Opaque],
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
        }
    }

    #[test]
    fn transparent_browser_surface_does_not_change_desktop_alpha() {
        let mut caps = capabilities();
        let alpha = |caps: &wgpu::SurfaceCapabilities, backend| {
            surface_config([800, 600], caps, backend)
                .unwrap()
                .alpha_mode
        };
        use wgpu::CompositeAlphaMode::{Opaque, PreMultiplied};
        assert_eq!(alpha(&caps, Some(false)), Opaque);
        assert_eq!(alpha(&caps, Some(true)), PreMultiplied);
        caps.alpha_modes.push(PreMultiplied);
        assert_eq!(alpha(&caps, Some(false)), PreMultiplied);
        assert_eq!(alpha(&caps, None), Opaque);
    }

    #[test]
    fn desktop_uses_first_advertised_alpha_without_opaque() {
        use wgpu::CompositeAlphaMode::{Inherit, PreMultiplied};

        let mut caps = capabilities();
        caps.alpha_modes = vec![Inherit, PreMultiplied];
        assert_eq!(
            surface_config([800, 600], &caps, None).unwrap().alpha_mode,
            Inherit
        );
    }

    #[test]
    fn preserves_actual_non_srgb_alpha_and_extent_contract() {
        let mut caps = capabilities();
        let config = surface_config([800, 600], &caps, None).unwrap();
        assert_eq!(config.format, wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!(config.alpha_mode, wgpu::CompositeAlphaMode::Opaque);
        caps.alpha_modes = vec![wgpu::CompositeAlphaMode::PreMultiplied];
        assert_eq!(
            surface_config([800, 600], &caps, None).unwrap().alpha_mode,
            wgpu::CompositeAlphaMode::PreMultiplied
        );
        for size in [[0, 600], [800, 0], [4097, 1]] {
            assert!(surface_config(size, &caps, None).is_err());
        }
    }

    #[test]
    fn unavailable_capabilities_are_rejected_instead_of_indexed_or_substituted() {
        let mut caps = capabilities();
        caps.formats = vec![wgpu::TextureFormat::Rgba8UnormSrgb];
        assert!(surface_config([800, 600], &caps, None).is_err());
        caps = capabilities();
        caps.alpha_modes.clear();
        assert!(surface_config([800, 600], &caps, None).is_err());
        caps = capabilities();
        caps.usages = wgpu::TextureUsages::COPY_DST;
        assert!(surface_config([800, 600], &caps, None).is_err());
        caps = capabilities();
        caps.present_modes.clear();
        assert!(surface_config([800, 600], &caps, None).is_err());
    }

    fn health() -> DeviceHealth {
        DeviceHealth {
            #[cfg(windows)]
            disable_preview: false,
            lost: Arc::new(AtomicBool::new(false)),
            first_error: Arc::new(Mutex::new(None)),
        }
    }

    #[test]
    fn late_old_device_loss_cannot_poison_the_replacement_guard() {
        let old = health();
        let old_callback = old.lost.clone();
        let replacement = health();
        old_callback.store(true, Ordering::Release);
        assert!(old.is_lost());
        assert!(old.check_status("old submission", true).is_err());
        assert!(!replacement.is_lost());
        assert!(replacement
            .check_status("replacement submission", true)
            .is_ok());
    }

    #[test]
    fn first_prepare_error_stays_fatal_across_repeated_polls_and_is_bounded() {
        let device = health();
        retain_first_error(&device.first_error, "prepare failure".into());
        retain_first_error(&device.first_error, "later GL error".into());
        for stage in ["prepare", "after submit", "before ACK"] {
            assert_eq!(
                device.check_status(stage, true),
                Err(format!("{stage}: prepare failure"))
            );
        }
        let other = health();
        retain_first_error(&other.first_error, "纹".repeat(4096));
        assert_eq!(
            other
                .first_error
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .chars()
                .count(),
            2048
        );
        assert!(other.check_status("before ACK", true).is_err());
        assert!(health().check_status("valid retry device", true).is_ok());
    }
}
