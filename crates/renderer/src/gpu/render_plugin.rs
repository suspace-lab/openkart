//! Install Bevy's renderer without retaining the bootstrap device in a plugin.
//!
//! In Bevy 0.17.3 `RenderCreation::Manual` owns cloned `RenderResources`, and
//! `App::cleanup` retains registered plugins. Registering that `RenderPlugin`
//! directly therefore keeps the initial device, queue, adapter and instance
//! alive after all of their world resources have been retired on context loss.
//! This delegate runs the original plugin lifecycle, then releases the delegate
//! during cleanup. The original App, RenderApp, schedules and graph are intact.
//!
//! Install immediately before the disabled default renderer:
//! ```ignore
//! DefaultPlugins
//!     .set(window_plugin)
//!     .add_before::<RenderPlugin>(ManualRenderPlugin::new(RenderPlugin {
//!         render_creation,
//!         ..Default::default()
//!     }))
//!     .disable::<RenderPlugin>()
//! ```
//!
//! Bevy 0.17.3's `is_plugin_added::<RenderPlugin>()` is name-based, so it remains
//! true. `get_added_plugins::<RenderPlugin>()` uses a concrete downcast and would
//! return no entries; none of this runtime's enabled Bevy plugins calls it.
//! The actual `ImagePlugin` remains registered: `TexturePlugin::finish` reads
//! its sampler configuration through `get_added_plugins::<ImagePlugin>()`.

use std::sync::Mutex;

use bevy::{
    app::{App, Plugin},
    render::RenderPlugin,
};

pub(crate) struct ManualRenderPlugin {
    inner: Mutex<Option<RenderPlugin>>,
}

impl ManualRenderPlugin {
    pub(crate) fn new(plugin: RenderPlugin) -> Self {
        Self {
            inner: Mutex::new(Some(plugin)),
        }
    }
}

impl Plugin for ManualRenderPlugin {
    fn name(&self) -> &str {
        // Preserve the installed renderer's public name and uniqueness gate.
        core::any::type_name::<RenderPlugin>()
    }

    fn build(&self, app: &mut App) {
        let inner = self.inner.lock().expect("Renderer plugin lock poisoned");
        inner
            .as_ref()
            .expect("Renderer already cleaned up")
            .build(app);
    }

    fn ready(&self, app: &App) -> bool {
        let inner = self.inner.lock().expect("Renderer plugin lock poisoned");
        inner.as_ref().is_none_or(|plugin| plugin.ready(app))
    }

    fn finish(&self, app: &mut App) {
        let inner = self.inner.lock().expect("Renderer plugin lock poisoned");
        inner
            .as_ref()
            .expect("Renderer already cleaned up")
            .finish(app);
    }

    fn cleanup(&self, app: &mut App) {
        // Drop the Mutex guard before calling out to the plugin. On return the
        // sole retained manual bootstrap copy is dropped, while world resources
        // continue to own the active device until explicit loss retirement.
        let inner = self
            .inner
            .lock()
            .expect("Renderer plugin lock poisoned")
            .take();
        if let Some(plugin) = inner {
            plugin.cleanup(app);
        }
    }
}
